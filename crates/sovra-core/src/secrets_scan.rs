//! Pure-Rust deterministic secret and credential scanner.
//!
//! Runs before file indexing, embedding generation, memory commits, and
//! federated group responses so leaked keys and tokens are redacted or blocked
//! without network calls, external dependencies, or `unsafe` code.

const MIN_ENTROPY_TOKEN_LEN: usize = 20;
const MIN_SHANNON_ENTROPY: f64 = 3.5;

/// Placeholder written in place of a detected secret during redaction.
pub const REDACTED_SECRET: &str = "[REDACTED_SECRET]";

/// Result of redacting detected secrets from text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretScanResult {
    pub redacted: String,
    pub count: usize,
}

/// Returns `true` when `text` contains at least one recognizable secret or
/// high-entropy credential assignment.
pub fn contains_secret(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let mut sink = SecretSink::first();
    scan_pem_blocks(text, &mut sink);
    if sink.should_stop() {
        return true;
    }
    scan_prefixed_tokens(text, &mut sink);
    if sink.should_stop() {
        return true;
    }
    scan_jwts(text, &mut sink);
    if sink.should_stop() {
        return true;
    }
    scan_assignments(text, &mut sink);
    sink.found
}

/// Replaces every detected secret in `text` with [`REDACTED_SECRET`].
pub fn redact_secrets(text: &str) -> SecretScanResult {
    let ranges = find_secret_ranges(text);
    if ranges.is_empty() {
        return SecretScanResult {
            redacted: text.to_owned(),
            count: 0,
        };
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (start, end) in &ranges {
        out.push_str(&text[cursor..*start]);
        out.push_str(REDACTED_SECRET);
        cursor = *end;
    }
    out.push_str(&text[cursor..]);
    SecretScanResult {
        redacted: out,
        count: ranges.len(),
    }
}

/// The pieces of `text` that look like a secret, in order: for comparing two versions
/// of a file. They are secrets, so never show, log or keep them.
pub fn secrets_in(text: &str) -> Vec<&str> {
    find_secret_ranges(text)
        .into_iter()
        .map(|(start, end)| &text[start..end])
        .collect()
}

struct SecretSink<'a> {
    ranges: Option<&'a mut Vec<(usize, usize)>>,
    found: bool,
}

impl<'a> SecretSink<'a> {
    const fn first() -> Self {
        Self {
            ranges: None,
            found: false,
        }
    }

    const fn collect(ranges: &'a mut Vec<(usize, usize)>) -> Self {
        Self {
            ranges: Some(ranges),
            found: false,
        }
    }

    fn record(&mut self, start: usize, end: usize) -> bool {
        self.found = true;
        if let Some(ranges) = self.ranges.as_deref_mut() {
            ranges.push((start, end));
            false
        } else {
            true
        }
    }

    const fn should_stop(&self) -> bool {
        self.ranges.is_none() && self.found
    }
}

fn find_secret_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    if text.is_empty() {
        return ranges;
    }
    let mut sink = SecretSink::collect(&mut ranges);
    scan_pem_blocks(text, &mut sink);
    scan_prefixed_tokens(text, &mut sink);
    scan_jwts(text, &mut sink);
    scan_assignments(text, &mut sink);
    merge_ranges(&mut ranges);
    ranges
}

fn merge_ranges(ranges: &mut Vec<(usize, usize)>) {
    if ranges.len() <= 1 {
        return;
    }
    ranges.sort_unstable_by_key(|&(start, end)| (start, std::cmp::Reverse(end)));
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges.drain(..) {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            if end > last.1 {
                last.1 = end;
            }
        } else {
            merged.push((start, end));
        }
    }
    *ranges = merged;
}

