//! The Code helper's `webfetch`: fetch one URL and return it as markdown, text or
//! HTML, with `OpenCode`'s bounds (`sovra_core::code::webfetch`).
//!
//! Redirects are followed here rather than by the HTTP client, so each new URL is
//! checked against the developer's rules before it is requested. Like
//! `read_web_page`, hosts on this computer or the local network are refused on
//! every hop and against the address the connection actually reached, so a page
//! can't steer the helper into the developer's router or cloud metadata service.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use scraper::{ElementRef, Html, Node};
use sovra_core::code::webfetch::{
    FetchFormat, MAX_FETCH_BYTES, MAX_FETCH_REDIRECTS, WebFetchRequest, is_textual, mime_of,
    redirect_target,
};

use super::page::{check_public_url, is_public_ip};
use super::sources::{USER_AGENT, describe_request_error, read_capped};

/// Nesting deeper than this is flattened to its text, so a hostile page can't
/// exhaust the stack.
const MAX_DEPTH: usize = 128;
/// Elements never shown to a reader.
const SKIPPED: &[&str] = &[
    "script", "style", "noscript", "template", "iframe", "object", "embed", "head", "svg", "canvas",
];

/// A fetched page, converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedPage {
    /// The URL that answered, after redirects.
    pub url: String,
    pub content_type: String,
    pub output: String,
}

/// One HTTP answer, before redirects are followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebFetchReply {
    pub status: u16,
    /// The explicit Cloudflare challenge marker, not inferred from page contents.
    pub challenge: bool,
    pub location: Option<String>,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// One GET without following redirects. Implemented with reqwest below; tests use
/// a fake.
#[async_trait::async_trait]
pub trait WebFetchTransport: Send + Sync {
    async fn get(
        &self,
        url: &str,
        accept: &str,
        timeout: Duration,
        user_agent: &str,
    ) -> Result<WebFetchReply, String>;
}

/// Fetches `request`, asking `allowed` about every redirect target before
/// following it (the first URL was checked by the caller's permission step).
pub async fn web_fetch(
    transport: &dyn WebFetchTransport,
    request: &WebFetchRequest,
    allowed: &(dyn Fn(&str) -> Result<(), String> + Sync),
) -> Result<FetchedPage, String> {
    let deadline = Instant::now() + request.timeout;
    let mut url = request.url.clone();
    let mut redirects = 0;
    let mut retried = false;
    let reply = loop {
        let timeout = deadline
            .checked_duration_since(Instant::now())
            .ok_or("Request timed out")?;
        let reply = transport
            .get(
                &url,
                request.format.accept(),
                timeout,
                if retried { "sovra" } else { USER_AGENT },
            )
            .await?;
        if Instant::now() >= deadline {
            return Err("Request timed out".into());
        }
        if reply.status == 403 && reply.challenge && !retried {
            allowed(&request.url)?;
            retried = true;
            url.clone_from(&request.url);
            redirects = 0;
            continue;
        }
        let location = reply
            .location
            .as_deref()
            .filter(|_| is_redirect(reply.status));
        let Some(location) = location else {
            break reply;
        };
        if redirects == MAX_FETCH_REDIRECTS {
            return Err(format!(
                "Too many redirects (more than {MAX_FETCH_REDIRECTS})"
            ));
        }
        let next = redirect_target(&url, location)?;
        allowed(&next)?;
        url = next;
        redirects += 1;
    };
    if !(200..300).contains(&reply.status) {
        return Err(format!("{url} answered HTTP {}", reply.status));
    }
    let mime = mime_of(&reply.content_type);
    if mime.starts_with("image/") && mime != "image/svg+xml" {
        return Err(format!("Unsupported fetched image content type: {mime}"));
    }
    if !is_textual(&mime) {
        return Err(format!("Unsupported fetched file content type: {mime}"));
    }
    let body = String::from_utf8_lossy(&reply.body);
    let output = if mime.contains("html") {
        match request.format {
            FetchFormat::Markdown => html_to_markdown(&body, &url),
            FetchFormat::Text => html_to_text(&body),
            FetchFormat::Html => body.into_owned(),
        }
    } else {
        body.into_owned()
    };
    Ok(FetchedPage {
        url,
        content_type: reply.content_type,
        output,
    })
}

fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// The real transport: reqwest with redirects off, public addresses only.
#[derive(Debug, Clone)]
pub struct HttpWebFetch {
    client: reqwest::Client,
}

impl HttpWebFetch {
    pub fn new(dns: super::DnsLookup) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .dns_resolver(std::sync::Arc::new(super::dns::PublicDns(dns)))
            .no_proxy()
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self { client })
    }
}

#[async_trait::async_trait]
impl WebFetchTransport for HttpWebFetch {
    async fn get(
        &self,
        url: &str,
        accept: &str,
        timeout: Duration,
        user_agent: &str,
    ) -> Result<WebFetchReply, String> {
        let parsed = reqwest::Url::parse(url).map_err(|_| format!("{url} isn't a web address"))?;
        check_public_url(&parsed).map_err(|reason| format!("Can't fetch {url}: {reason}"))?;
        let response = self
            .client
            .get(parsed)
            .header(http::header::ACCEPT, accept)
            .header(http::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
            .header(http::header::USER_AGENT, user_agent)
            .timeout(timeout)
            .send()
            .await
            .map_err(|error| format!("Can't fetch {url}: {}", describe_request_error(error)))?;
        // The resolver already blocked private addresses before connecting. Keep
        // a second check in case a future transport bypasses that resolver.
        if let Some(address) = response.remote_addr()
            && !is_public_ip(address.ip())
        {
            return Err(format!(
                "Can't fetch {url}: that address is on this computer or a private network"
            ));
        }
        let header = |name: http::header::HeaderName| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let status = response.status().as_u16();
        let challenge = status == 403
            && response
                .headers()
                .get("cf-mitigated")
                .is_some_and(|value| value == "challenge");
        let location = header(http::header::LOCATION);
        let content_type = header(http::header::CONTENT_TYPE).unwrap_or_default();
        if challenge || (location.is_some() && is_redirect(status)) {
            return Ok(WebFetchReply {
                status,
                challenge,
                location,
                content_type,
                body: Vec::new(),
            });
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_FETCH_BYTES as u64)
        {
            return Err(too_large());
        }
        let (body, cut) = read_capped(response, MAX_FETCH_BYTES).await?;
        if cut {
            return Err(too_large());
        }
        Ok(WebFetchReply {
            status,
            challenge,
            location,
            content_type,
            body,
        })
    }
}

fn too_large() -> String {
    format!("Response too large (exceeds {MAX_FETCH_BYTES} byte limit)")
}

/// All visible text, one block per line (`OpenCode`'s `text` format).
pub fn html_to_text(html: &str) -> String {
    let document = Html::parse_document(html);
    let mut out = String::new();
    let mut stack = vec![*document.root_element()];
    while let Some(node) = stack.pop() {
        match node.value() {
            Node::Text(text) => {
                out.push_str(text);
                out.push(' ');
            }
            Node::Element(element) if SKIPPED.contains(&element.name()) => {}
            Node::Element(element) => {
                if is_block(element.name()) {
                    out.push('\n');
                }
                stack.extend(node.children().rev());
            }
            _ => {}
        }
    }
    out.lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "section"
            | "article"
            | "main"
            | "header"
            | "footer"
            | "nav"
            | "aside"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "ul"
            | "ol"
            | "dl"
            | "dt"
            | "dd"
            | "tr"
            | "table"
            | "blockquote"
            | "pre"
            | "figure"
            | "figcaption"
            | "hr"
            | "br"
            | "address"
            | "details"
            | "summary"
            | "form"
    )
}

/// Markdown for the readable parts of a page: headings, paragraphs, links (made
/// absolute against `base`), emphasis, code, lists, quotes, tables and images.
pub fn html_to_markdown(html: &str, base: &str) -> String {
    let document = Html::parse_document(html);
    let base = reqwest::Url::parse(base).ok();
    let root = document
        .select(&scraper::Selector::parse("body").expect("static selector is valid CSS"))
        .next()
        .unwrap_or_else(|| document.root_element());
    let mut writer = Markdown {
        base,
        out: String::new(),
    };
    writer.children(root, 0, &Context::default());
    tidy(&writer.out)
}

