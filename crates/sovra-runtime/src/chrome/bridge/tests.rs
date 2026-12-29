use super::*;
use base64::Engine as _;
use std::io::{Read as _, Write as _};
use std::path::Path;

/// Stands in for the helper: joins the socket and answers one request.
async fn join(dir: &Path) -> UnixStream {
    let mut stream = UnixStream::connect(dir.join("bridge.sock"))
        .await
        .expect("join");
    assert_eq!(
        read_frame(&mut stream).await.expect("greeting"),
        serde_json::json!({"ready": true})
    );
    stream
}

async fn reaches(chrome: &Chrome, wanted: Link) {
    let mut link = chrome.link.clone();
    tokio::time::timeout(
        Duration::from_secs(5),
        link.wait_for(|link| *link == wanted),
    )
    .await
    .expect("in time")
    .expect("listening");
}

async fn listening(dir: &Path) {
    for _ in 0..200 {
        if dir.join("bridge.sock").exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the bridge did not listen");
}

#[tokio::test]
async fn a_window_that_joins_is_driven_without_a_person_pressing_start() {
    let root = tempfile::tempdir().expect("temp");
    let dir = root.path().join("run");
    super::super::stage(&platform_paths(root.path()).stage_dir).expect("helper");
    let chrome = start_at(
        &tokio::runtime::Handle::current(),
        dir.clone(),
        root.path().into(),
    );
    listening(&dir).await;
    let mut helper = join(&dir).await;
    reaches(&chrome, Link::Connected).await;
    assert_eq!(chrome.setup().await.gap, SetupGap::Ready);
    let answer = tokio::runtime::Handle::current().spawn(async move {
        let request = read_frame(&mut helper).await.expect("request");
        assert_eq!(request["action"], "open");
        let reply = serde_json::json!({"id": request["id"], "result": {"opened": true}});
        write_frame(&mut helper, &reply).await.expect("reply");
        helper
    });
    let sent = chrome
        .send(ChromeAction::Open("https://library.example/".to_owned()))
        .await;
    assert!(matches!(sent, Ok(text) if text == r#"{"opened":true}"#));
    // Closing the window is noticed at once, not at the next request.
    drop(answer.await.expect("helper"));
    reaches(&chrome, Link::Waiting).await;
}

#[tokio::test]
async fn stop_opens_nothing_when_no_window_is_open() {
    let root = tempfile::tempdir().expect("temp");
    let dir = root.path().join("run");
    let chrome = start_at(&tokio::runtime::Handle::current(), dir, root.path().into());
    assert!(chrome.run(ChromeAction::Stop).await.is_ok());
    assert!(!platform_paths(root.path()).stage_dir.exists());
}

#[tokio::test]
async fn a_second_sovra_takes_over_when_the_first_one_closes() {
    let root = tempfile::tempdir().expect("temp");
    let dir = root.path().join("run");
    std::fs::create_dir_all(&dir).expect("folder");
    let held = listen(&dir).expect("listen").expect("first");
    let chrome = start_at(
        &tokio::runtime::Handle::current(),
        dir.clone(),
        root.path().into(),
    );
    reaches(&chrome, Link::Elsewhere).await;
    let status = chrome.setup().await;
    assert_eq!(status.gap, SetupGap::Host);
    assert_eq!(status.guide, ELSEWHERE_GUIDE);
    drop(held);
    reaches(&chrome, Link::Waiting).await;
    let _helper = join(&dir).await;
    reaches(&chrome, Link::Connected).await;
}

#[tokio::test]
async fn incoming_reply_over_64k_with_screenshot_is_accepted_and_stripped() {
    let root = tempfile::tempdir().expect("temp");
    let dir = root.path().join("run");
    super::super::stage(&platform_paths(root.path()).stage_dir).expect("helper");
    let chrome = start_at(
        &tokio::runtime::Handle::current(),
        dir.clone(),
        root.path().into(),
    );
    listening(&dir).await;
    let mut helper = join(&dir).await;
    reaches(&chrome, Link::Connected).await;
    chrome.checked.store(true, Ordering::Relaxed);

    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0];
    jpeg.resize(120 * 1024, 0x42);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg);
    assert!(b64.len() > MAX_OUTGOING_FRAME);

    let b64_reply = b64.clone();
    let responder = tokio::runtime::Handle::current().spawn(async move {
        let request = read_frame(&mut helper).await.expect("request");
        let reply = serde_json::json!({
            "id": request["id"],
            "result": {
                "opened": true,
                "title": "Big Page",
                "url": "https://example.com/big",
                "screenshot": { "mime": "image/jpeg", "data": b64_reply }
            }
        });
        write_reply_frame_for_test(&mut helper, &reply).await;
    });

    let out = chrome
        .run_with_screenshot(ChromeAction::Open("https://example.com/big".to_owned()))
        .await
        .expect("large screenshot reply accepted");
    responder.await.expect("responder");
    assert!(!out.page_json.contains("screenshot"));
    assert!(!out.page_json.contains(&b64));
    let shot = out.screenshot.expect("screenshot decoded");
    assert_eq!(shot.mime_type, "image/jpeg");
    assert_eq!(shot.bytes, jpeg);
    assert_eq!(shot.title, "Big Page");
}

async fn write_reply_frame_for_test(stream: &mut UnixStream, message: &serde_json::Value) {
    let payload = serde_json::to_vec(message).expect("json");
    assert!(payload.len() > MAX_OUTGOING_FRAME && payload.len() <= MAX_INCOMING_FRAME);
    let size = u32::try_from(payload.len()).expect("len");
    stream.write_all(&size.to_ne_bytes()).await.expect("header");
    stream.write_all(&payload).await.expect("payload");
    stream.flush().await.expect("flush");
}

const PAGE: &str = "<title>Library</title><h1>Town library</h1>\
    <form action='/found'><input name='q' aria-label='Search books'></form>\
    <a href='/hours' target='_blank'>Opening hours</a>\
    <form><input type='password' name='pin'></form>\
    <div style='height:3000px'></div><p>Bottom of page</p>";

/// A tiny site on this computer, so the check needs no internet.
fn site() -> String {
    site_on(std::net::TcpListener::bind("127.0.0.1:0").expect("site"))
}

fn site_on(listener: std::net::TcpListener) -> String {
    let address = format!("http://{}", listener.local_addr().expect("address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut buffer = [0_u8; 4096];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let body = if path.starts_with("/hours") {
                    "<title>Hours</title><p>Open nine to five</p>".to_owned()
                } else if path.starts_with("/found") {
                    format!("<title>Found</title><p>Results for {path}</p>")
                } else {
                    let mut shelves = String::new();
                    for n in 1..=120 {
                        shelves += "<li><a href='/shelf'>Shelf ";
                        shelves += &n.to_string();
                        shelves += "</a></li>";
                    }
                    format!(
                        "<nav><ul>{shelves}</ul></nav>{PAGE}\
                         <main><a href='/hours'>Books at the bottom</a></main>"
                    )
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    address
}

async fn page(chrome: &Chrome, action: ChromeAction) -> serde_json::Value {
    let text = chrome.run(action).await.expect("Chrome answers");
    serde_json::from_str(&text).expect("a page")
}

fn control(page: &serde_json::Value, label: &str) -> String {
    page["controls"]
        .as_array()
        .expect("controls")
        .iter()
        .find(|row| row["label"] == label)
        .and_then(|row| row["ref"].as_str())
        .unwrap_or_else(|| panic!("no {label} in {page}"))
        .to_owned()
}

struct Quit(PathBuf);

impl Drop for Quit {
    fn drop(&mut self) {
        load::close_window(&self.0);
    }
}

/// Drives the installed Google Chrome. Chrome finds the socket through the
/// environment, so run it with `SOVRA_CHROME_RUNTIME_DIR` set to an empty
/// folder and `SOVRA_CHROME_RELAY` to a built `sovra`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a Google Chrome window"]
async fn real_chrome_opens_reads_searches_follows_and_comes_back() {
    assert!(
        std::env::var_os("SOVRA_CHROME_RUNTIME_DIR").is_some(),
        "set SOVRA_CHROME_RUNTIME_DIR so this does not meet the Sovra you use"
    );
    let home = tempfile::tempdir().expect("temp");
    let profile = platform_paths(home.path()).config_dir;
    let _quit = Quit(profile.clone());
    let handle = tokio::runtime::Handle::current();
    let chrome = start_at(&handle, runtime_dir(), home.path().into());
    let site = site();

    let status = chrome.setup().await;
    assert_eq!(status.gap, SetupGap::Ready, "{}", status.guide);
    let blank = chrome.run(ChromeAction::Snapshot).await;
    assert!(blank.is_err_and(|said| said.contains("No web page is open")));

    let library = page(&chrome, ChromeAction::Open(format!("{site}/"))).await;
    assert_eq!(library["title"], "Library");
    assert!(library.to_string().contains("Town library"));
    assert!(library.to_string().contains("password"), "{library}");

    let found = page(
        &chrome,
        ChromeAction::Fill {
            field: control(&library, "Search books"),
            text: "botany".to_owned(),
            submit: true,
        },
    )
    .await;
    assert_eq!(found["navigated"], true, "{found}");
    assert!(found.to_string().contains("q=botany"), "{found}");

    let library = page(&chrome, ChromeAction::Open(format!("{site}/"))).await;
    let link = control(&library, "Opening hours");
    let hours = page(&chrome, ChromeAction::Click(link)).await;
    assert!(hours.to_string().contains("Open nine to five"), "{hours}");

    // Below the screen, after a menu longer than the list of controls.
    let library = page(&chrome, ChromeAction::Open(format!("{site}/"))).await;
    let link = control(&library, "Books at the bottom");
    let hours = page(&chrome, ChromeAction::Click(link)).await;
    assert!(hours.to_string().contains("Open nine to five"), "{hours}");

    page(&chrome, ChromeAction::Open(format!("{site}/"))).await;
    let moved = page(&chrome, ChromeAction::Scroll("down".to_owned())).await;
    assert_eq!(moved["moved"], true);
    assert!(moved.to_string().contains("Bottom of page"), "{moved}");

    let missing = chrome
        .run(ChromeAction::Open("http://127.0.0.1:9/".to_owned()))
        .await;
    assert!(missing.is_err(), "{missing:?}");
    let refused = page(&chrome, ChromeAction::Open(format!("{site}/hours"))).await;
    assert_eq!(refused["title"], "Hours", "an error does not end the task");

    // Seen live: the Wi-Fi came back three seconds after the request.
    let port = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
    let late = port.local_addr().expect("address");
    drop(port);
    handle.spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        site_on(std::net::TcpListener::bind(late).expect("late site"));
    });
    let again = page(&chrome, ChromeAction::Open(format!("http://{late}/hours"))).await;
    assert_eq!(again["title"], "Hours", "a short drop is not a failure");

    // The person closes the window. Chrome forgets the helper; the next request
    // still works.
    load::close_window(&profile);
    reaches(&chrome, Link::Waiting).await;
    let again = page(&chrome, ChromeAction::Open(format!("{site}/hours"))).await;
    assert_eq!(again["title"], "Hours");

    // A bare window from an older Sovra has no helper and is replaced.
    load::close_window(&profile);
    let mut bare = std::process::Command::new(platform_paths(home.path()).chrome_binary)
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(["--no-first-run", "about:blank"])
        .spawn()
        .expect("bare window");
    tokio::time::sleep(Duration::from_secs(3)).await;
    let again = page(&chrome, ChromeAction::Open(format!("{site}/hours"))).await;
    assert_eq!(again["title"], "Hours");
    let _ = bare.wait();

    // Sovra was updated while the window stayed open. Chrome saved the script of
    // the older helper, and must not go on running it.
    let stage = platform_paths(home.path()).stage_dir.join("extension");
    let manifest = stage.join("manifest.json");
    let body = std::fs::read_to_string(&manifest).expect("manifest");
    let mut body: serde_json::Value = serde_json::from_str(&body).expect("manifest");
    let name = body["background"]["service_worker"]
        .as_str()
        .expect("script")
        .to_owned();
    let current = std::fs::read_to_string(stage.join(name)).expect("helper");
    let older = current.replace("{opened: true, ...page}", "{opened: \"older\", ...page}");
    assert_ne!(older, current);
    std::fs::write(stage.join("worker.js"), older).expect("older helper");
    body["background"]["service_worker"] = "worker.js".into();
    std::fs::write(&manifest, body.to_string()).expect("older manifest");
    load::load_helper(&platform_paths(home.path())).expect("older window");
    reaches(&chrome, Link::Connected).await;
    let old = chrome
        .send(ChromeAction::Open(format!("{site}/hours")))
        .await;
    let old = match old {
        Ok(text) | Err(Fault::Said(text)) => text,
        Err(Fault::Lost) => "lost".to_owned(),
    };
    assert!(old.contains(r#""opened":"older""#), "{old}");
    chrome.checked.store(false, Ordering::Relaxed);
    let again = page(&chrome, ChromeAction::Open(format!("{site}/hours"))).await;
    assert_eq!(again["opened"], true, "{again}");

    // Sovra restarts while the window stays open. The window joins again.
    let before = page(&chrome, ChromeAction::Stop).await;
    assert_eq!(before["stopped"], true);
    drop(chrome);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let chrome = start_at(&handle, runtime_dir(), home.path().into());
    assert!(
        chrome.joined(Duration::from_secs(10)).await,
        "joins by itself"
    );
    let again = page(&chrome, ChromeAction::Open(format!("{site}/hours"))).await;
    assert_eq!(again["title"], "Hours");
}
