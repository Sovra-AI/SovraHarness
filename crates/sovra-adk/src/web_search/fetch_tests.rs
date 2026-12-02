use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use sovra_core::code::webfetch::{FetchFormat, WebFetchRequest};

use super::{WebFetchReply, WebFetchTransport, html_to_markdown, html_to_text, web_fetch};

/// Answers from a fixed map of URL → reply, recording every request.
struct FakeSite {
    pages: HashMap<&'static str, WebFetchReply>,
    asked: Mutex<Vec<(String, String, Duration)>>,
}

#[async_trait::async_trait]
impl WebFetchTransport for FakeSite {
    async fn get(
        &self,
        url: &str,
        accept: &str,
        timeout: Duration,
        _: &str,
    ) -> Result<WebFetchReply, String> {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((url.to_owned(), accept.to_owned(), timeout));
        self.pages
            .get(url)
            .cloned()
            .ok_or_else(|| format!("no route to {url}"))
    }
}

fn page(content_type: &str, body: &str) -> WebFetchReply {
    WebFetchReply {
        status: 200,
        challenge: false,
        location: None,
        content_type: content_type.to_owned(),
        body: body.as_bytes().to_vec(),
    }
}

fn moved(to: &str) -> WebFetchReply {
    WebFetchReply {
        status: 302,
        challenge: false,
        location: Some(to.to_owned()),
        content_type: String::new(),
        body: Vec::new(),
    }
}

fn site(pages: Vec<(&'static str, WebFetchReply)>) -> FakeSite {
    FakeSite {
        pages: pages.into_iter().collect(),
        asked: Mutex::new(Vec::new()),
    }
}

fn request(url: &str, format: FetchFormat) -> WebFetchRequest {
    WebFetchRequest::new(url, format, None).expect("valid request")
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "matches the permission callback web_fetch takes"
)]
fn allow_all(_: &str) -> Result<(), String> {
    Ok(())
}

#[tokio::test]
async fn a_public_hostname_resolving_to_loopback_never_connects() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let transport = super::HttpWebFetch::new(std::sync::Arc::new(move |_| {
        Box::pin(async move { Ok(vec![address]) })
    }))
    .unwrap();
    let result = transport
        .get(
            &format!("http://public.example:{}/", address.port()),
            "text/plain",
            Duration::from_secs(2),
            "sovra-test",
        )
        .await;
    assert!(
        result.is_err(),
        "private DNS response must fail before any HTTP request"
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err(),
        "the private listener must not receive even a connection"
    );
}

#[tokio::test]
async fn challenge_retry_is_once_and_shares_the_original_deadline() {
    struct Challenge {
        agents: Mutex<Vec<(String, Duration)>>,
        always: bool,
    }
    #[async_trait::async_trait]
    impl WebFetchTransport for Challenge {
        async fn get(
            &self,
            _: &str,
            _: &str,
            timeout: Duration,
            agent: &str,
        ) -> Result<WebFetchReply, String> {
            self.agents.lock().unwrap().push((agent.into(), timeout));
            tokio::time::sleep(Duration::from_millis(10)).await;
            let mut reply = page("text/plain", "readable");
            if self.always || agent != "sovra" {
                reply.status = 403;
                reply.challenge = true;
            }
            Ok(reply)
        }
    }
    for always in [false, true] {
        let fake = Challenge {
            agents: Mutex::new(Vec::new()),
            always,
        };
        let result = web_fetch(
            &fake,
            &request("https://public.example/", FetchFormat::Text),
            &allow_all,
        )
        .await;
        assert_eq!(result.is_err(), always);
        let attempts = fake.agents.lock().unwrap();
        assert_eq!(attempts.len(), 2);
        assert_ne!(attempts[0].0, "sovra");
        assert_eq!(attempts[1].0, "sovra");
        assert!(
            attempts[1].1 < attempts[0].1,
            "retry must use the remaining budget"
        );
    }
}

