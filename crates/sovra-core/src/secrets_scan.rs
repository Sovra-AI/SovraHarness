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
    !find_secret_ranges(text).is_empty()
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

fn find_secret_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return ranges;
    }
    scan_pem_blocks(text, &mut ranges);
    scan_prefixed_tokens(text, &mut ranges);
    scan_jwts(text, &mut ranges);
    scan_assignments(text, &mut ranges);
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

fn scan_pem_blocks(text: &str, ranges: &mut Vec<(usize, usize)>) {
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
        if let Some(end_rel) = text[after_header..].find(&end_marker) {
            let end = after_header + end_rel + end_marker.len();
            ranges.push((start, end));
            search = end;
        } else {
            // Unclosed private key block: check for generic private key footer or redact to end of line.
            if let Some(fallback_rel) = text[after_header..].find(PRIVATE_KEY) {
                let end = after_header + fallback_rel + PRIVATE_KEY.len();
                ranges.push((start, end));
                search = end;
            } else {
                let end = text[after_header..]
                    .find('\n')
                    .map_or(text.len(), |offset| after_header + offset);
                ranges.push((start, end));
                search = end;
            }
        }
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

fn scan_prefixed_tokens(text: &str, ranges: &mut Vec<(usize, usize)>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    'outer: while i < bytes.len() {
        if !is_boundary_before(bytes, i) {
            i += 1;
            continue;
        }
        let rest = &bytes[i..];

        // AWS access key IDs: AKIA/ASIA + 16 uppercase alphanumeric chars.
        if (rest.starts_with(b"AKIA") || rest.starts_with(b"ASIA")) && rest.len() >= 20 {
            let end = i + 20;
            if bytes[i + 4..end]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && (end == bytes.len() || !is_token_char(bytes[end]))
            {
                ranges.push((i, end));
                i = end;
                continue;
            }
        }

        // Google API key: AIza + 35 [A-Za-z0-9_-]
        if rest.starts_with(b"AIza") && rest.len() >= 39 {
            let end = i + 39;
            if bytes[i + 4..end].iter().all(|&b| is_token_char(b))
                && (end == bytes.len() || !is_token_char(bytes[end]))
            {
                ranges.push((i, end));
                i = end;
                continue;
            }
        }

        // GitHub tokens.
        for prefix in [
            b"github_pat_".as_slice(),
            b"ghp_".as_slice(),
            b"gho_".as_slice(),
            b"ghu_".as_slice(),
            b"ghs_".as_slice(),
            b"ghr_".as_slice(),
        ] {
            if rest.starts_with(prefix) {
                let end = scan_token_end(bytes, i + prefix.len(), is_token_char);
                let tail_len = end - (i + prefix.len());
                if tail_len >= 20 && !looks_like_placeholder(&text[i..end]) {
                    ranges.push((i, end));
                    i = end;
                    continue 'outer;
                }
            }
        }

        // Slack tokens: xox[baprs]- + >=16 token chars.
        if rest.starts_with(b"xox")
            && rest.len() > 5
            && matches!(rest[3], b'b' | b'a' | b'p' | b'r' | b's')
            && rest[4] == b'-'
        {
            let end = scan_token_end(bytes, i + 5, is_token_char);
            if end - (i + 5) >= 16 && !looks_like_placeholder(&text[i..end]) {
                ranges.push((i, end));
                i = end;
                continue;
            }
        }

        // Provider / API keys.
        for (prefix, min_tail, alpha_only) in [
            (b"sk-ant-".as_slice(), 16usize, false),
            (b"sk-proj-".as_slice(), 16, false),
            (b"sk_live_".as_slice(), 16, false),
            (b"sk_test_".as_slice(), 16, false),
            (b"glpat-".as_slice(), 16, false),
            (b"hf_".as_slice(), 30, true),
        ] {
            if rest.starts_with(prefix) {
                let end = scan_token_end(bytes, i + prefix.len(), |b| {
                    if alpha_only {
                        b.is_ascii_alphabetic()
                    } else {
                        is_token_char(b)
                    }
                });
                let tail_len = end - (i + prefix.len());
                if tail_len >= min_tail
                    && (!alpha_only || end == bytes.len() || !is_token_char(bytes[end]))
                    && !looks_like_placeholder(&text[i..end])
                {
                    ranges.push((i, end));
                    i = end;
                    continue 'outer;
                }
            }
        }

        i += 1;
    }
}

fn is_b64url_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn scan_jwts(text: &str, ranges: &mut Vec<(usize, usize)>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i..].starts_with(b"eyJ") && is_boundary_before(bytes, i) {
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
                            ranges.push((i, s3_end));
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

fn scan_assignments(text: &str, ranges: &mut Vec<(usize, usize)>) {
    const LABELS: &[&str] = &[
        "api_key",
        "apikey",
        "secret_key",
        "secretkey",
        "access_token",
        "accesstoken",
        "private_key",
        "privatekey",
        "password",
        "passwd",
        "bearer",
    ];
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let mut matched_label = None;
        for label in LABELS {
            let len = label.len();
            if i + len <= bytes.len()
                && bytes[i..i + len].eq_ignore_ascii_case(label.as_bytes())
                && is_boundary_before(bytes, i)
            {
                let after = i + len;
                if after == bytes.len() || !bytes[after].is_ascii_alphanumeric() {
                    matched_label = Some((label, after));
                    break;
                }
            }
        }
        let Some((label, mut pos)) = matched_label else {
            i += 1;
            continue;
        };
        // Skip optional closing quote on JSON keys like `"api_key": "..."`.
        if pos < bytes.len() && matches!(bytes[pos], b'"' | b'\'') {
            pos += 1;
        }
        while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
            pos += 1;
        }
        let is_bearer = *label == "bearer";
        if is_bearer {
            if pos == i + label.len() {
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
            if !looks_like_placeholder(value) && shannon_entropy(value) >= MIN_SHANNON_ENTROPY {
                ranges.push((val_start, trimmed_end));
                i = val_end;
                continue;
            }
        }
        i = pos;
    }
}

fn looks_like_placeholder(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if lower.contains("example")
        || lower.contains("your_key")
        || lower.contains("your-key")
        || lower.contains("your_token")
        || lower.contains("your-token")
        || lower.contains("your_secret")
        || lower.contains("placeholder")
        || lower.contains("changeme")
        || lower.contains("replace_me")
        || lower.contains("dummy")
        || lower.contains("redacted")
        || lower.contains("xxxx")
    {
        return true;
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
}