#[derive(Clone, Default)]
struct Context {
    /// Prefix for each new line: list indentation and `> ` for quotes.
    prefix: String,
    in_pre: bool,
}

struct Markdown {
    base: Option<reqwest::Url>,
    out: String,
}

impl Markdown {
    fn children(&mut self, element: ElementRef<'_>, depth: usize, context: &Context) {
        for child in element.children() {
            match child.value() {
                Node::Text(text) => self.text(text, context),
                Node::Element(_) => {
                    if let Some(child) = ElementRef::wrap(child) {
                        self.element(child, depth + 1, context);
                    }
                }
                _ => {}
            }
        }
    }

    fn text(&mut self, text: &str, context: &Context) {
        if context.in_pre {
            self.out.push_str(text);
            return;
        }
        let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            if text.chars().next().is_some_and(char::is_whitespace) {
                self.space();
            }
            return;
        }
        if text.starts_with(char::is_whitespace) {
            self.space();
        }
        self.out.push_str(&escape(&collapsed));
        if text.ends_with(char::is_whitespace) {
            self.out.push(' ');
        }
    }

    fn space(&mut self) {
        if !self.out.ends_with([' ', '\n']) && !self.out.is_empty() {
            self.out.push(' ');
        }
    }

    fn block(&mut self, context: &Context) {
        let trimmed = self.out.trim_end_matches(' ').len();
        self.out.truncate(trimmed);
        if !self.out.is_empty() {
            self.out.push_str("\n\n");
        }
        self.out.push_str(&context.prefix);
    }

    fn line(&mut self, context: &Context) {
        let trimmed = self.out.trim_end_matches(' ').len();
        self.out.truncate(trimmed);
        self.out.push('\n');
        self.out.push_str(&context.prefix);
    }

    fn element(&mut self, element: ElementRef<'_>, depth: usize, context: &Context) {
        let name = element.value().name();
        if SKIPPED.contains(&name)
            || element.attr("hidden").is_some()
            || element.attr("aria-hidden") == Some("true")
        {
            return;
        }
        if depth > MAX_DEPTH {
            self.text(&element.text().collect::<String>(), context);
            return;
        }
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = usize::from(name.as_bytes()[1] - b'0');
                self.block(context);
                self.out.push_str(&"#".repeat(level));
                self.out.push(' ');
                self.children(element, depth, context);
                self.block(context);
            }
            "p" | "div" | "section" | "article" | "main" | "header" | "footer" | "nav"
            | "aside" | "figure" | "figcaption" | "details" | "summary" | "dl" | "dt" | "dd"
            | "address" | "form" => {
                self.block(context);
                self.children(element, depth, context);
                self.block(context);
            }
            "br" => self.line(context),
            "hr" => {
                self.block(context);
                self.out.push_str("---");
                self.block(context);
            }
            "pre" => {
                self.block(context);
                let code: String = element.text().collect();
                let fence = if code.contains("```") { "~~~" } else { "```" };
                let language = element
                    .select(
                        &scraper::Selector::parse("code").expect("static selector is valid CSS"),
                    )
                    .next()
                    .and_then(|code| code.attr("class"))
                    .and_then(|class| {
                        class
                            .split_whitespace()
                            .find_map(|c| c.strip_prefix("language-"))
                    })
                    .unwrap_or_default();
                self.out.push_str(fence);
                self.out.push_str(language);
                self.out.push('\n');
                self.out.push_str(code.trim_end_matches('\n'));
                self.out.push('\n');
                self.out.push_str(fence);
                self.block(context);
            }
            "code" | "kbd" | "samp" => {
                let code: String = element.text().collect();
                let tick = if code.contains('`') { "``" } else { "`" };
                self.space_if_word();
                self.out.push_str(tick);
                self.out.push_str(code.trim());
                self.out.push_str(tick);
            }
            "strong" | "b" => self.wrap(element, depth, context, "**"),
            "em" | "i" => self.wrap(element, depth, context, "_"),
            "del" | "s" => self.wrap(element, depth, context, "~~"),
            "a" => {
                let href = element.attr("href").map(|href| self.absolute(href));
                match href {
                    Some(href) if !href.starts_with("javascript:") => {
                        self.out.push('[');
                        self.children(element, depth, context);
                        let trimmed = self.out.trim_end().len();
                        self.out.truncate(trimmed);
                        self.out.push_str("](");
                        self.out.push_str(&href);
                        self.out.push(')');
                    }
                    _ => self.children(element, depth, context),
                }
            }
            "img" => {
                if let Some(src) = element.attr("src") {
                    let alt = element.attr("alt").unwrap_or_default();
                    let src = self.absolute(src);
                    let _ = write!(self.out, "![{}]({src})", escape(alt));
                }
            }
            "ul" | "ol" => self.list(element, depth, context, name == "ol"),
            "blockquote" => {
                let inner = Context {
                    prefix: format!("{}> ", context.prefix),
                    ..context.clone()
                };
                self.block(&inner);
                self.children(element, depth, &inner);
                self.block(context);
            }
            "table" => self.table(element, context),
            _ => self.children(element, depth, context),
        }
    }

    fn space_if_word(&mut self) {
        if self.out.chars().last().is_some_and(char::is_alphanumeric) {
            self.out.push(' ');
        }
    }

    fn wrap(&mut self, element: ElementRef<'_>, depth: usize, context: &Context, mark: &str) {
        let text: String = element.text().collect();
        if text.trim().is_empty() {
            return;
        }
        self.space_if_word();
        self.out.push_str(mark);
        let start = self.out.len();
        self.children(element, depth, context);
        let end = self.out.trim_end().len().max(start);
        self.out.truncate(end);
        self.out.push_str(mark);
    }

    fn list(&mut self, list: ElementRef<'_>, depth: usize, context: &Context, ordered: bool) {
        self.block(context);
        let start = list
            .attr("start")
            .and_then(|start| start.parse::<u64>().ok())
            .unwrap_or(1);
        let items = list
            .child_elements()
            .filter(|item| item.value().name() == "li");
        for (number, item) in (start..).zip(items) {
            if number != start {
                self.line(context);
            }
            let marker = if ordered {
                format!("{number}. ")
            } else {
                "- ".to_owned()
            };
            self.out.push_str(&marker);
            let inner = Context {
                prefix: format!("{}{}", context.prefix, " ".repeat(marker.len())),
                ..context.clone()
            };
            self.children(item, depth + 1, &inner);
            let trimmed = self.out.trim_end().len();
            self.out.truncate(trimmed);
        }
        self.block(context);
    }

    fn table(&mut self, table: ElementRef<'_>, context: &Context) {
        let rows = scraper::Selector::parse("tr").expect("static selector is valid CSS");
        let cells = scraper::Selector::parse("th, td").expect("static selector is valid CSS");
        self.block(context);
        for (index, row) in table.select(&rows).enumerate() {
            let values: Vec<String> = row
                .select(&cells)
                .map(|cell| {
                    let text = cell.text().collect::<Vec<_>>().join(" ");
                    escape(&text.split_whitespace().collect::<Vec<_>>().join(" "))
                        .replace('|', "\\|")
                })
                .collect();
            if values.is_empty() {
                continue;
            }
            if index > 0 {
                self.line(context);
            }
            let _ = write!(self.out, "| {} |", values.join(" | "));
            if index == 0 {
                self.line(context);
                let _ = write!(self.out, "|{}", " --- |".repeat(values.len()));
            }
        }
        self.block(context);
    }

    fn absolute(&self, href: &str) -> String {
        self.base
            .as_ref()
            .and_then(|base| base.join(href.trim()).ok())
            .map_or_else(|| href.trim().to_owned(), |url| url.to_string())
    }
}

/// Markdown punctuation in prose that would otherwise change the meaning.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '*' | '_' | '`' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Trailing spaces off each line, at most one blank line in a row, and the whole
/// result within [`MAX_FETCH_BYTES`].
fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.lines() {
        let line = line.trim_end();
        if line.trim_start_matches(['>', ' ']).is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
            out.push('\n');
            continue;
        }
        blank = 0;
        out.push_str(line);
        out.push('\n');
    }
    let mut out = out.trim().to_owned();
    if out.len() > MAX_FETCH_BYTES {
        let mut cut = MAX_FETCH_BYTES;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    out
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod tests;