#[tokio::test]
async fn redirects_use_the_remaining_timeout_instead_of_resetting_it() {
    struct SlowRedirects(Mutex<Vec<Duration>>);
    #[async_trait::async_trait]
    impl WebFetchTransport for SlowRedirects {
        async fn get(
            &self,
            _: &str,
            _: &str,
            timeout: Duration,
            _: &str,
        ) -> Result<WebFetchReply, String> {
            self.0.lock().unwrap().push(timeout);
            tokio::time::sleep(Duration::from_millis(30)).await;
            Ok(moved("/next"))
        }
    }
    let fake = SlowRedirects(Mutex::new(Vec::new()));
    let request =
        WebFetchRequest::new("https://public.example/", FetchFormat::Text, Some(0.05)).unwrap();
    let result = web_fetch(&fake, &request, &allow_all).await;
    assert!(matches!(result, Err(message) if message == "Request timed out"));
    let budgets = fake.0.lock().unwrap();
    assert!(!budgets.is_empty());
    assert!(budgets.len() <= 2);
    assert!(budgets.windows(2).all(|pair| pair[1] < pair[0]));
}

#[tokio::test]
async fn html_comes_back_as_markdown_with_the_format_accept_header() {
    let fake = site(vec![(
        "https://docs.example.com/guide",
        page(
            "text/html; charset=utf-8",
            "<h1>Guide</h1><p>Use <code>cargo test</code>.</p>",
        ),
    )]);
    let fetched = web_fetch(
        &fake,
        &request(
            "https://docs.example.com/guide#intro",
            FetchFormat::Markdown,
        ),
        &allow_all,
    )
    .await
    .expect("fetched");
    assert_eq!(fetched.output, "# Guide\n\nUse `cargo test`.");
    let asked = fake.asked.lock().expect("lock");
    assert_eq!(asked[0].0, "https://docs.example.com/guide");
    assert!(asked[0].1.starts_with("text/markdown;q=1.0"));
    assert!(asked[0].2 <= Duration::from_secs(30));
    assert!(asked[0].2 > Duration::from_secs(29));
}

#[tokio::test]
async fn every_redirect_target_is_checked_before_it_is_requested() {
    let fake = site(vec![
        ("https://a.example.com/", moved("/next")),
        (
            "https://a.example.com/next",
            moved("https://blocked.example.org/x"),
        ),
        (
            "https://blocked.example.org/x",
            page("text/plain", "secret"),
        ),
    ]);
    let checked = Mutex::new(Vec::new());
    let rules = |url: &str| {
        checked.lock().expect("lock").push(url.to_owned());
        if url.contains("blocked") {
            Err("A rule blocks fetching blocked.example.org.".to_owned())
        } else {
            Ok(())
        }
    };
    let result = web_fetch(
        &fake,
        &request("https://a.example.com/", FetchFormat::Text),
        &rules,
    )
    .await;
    assert_eq!(
        result,
        Err("A rule blocks fetching blocked.example.org.".to_owned())
    );
    assert_eq!(
        *checked.lock().expect("lock"),
        [
            "https://a.example.com/next",
            "https://blocked.example.org/x"
        ]
    );
    let asked = fake.asked.lock().expect("lock");
    assert!(asked.iter().all(|(url, ..)| !url.contains("blocked")));
}

#[tokio::test]
async fn redirect_loops_stop_after_ten() {
    let fake = site(vec![("https://loop.example.com/", moved("/"))]);
    let result = web_fetch(
        &fake,
        &request("https://loop.example.com/", FetchFormat::Text),
        &allow_all,
    )
    .await;
    assert_eq!(result, Err("Too many redirects (more than 10)".to_owned()));
    assert_eq!(fake.asked.lock().expect("lock").len(), 11);
}

#[tokio::test]
async fn redirects_to_other_schemes_or_credentials_are_refused() {
    for location in ["file:///etc/passwd", "https://docs.rs@evil.com/"] {
        let fake = site(vec![("https://a.example.com/", moved(location))]);
        let result = web_fetch(
            &fake,
            &request("https://a.example.com/", FetchFormat::Text),
            &allow_all,
        )
        .await;
        assert!(result.is_err(), "{location} was followed");
    }
}