fn scan_pem_blocks(text: &str, sink: &mut SecretSink<'_>) {
    const BEGIN: &str = "-----BEGIN ";
    const END_PREFIX: &str = "-----END ";
    const PRIVATE_KEY: &str = "PRIVATE KEY-----";

    let mut search = 0;
    while let Some(rel) = text[search..].find(BEGIN) {
        let start = search + rel;
        let header_after = start + BEGIN.len();
        let Some(header_end_rel) = text[header_after..].find("-----") else {
            break;
        };
        let label = &text[header_after..header_after + header_end_rel];
        let after_header = header_after + header_end_rel + 5;
        let is_private_key = label.ends_with("PRIVATE KEY")
            && label
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ');
        if !is_private_key {
            search = after_header;
            continue;
        }
        let end_marker = format!("{END_PREFIX}{label}-----");
        let end = if let Some(end_rel) = text[after_header..].find(&end_marker) {
            after_header + end_rel + end_marker.len()
        } else if let Some(fallback_rel) = text[after_header..].find(PRIVATE_KEY) {
            // Unclosed private key block: check for generic private key footer or redact to end of line.
            after_header + fallback_rel + PRIVATE_KEY.len()
        } else {
            text[after_header..]
                .find('\n')
                .map_or(text.len(), |offset| after_header + offset)
        };
        if sink.record(start, end) {
            return;
        }
        search = end;
    }
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_boundary_before(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !is_token_char(bytes[pos - 1])
}

fn scan_token_end(bytes: &[u8], start: usize, predicate: impl Fn(u8) -> bool) -> usize {
    let mut i = start;
    while i < bytes.len() && predicate(bytes[i]) {
        i += 1;
    }
    i
}

fn match_aws_or_google(bytes: &[u8], start: usize, rest: &[u8]) -> Option<usize> {
    if rest.len() < 20 {
        return None;
    }
    match rest[1] {
        // AWS access key IDs: AKIA/ASIA + 16 uppercase alphanumeric chars.
        b'K' | b'S' if rest.starts_with(b"AKIA") || rest.starts_with(b"ASIA") => {
            let end = start + 20;
            if bytes[start + 4..end]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && (end == bytes.len() || !is_token_char(bytes[end]))
            {
                return Some(end);
            }
        }
        // Google API key: AIza + 35 [A-Za-z0-9_-]
        b'I' if rest.len() >= 39 && rest.starts_with(b"AIza") => {
            let end = start + 39;
            if bytes[start + 4..end].iter().all(|&b| is_token_char(b))
                && (end == bytes.len() || !is_token_char(bytes[end]))
            {
                return Some(end);
            }
        }
        _ => {}
    }
    None
}

fn match_prefixed_tail(
    text: &str,
    bytes: &[u8],
    start: usize,
    prefix_len: usize,
    min_tail: usize,
) -> Option<usize> {
    let end = scan_token_end(bytes, start + prefix_len, is_token_char);
    if end - (start + prefix_len) >= min_tail && !looks_like_placeholder(&text[start..end]) {
        Some(end)
    } else {
        None
    }
}

fn match_github_or_gitlab(text: &str, bytes: &[u8], start: usize, rest: &[u8]) -> Option<usize> {
    if rest.len() < 22 {
        return None;
    }
    match rest[1] {
        b'i' if rest.starts_with(b"github_pat_") => {
            match_prefixed_tail(text, bytes, start, b"github_pat_".len(), 20)
        }
        b'h' if matches!(rest[2], b'p' | b'o' | b'u' | b's' | b'r') && rest[3] == b'_' => {
            match_prefixed_tail(text, bytes, start, 4, 20)
        }
        b'l' if rest.starts_with(b"glpat-") => {
            match_prefixed_tail(text, bytes, start, b"glpat-".len(), 16)
        }
        _ => None,
    }
}

fn match_slack(text: &str, bytes: &[u8], start: usize, rest: &[u8]) -> Option<usize> {
    if rest.len() >= 21
        && rest.starts_with(b"xox")
        && matches!(rest[3], b'b' | b'a' | b'p' | b'r' | b's')
        && rest[4] == b'-'
    {
        match_prefixed_tail(text, bytes, start, 5, 16)
    } else {
        None
    }
}

fn match_provider_sk(text: &str, bytes: &[u8], start: usize, rest: &[u8]) -> Option<usize> {
    if rest.len() < 23 || rest[1] != b'k' {
        return None;
    }
    match rest[2] {
        b'-' if rest.starts_with(b"sk-ant-") => {
            match_prefixed_tail(text, bytes, start, b"sk-ant-".len(), 16)
        }
        b'-' if rest.starts_with(b"sk-proj-") => {
            match_prefixed_tail(text, bytes, start, b"sk-proj-".len(), 16)
        }
        b'_' if rest.starts_with(b"sk_live_") || rest.starts_with(b"sk_test_") => {
            match_prefixed_tail(text, bytes, start, 8, 16)
        }
        _ => None,
    }
}

fn match_huggingface(text: &str, bytes: &[u8], start: usize, rest: &[u8]) -> Option<usize> {
    if rest.len() < 33 || !rest.starts_with(b"hf_") {
        return None;
    }
    let end = scan_token_end(bytes, start + 3, |b| b.is_ascii_alphabetic());
    if end - (start + 3) >= 30
        && (end == bytes.len() || !is_token_char(bytes[end]))
        && !looks_like_placeholder(&text[start..end])
    {
        Some(end)
    } else {
        None
    }
}

fn scan_prefixed_tokens(text: &str, sink: &mut SecretSink<'_>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && !is_token_char(bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        let rest = &bytes[start..];
        let matched = match bytes[start] {
            b'A' => match_aws_or_google(bytes, start, rest),
            b'g' => match_github_or_gitlab(text, bytes, start, rest),
            b'x' => match_slack(text, bytes, start, rest),
            b's' => match_provider_sk(text, bytes, start, rest),
            b'h' => match_huggingface(text, bytes, start, rest),
            _ => None,
        };
        if let Some(end) = matched {
            if sink.record(start, end) {
                return;
            }
            i = end;
            continue;
        }
        // Interior positions of a token run never satisfy `is_boundary_before`.
        i += 1;
        while i < bytes.len() && is_token_char(bytes[i]) {
            i += 1;
        }
    }
}

