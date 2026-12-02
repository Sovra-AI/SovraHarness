//! Rules for the Code helper's `webfetch` tool, kept to `OpenCode`'s numbers: which
//! URLs may be fetched, what an "always allow" approval saves, which replies are
//! text, and the bounds. The adapter does the HTTP and re-checks every redirect hop
//! against the permission rules before following it.

use url::Url;

/// Largest reply body read, as `OpenCode` (5 MiB).
pub const MAX_FETCH_BYTES: usize = 5 * 1024 * 1024;
pub const DEFAULT_FETCH_TIMEOUT_SECS: u64 = 30;
pub const MAX_FETCH_TIMEOUT_SECS: u64 = 120;
/// Redirects followed before giving up.
pub const MAX_FETCH_REDIRECTS: usize = 10;

/// What the helper wants the page turned into.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FetchFormat {
    #[default]
    Markdown,
    Text,
    Html,
}

impl FetchFormat {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "markdown" => Some(Self::Markdown),
            "text" => Some(Self::Text),
            "html" => Some(Self::Html),
            _ => None,
        }
    }

    /// The `Accept` header `OpenCode` sends for this format.
    pub fn accept(self) -> &'static str {
        match self {
            Self::Markdown => {
                "text/markdown;q=1.0, text/x-markdown;q=0.9, text/plain;q=0.8, text/html;q=0.7, */*;q=0.1"
            }
            Self::Text => "text/plain;q=1.0, text/markdown;q=0.9, text/html;q=0.8, */*;q=0.1",
            Self::Html => {
                "text/html;q=1.0, application/xhtml+xml;q=0.9, text/plain;q=0.8, text/markdown;q=0.7, */*;q=0.1"
            }
        }
    }
}

/// One fetch the helper asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebFetchRequest {
    /// Already through [`fetch_url`]: http(s), no credentials, no fragment.
    pub url: String,
    pub format: FetchFormat,
    pub timeout: std::time::Duration,
}

impl WebFetchRequest {
    /// Validates the helper's arguments, applying the default and maximum timeout.
    pub fn new(url: &str, format: FetchFormat, timeout_secs: Option<f64>) -> Result<Self, String> {
        let timeout = match timeout_secs {
            Some(seconds) => std::time::Duration::try_from_secs_f64(seconds)
                .map_err(|_| "timeout must be a finite positive number")?,
            None => std::time::Duration::from_secs(DEFAULT_FETCH_TIMEOUT_SECS),
        };
        if timeout.is_zero() || timeout > std::time::Duration::from_secs(MAX_FETCH_TIMEOUT_SECS) {
            return Err(format!(
                "timeout must be greater than zero and no more than {MAX_FETCH_TIMEOUT_SECS} seconds"
            ));
        }
        Ok(Self {
            url: fetch_url(url)?,
            format,
            timeout,
        })
    }
}

/// The URL as permission rules see it. The fragment is never sent and would stop a
/// rule for the exact URL from matching; credentials are refused because
/// `https://docs.rs@evil.com` goes to evil.com while looking like docs.rs.
pub fn fetch_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let without_fragment = raw.split('#').next().unwrap_or_default();
    let url = Url::parse(without_fragment).map_err(|_| format!("{raw} isn't a web address"))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err("The URL must use http:// or https://".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("The URL must not include a user name or password".to_owned());
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(format!("{raw} has no host"));
    }
    Ok(without_fragment.to_owned())
}

/// Where a redirect from `from` to `location` goes, checked like the first URL.
pub fn redirect_target(from: &str, location: &str) -> Result<String, String> {
    let base = Url::parse(from).map_err(|_| format!("{from} isn't a web address"))?;
    let mut next = base
        .join(location.trim())
        .map_err(|_| format!("The page redirected to an invalid address ({location})"))?;
    next.set_fragment(None);
    fetch_url(next.as_str())
}

/// What "Always allow" saves for a fetch, as `OpenCode`: the site's origin and
/// everything under it. A URL whose site has credentials, whitespace, `\` or a
/// wildcard character saves only itself, and one with a wildcard saves nothing,
/// because rules treat `*` and `?` as wildcards.
pub fn site_patterns(url: &str) -> Vec<String> {
    if let Some(origin) = origin(url) {
        return vec![origin.to_owned(), format!("{origin}/*")];
    }
    if url.contains(['*', '?']) {
        Vec::new()
    } else {
        vec![url.to_owned()]
    }
}