#[tokio::test]
async fn binary_replies_and_errors_are_refused() {
    let fake = site(vec![
        ("https://a.example.com/logo.png", page("image/png", "PNG")),
        (
            "https://a.example.com/file.pdf",
            page("application/pdf", "%PDF"),
        ),
        (
            "https://a.example.com/missing",
            WebFetchReply {
                status: 404,
                ..page("text/html", "nope")
            },
        ),
        (
            "https://a.example.com/data.json",
            page("application/json", "{\"a\":1}"),
        ),
    ]);
    let fake = &fake;
    let get = |url: &'static str| {
        let request = request(url, FetchFormat::Markdown);
        async move { web_fetch(fake, &request, &allow_all).await }
    };
    assert!(
        get("https://a.example.com/logo.png")
            .await
            .is_err_and(|e| e.contains("image"))
    );
    assert!(
        get("https://a.example.com/file.pdf")
            .await
            .is_err_and(|e| e.contains("application/pdf"))
    );
    assert!(
        get("https://a.example.com/missing")
            .await
            .is_err_and(|e| e.contains("404"))
    );
    let json = get("https://a.example.com/data.json").await.expect("json");
    assert_eq!(json.output, "{\"a\":1}");
}

#[tokio::test]
async fn html_format_returns_the_source() {
    let html = "<p>Raw <b>page</b></p>";
    let fake = site(vec![("https://a.example.com/", page("text/html", html))]);
    let fetched = web_fetch(
        &fake,
        &request("https://a.example.com/", FetchFormat::Html),
        &allow_all,
    )
    .await
    .expect("fetched");
    assert_eq!(fetched.output, html);
}

#[test]
fn markdown_keeps_structure_and_makes_links_absolute() {
    let html = r#"<html><head><title>T</title><style>x{}</style></head><body>
        <h2>Install</h2>
        <p>Read the <a href="/docs/start">getting started</a> page, <strong>then</strong> run:</p>
        <pre><code class="language-sh">cargo add tokio
cargo build</code></pre>
        <ul><li>Fast</li><li>Safe <em>and</em> sound</li></ul>
        <ol start="3"><li>Three</li><li>Four</li></ol>
        <blockquote><p>Quoted</p></blockquote>
        <table><tr><th>Name</th><th>Value</th></tr><tr><td>a|b</td><td>1</td></tr></table>
        <img src="logo.png" alt="Logo">
        <script>alert(1)</script><div hidden>secret</div>
        </body></html>"#;
    let markdown = html_to_markdown(html, "https://example.com/guide/");
    for expected in [
        "## Install",
        "Read the [getting started](https://example.com/docs/start) page, **then** run:",
        "```sh\ncargo add tokio\ncargo build\n```",
        "- Fast\n- Safe _and_ sound",
        "3. Three\n4. Four",
        "> Quoted",
        "| Name | Value |\n| --- | --- |\n| a\\|b | 1 |",
        "![Logo](https://example.com/guide/logo.png)",
    ] {
        assert!(
            markdown.contains(expected),
            "missing {expected:?} in:\n{markdown}"
        );
    }
    assert!(!markdown.contains("alert"));
    assert!(!markdown.contains("secret"));
    assert!(!markdown.contains("\n\n\n"));
}

#[test]
fn markdown_survives_hostile_nesting() {
    let html = format!("{}deep{}", "<div>".repeat(5_000), "</div>".repeat(5_000));
    assert!(html_to_markdown(&html, "https://example.com/").contains("deep"));
}

#[test]
fn text_keeps_visible_words_only() {
    let html = "<html><head><title>Ignored</title></head><body><nav>Home</nav>\
                <p>Hello   <b>world</b></p><script>x()</script><p>Bye</p></body></html>";
    assert_eq!(html_to_text(html), "Home\nHello world\nBye");
}