fn is_b64url_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn scan_jwts(text: &str, sink: &mut SecretSink<'_>) {
    let bytes = text.as_bytes();
    // Minimum JWT length: 13 (header) + 1 ('.') + 13 (payload) + 1 ('.') + 10 (sig) = 38.
    if bytes.len() < 38 {
        return;
    }
    let last_start = bytes.len() - 38;
    let mut i = 0;
    while i <= last_start {
        let Some(rel) = bytes[i..=last_start].iter().position(|&b| b == b'e') else {
            break;
        };
        i += rel;
        if bytes[i + 1] == b'y' && bytes[i + 2] == b'J' && is_boundary_before(bytes, i) {
            let s1_end = scan_token_end(bytes, i + 3, is_b64url_char);
            if s1_end - i >= 13 && s1_end + 4 < bytes.len() && bytes[s1_end] == b'.' {
                let s2_start = s1_end + 1;
                if bytes[s2_start..].starts_with(b"eyJ") {
                    let s2_end = scan_token_end(bytes, s2_start + 3, is_b64url_char);
                    if s2_end - s2_start >= 13 && s2_end + 1 < bytes.len() && bytes[s2_end] == b'.'
                    {
                        let s3_start = s2_end + 1;
                        let s3_end = scan_token_end(bytes, s3_start, is_b64url_char);
                        if s3_end - s3_start >= 10
                            && (s3_end == bytes.len() || !is_token_char(bytes[s3_end]))
                        {
                            if sink.record(i, s3_end) {
                                return;
                            }
                            i = s3_end;
                            continue;
                        }
                    }
                }
            }
        }
        i += 1;
    }
}

fn is_value_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=' | b'~')
}

fn assignment_labels_for(first: u8) -> &'static [&'static str] {
    match first.to_ascii_lowercase() {
        b'a' => &["api_key", "apikey", "access_token", "accesstoken"],
        b's' => &["secret_key", "secretkey"],
        b'p' => &["private_key", "privatekey", "password", "passwd"],
        b'b' => &["bearer"],
        _ => &[],
    }
}