/// `https://host[:port]` when the URL starts with a plain origin followed by `/`,
/// `\`, `?`, `#` or nothing.
fn origin(url: &str) -> Option<&str> {
    let lower = url
        .get(..8)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let scheme = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return None;
    };
    let rest = &url[scheme..];
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    let plain = !host.is_empty()
        && !host
            .chars()
            .any(|c| c == '@' || c == '*' || c.is_whitespace());
    plain.then(|| &url[..scheme + end])
}

/// The media type without parameters, lower-cased.
pub fn mime_of(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// Whether a reply of this media type is read as text (`OpenCode`'s list). An empty
/// type counts as text.
pub fn is_textual(mime: &str) -> bool {
    mime.is_empty()
        || mime.starts_with("text/")
        || mime == "application/json"
        || mime.ends_with("+json")
        || mime == "application/xml"
        || mime.ends_with("+xml")
        || mime == "application/javascript"
        || mime == "application/x-javascript"
}

#[cfg(test)]
mod tests {
    use super::{
        FetchFormat, WebFetchRequest, fetch_url, is_textual, mime_of, redirect_target,
        site_patterns,
    };

    #[test]
    fn urls_drop_the_fragment_and_refuse_credentials_and_other_schemes() {
        assert_eq!(
            fetch_url(" https://docs.rs/tokio#spawn "),
            Ok("https://docs.rs/tokio".to_owned())
        );
        assert!(fetch_url("https://docs.rs@evil.com/").is_err());
        assert!(fetch_url("https://user:pw@example.com/").is_err());
        assert!(fetch_url("file:///etc/passwd").is_err());
        assert!(fetch_url("ftp://example.com/").is_err());
        assert!(fetch_url("not a url").is_err());
    }

    #[test]
    fn redirects_resolve_relative_locations_and_are_checked() {
        assert_eq!(
            redirect_target("https://example.com/a/b", "../c#top"),
            Ok("https://example.com/c".to_owned())
        );
        assert_eq!(
            redirect_target("https://example.com/", "https://other.org/x"),
            Ok("https://other.org/x".to_owned())
        );
        assert!(redirect_target("https://example.com/", "file:///etc/passwd").is_err());
        assert!(redirect_target("https://example.com/", "https://a@b.com/").is_err());
    }

    #[test]
    fn always_allow_saves_the_site() {
        assert_eq!(
            site_patterns("https://docs.rs/tokio/latest/"),
            ["https://docs.rs", "https://docs.rs/*"]
        );
        assert_eq!(
            site_patterns("http://localhost:3000"),
            ["http://localhost:3000", "http://localhost:3000/*"]
        );
        assert_eq!(
            site_patterns("https://opencode.ai@evil.com/"),
            ["https://opencode.ai@evil.com/"]
        );
        assert_eq!(
            site_patterns("https://*.example.com/"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn requests_bound_the_timeout() {
        for timeout in [0.0, -1.0, 120.01, f64::INFINITY, f64::NAN] {
            assert!(
                WebFetchRequest::new("https://example.com", FetchFormat::Text, Some(timeout))
                    .is_err()
            );
        }
        let request = WebFetchRequest::new("https://example.com", FetchFormat::Text, Some(0.125))
            .expect("fractional timeout");
        assert_eq!(request.timeout, std::time::Duration::from_millis(125));
        let default =
            WebFetchRequest::new("https://example.com", FetchFormat::default(), None).expect("ok");
        assert_eq!(default.timeout, std::time::Duration::from_secs(30));
        assert_eq!(default.format, FetchFormat::Markdown);
        assert_eq!(FetchFormat::parse("html"), Some(FetchFormat::Html));
        assert_eq!(FetchFormat::parse("pdf"), None);
    }

    #[test]
    fn only_textual_replies_are_read() {
        assert_eq!(mime_of("Text/HTML; charset=utf-8"), "text/html");
        for mime in [
            "",
            "text/html",
            "application/json",
            "application/ld+json",
            "image/svg+xml",
        ] {
            assert!(is_textual(mime), "{mime}");
        }
        for mime in ["image/png", "application/pdf", "application/octet-stream"] {
            assert!(!is_textual(mime), "{mime}");
        }
    }
}