/// The label that starts at `at`, and where it ends.
fn label_at(bytes: &[u8], at: usize) -> Option<(&'static str, usize)> {
    assignment_labels_for(bytes[at]).iter().find_map(|&label| {
        let after = at + label.len();
        (starts_with_ci(&bytes[at..], label.as_bytes())
            && bytes.get(after).is_none_or(|b| !b.is_ascii_alphanumeric()))
        .then_some((label, after))
    })
}

/// The label a longer name ends with, as in `DB_PASSWORD`. "Bearer" is a word before a
/// key and not the name of one, so it is never part of a longer name.
fn label_ending(bytes: &[u8], start: usize, end: usize) -> Option<(&'static str, usize)> {
    (start + 1..end)
        .filter(|&at| matches!(bytes[at - 1], b'_' | b'-'))
        .filter_map(|at| label_at(bytes, at))
        .find(|&(label, after)| after == end && label != "bearer")
}

fn scan_assignments(text: &str, sink: &mut SecretSink<'_>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && !is_token_char(bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        let whole = label_at(bytes, start);
        let Some((label, mut pos)) = whole.or_else(|| {
            let end = scan_token_end(bytes, start, is_token_char);
            i = end;
            label_ending(bytes, start, end)
        }) else {
            // Interior positions of a token run never satisfy `is_boundary_before`.
            continue;
        };
        let longer_name = whole.is_none();
        // Skip optional closing quote on JSON keys like `"api_key": "..."`.
        if pos < bytes.len() && matches!(bytes[pos], b'"' | b'\'') {
            pos += 1;
        }
        while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
            pos += 1;
        }
        let is_bearer = label == "bearer";
        if is_bearer {
            if pos == start + label.len() {
                i = pos;
                continue;
            }
            // Optional separator after Bearer.
            if pos < bytes.len() && matches!(bytes[pos], b':' | b'=') {
                pos += 1;
                while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
                    pos += 1;
                }
            }
        } else {
            if pos >= bytes.len() || !matches!(bytes[pos], b':' | b'=') {
                i = pos;
                continue;
            }
            pos += 1;
            while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
                pos += 1;
            }
        }
        if pos >= bytes.len() {
            break;
        }
        let quote = if matches!(bytes[pos], b'"' | b'\'') {
            let q = bytes[pos];
            pos += 1;
            Some(q)
        } else {
            None
        };
        let val_start = pos;
        let val_end = if let Some(q) = quote {
            scan_token_end(bytes, val_start, |b| {
                b != q && b != b'\n' && b != b'\r' && b != b' ' && b != b'\t'
            })
        } else {
            scan_token_end(bytes, val_start, is_value_char)
        };
        // Strip trailing punctuation often attached in prose/code.
        let mut trimmed_end = val_end;
        while trimmed_end > val_start
            && matches!(bytes[trimmed_end - 1], b',' | b';' | b'.' | b')' | b']')
        {
            trimmed_end -= 1;
        }
        if trimmed_end - val_start >= MIN_ENTROPY_TOKEN_LEN {
            let value = &text[val_start..trimmed_end];
            // Code is full of `db_password = settings.database.password`. What people
            // really use as a key has a digit in it.
            let like_code = longer_name && !value.bytes().any(|b| b.is_ascii_digit());
            if !like_code
                && !looks_like_placeholder(value)
                && shannon_entropy(value) >= MIN_SHANNON_ENTROPY
            {
                if sink.record(val_start, trimmed_end) {
                    return;
                }
                i = val_end;
                continue;
            }
        }
        i = pos;
    }
}

fn starts_with_ci(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

fn looks_like_placeholder(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() < 4 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        let rest = &bytes[i..];
        let hit = match b.to_ascii_lowercase() {
            b'e' => starts_with_ci(rest, b"example"),
            b'y' => {
                starts_with_ci(rest, b"your_key")
                    || starts_with_ci(rest, b"your-key")
                    || starts_with_ci(rest, b"your_token")
                    || starts_with_ci(rest, b"your-token")
                    || starts_with_ci(rest, b"your_secret")
            }
            b'p' => starts_with_ci(rest, b"placeholder"),
            b'c' => starts_with_ci(rest, b"changeme"),
            b'r' => starts_with_ci(rest, b"replace_me") || starts_with_ci(rest, b"redacted"),
            b'd' => starts_with_ci(rest, b"dummy"),
            b'x' => starts_with_ci(rest, b"xxxx"),
            _ => false,
        };
        if hit {
            return true;
        }
    }
    false
}

fn shannon_entropy(value: &str) -> f64 {
    let bytes = value.as_bytes();
    if bytes.is_empty() {
        return 0.0;
    }
    let mut counts = [0u32; 256];
    for &b in bytes {
        counts[usize::from(b)] += 1;
    }
    #[allow(
        clippy::cast_precision_loss,
        reason = "byte lengths fit cleanly in f64"
    )]
    let len = bytes.len() as f64;
    let mut entropy = 0.0_f64;
    for count in counts {
        if count > 0 {
            let p = f64::from(count) / len;
            entropy -= p * p.log2();
        }
    }
    entropy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_redacts_pem_private_key() {
        let input = "before\n-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA12345\n-----END RSA PRIVATE KEY-----\nafter";
        assert!(contains_secret(input));
        let res = redact_secrets(input);
        assert_eq!(res.count, 1);
        assert_eq!(res.redacted, format!("before\n{REDACTED_SECRET}\nafter"));
        assert!(!contains_secret(&res.redacted));
    }

    #[test]
    fn detects_provider_and_cloud_tokens() {
        let samples = [
            "aws=AKIAIOSFODNN7EXAMPLE",
            "asia=ASIA9876543210ABCDEF",
            "gh=ghp_1234567890abcdefghijklmnop",
            "pat=github_pat_11ABCDEFG_1234567890abcdefghij",
            "slack=xoxb-1234567890-1234567890-abcdefghij",
            "ant=sk-ant-api03-abcdefghijklmnop123456",
            "proj=sk-proj-abcdefghijklmnop123456",
            "stripe=sk_live_51AbCdEfGhIjKlMnOpQr",
            "test_stripe=sk_test_51AbCdEfGhIjKlMnOpQr",
            "google=AIzaSyAbCdEfGhIjKlMnOpQrStUvWxYz0123456",
            "gitlab=glpat-abcdefghijklmnopqrst",
            "hf=hf_abcdefghijklmnopqrstuvwxyzABCD",
        ];
        for sample in samples {
            assert!(contains_secret(sample), "expected secret in: {sample}");
            let res = redact_secrets(sample);
            assert_eq!(res.count, 1, "expected 1 redaction in: {sample}");
            assert!(res.redacted.contains(REDACTED_SECRET));
        }
    }

    #[test]
    fn detects_jwt_tokens() {
        let jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4ifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let input = format!("Authorization token is {jwt}.");
        assert!(contains_secret(&input));
        let res = redact_secrets(&input);
        assert_eq!(res.count, 1);
        assert_eq!(
            res.redacted,
            format!("Authorization token is {REDACTED_SECRET}.")
        );
    }

    #[test]
    fn detects_high_entropy_assignments_and_skips_placeholders() {
        let real = r#"{"api_key": "rT9!kL2#mN5$pQ8%vX1&zB4"}"#;
        // Wait: ! # $ % & break non-quoted; quoted accepts them.
        assert!(contains_secret(real));
        let res = redact_secrets(real);
        assert_eq!(res.count, 1);
        assert_eq!(
            res.redacted,
            format!(r#"{{"api_key": "{REDACTED_SECRET}"}}"#)
        );

        let bearer = "Authorization: Bearer qW3eR7tY9uI1oP5aS8dF2gH6jK";
        assert!(contains_secret(bearer));
        let res = redact_secrets(bearer);
        assert_eq!(res.count, 1);
        assert_eq!(
            res.redacted,
            format!("Authorization: Bearer {REDACTED_SECRET}")
        );

        let placeholder = "api_key=your_key_example_1234567890";
        assert!(!contains_secret(placeholder));
        assert!(!contains_secret("password=xxxxxxxxxxxxxxxxxxxxxxxx"));
    }

    #[test]
    fn avoids_false_positives_on_prose_urls_and_unlabeled_hashes() {
        let benign = [
            "Hello, world! This is a normal note about coffee in Lisbon.",
            "https://example.com/docs/knowledge-system/overview?page=2",
            "SHA-256: 07609e5bd33aad37900b3fd62f4ec96f6daec88ca4d46b9d8b928bfababf6ea0",
            "short api_key=abc123 is fine",
            "The password reset instructions are in chapter 4.",
        ];
        for text in benign {
            assert!(!contains_secret(text), "unexpected secret in: {text}");
            let res = redact_secrets(text);
            assert_eq!(res.count, 0);
            assert_eq!(res.redacted, text);
        }
    }

    #[test]
    fn finds_a_password_under_a_longer_name_and_leaves_code_alone() {
        // Put together here so that no scanner takes this file for one that holds a key.
        let value = ["rT9xkL2mN5p", "Q8vX1zB4wY7"].concat();
        for name in [
            "DB_PASSWORD",
            "POSTGRES_PASSWORD",
            "MY_APP_API_KEY",
            "stripe-secret_key",
            "django_secret_key",
        ] {
            for text in [
                format!("{name}={value}"),
                format!("{name}: \"{value}\""),
                format!("{{\"{name}\": \"{value}\"}}"),
                format!("export {name}='{value}'\n"),
            ] {
                assert!(contains_secret(&text), "missed under {name}");
                assert_eq!(redact_secrets(&text).count, 1);
                assert!(!redact_secrets(&text).redacted.contains(&value));
            }
        }
        for text in [
            "let db_password = settings.database.connection_password;",
            "user_password: Option<SecretStringOfTheAccount>,",
            "new_access_token = self.credentials.access_token.clone()",
            "DB_PASSWORD_FILE=/run/secrets/rT9xkL2mN5pQ8vX1zB4wY7",
            "DB_PASSWORD=changeme-1234567890-abcdefg",
            "DB_PASSWORD=short1",
            "xpassword=rT9xkL2mN5pQ8vX1zB4wY7",
        ] {
            assert!(!contains_secret(text), "unexpected secret in: {text}");
        }
    }

    #[test]
    fn handles_multibyte_utf8_safely() {
        let input = "مرحبا 日本語 🙂 key ghp_1234567890abcdefghijklmnop — fin";
        assert!(contains_secret(input));
        let res = redact_secrets(input);
        assert_eq!(res.count, 1);
        assert_eq!(
            res.redacted,
            format!("مرحبا 日本語 🙂 key {REDACTED_SECRET} — fin")
        );
    }

    #[test]
    fn respects_token_boundaries_placeholders_and_chained_assignments() {
        assert!(!contains_secret("foo-ghp_1234567890abcdefghijklmnop"));
        assert!(!contains_secret("1api_key=rT9!kL2#mN5$pQ8%vX1&zB4"));
        assert!(!contains_secret("api_key=YOUR_KEY_EXAMPLE_1234567890"));
        assert!(!contains_secret("ghp_PLACEHOLDER123456789012345"));
        let chained = r#"password=short api_key="rT9!kL2#mN5$pQ8%vX1&zB4""#;
        assert!(contains_secret(chained));
        let res = redact_secrets(chained);
        assert_eq!(res.count, 1);
        assert_eq!(
            res.redacted,
            format!(r#"password=short api_key="{REDACTED_SECRET}""#)
        );
        // Exact minimum-length JWT (13 + 1 + 13 + 1 + 10 = 38 bytes) at EOF.
        let min_jwt = "eyJ0123456789.eyJ0123456789.0123456789";
        assert_eq!(min_jwt.len(), 38);
        assert!(contains_secret(min_jwt));
        assert_eq!(redact_secrets(min_jwt).redacted, REDACTED_SECRET);
        // Empty input.
        assert!(!contains_secret(""));
        assert_eq!(redact_secrets("").count, 0);
    }
}
