//! Project-relative path patterns for permission rules.

use serde::{Deserialize, Serialize};

/// A `/`-separated glob relative to the project root. `*` and `?` stay inside one
/// folder; a whole `**` segment matches any number of folders, including none. Patterns
/// can never name anything outside the project, so a rule can't widen confinement.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PathPattern(String);

impl PathPattern {
    /// A pattern from user text; `None` when empty, absolute, or using `..`.
    pub fn new(pattern: &str) -> Option<Self> {
        let trimmed = pattern.trim();
        let trimmed = trimmed.strip_prefix("./").unwrap_or(trimmed);
        let valid = !trimmed.is_empty()
            && !trimmed.starts_with('/')
            && trimmed
                .split('/')
                .all(|segment| !segment.is_empty() && segment != "..");
        valid.then(|| Self(trimmed.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `relative` (a `/`-separated project-relative path) matches.
    pub fn matches(&self, relative: &str) -> bool {
        Self::matches_text(&self.0, relative)
    }

    /// As [`Self::matches`], for a file system that ignores letter case (macOS and
    /// Windows) when `ignore_case` is set: there `prod.ENV` is the file `prod.env`,
    /// so a rule about one must cover the other.
    pub fn matches_folding(&self, relative: &str, ignore_case: bool) -> bool {
        if ignore_case {
            Self::matches_text(&self.0.to_lowercase(), &relative.to_lowercase())
        } else {
            self.matches(relative)
        }
    }

    fn matches_text(pattern: &str, relative: &str) -> bool {
        if !pattern.contains(['*', '?']) {
            return pattern == relative;
        }
        if pattern == "**" {
            return true;
        }
        let path: Vec<&str> = relative.split('/').collect();
        let mut reachable = vec![false; path.len() + 1];
        reachable[0] = true;
        for segment in pattern.split('/') {
            if segment == "**" {
                for i in 1..reachable.len() {
                    reachable[i] |= reachable[i - 1];
                }
            } else {
                for i in (1..reachable.len()).rev() {
                    reachable[i] = reachable[i - 1] && wildcard(segment, path[i - 1]);
                }
                reachable[0] = false;
            }
        }
        reachable[path.len()]
    }
}

/// Wildcards on Unicode characters, with constant scratch space and no recursion.
/// Only the latest star needs retrying: earlier stars cannot improve a suffix that
/// already matched. Worst-case work is bounded by pattern length × text length.
pub(super) fn wildcard(pattern: &str, text: &str) -> bool {
    let mut pattern = pattern.chars();
    let mut text = text.chars();
    let mut star = None;
    loop {
        let mut next_pattern = pattern.clone();
        let mut next_text = text.clone();
        match (next_pattern.next(), next_text.next()) {
            (Some('*'), _) => {
                pattern = next_pattern;
                star = Some((pattern.clone(), text.clone()));
                if pattern.as_str().is_empty() {
                    return true;
                }
            }
            (None, None) => return true,
            (Some(p), Some(t)) if p == '?' || p == t => {
                pattern = next_pattern;
                text = next_text;
            }
            _ => {
                let Some((after_star, consumed)) = &mut star else {
                    return false;
                };
                if consumed.next().is_none() {
                    return false;
                }
                pattern = after_star.clone();
                text = consumed.clone();
            }
        }
    }
}

/// Scores a project-relative `path` against a fuzzy file `query`.
///
/// Every whitespace-separated token must match as a case-insensitive
/// subsequence. Rewards exact filenames, filename prefixes, contiguous runs,
/// word/path boundaries, filename hits, and shorter paths. Returns `None` when
/// the query is empty or any token does not match.
pub fn fuzzy_file_score(path: &str, query: &str) -> Option<i64> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let normalized = path.replace('\\', "/").to_lowercase();
    let file_start = normalized.rfind('/').map_or(0, |index| index + 1);
    let file_name = &normalized[file_start..];
    let chars: Vec<char> = normalized.chars().collect();
    let file_char_start = normalized[..file_start].chars().count();

    let mut total: i64 = 0;
    for token in &tokens {
        if file_name == token.as_str() {
            total += 10_000;
            continue;
        }
        if file_name.starts_with(token.as_str()) {
            total += 5_000;
            continue;
        }
        if let Some(pos) = file_name.find(token.as_str()) {
            total += 2_000_i64 - i64::try_from(pos).unwrap_or(1_000).min(1_000);
            continue;
        }
        if let Some(pos) = normalized.find(token.as_str()) {
            total += 1_000_i64 - i64::try_from(pos).unwrap_or(500).min(500);
            continue;
        }
        total += fuzzy_subsequence_score(&chars, file_char_start, token)?;
    }
    Some(total - i64::try_from(chars.len()).unwrap_or(i64::MAX / 2))
}

fn fuzzy_subsequence_score(path: &[char], file_start: usize, token: &str) -> Option<i64> {
    let mut score: i64 = 0;
    let mut cursor = 0;
    let mut previous: Option<usize> = None;
    for wanted in token.chars() {
        // Prefer a boundary or filename match among candidates; fall back to the first hit.
        let mut best: Option<(usize, i64)> = None;
        for (index, &ch) in path.iter().enumerate().skip(cursor) {
            if ch != wanted {
                continue;
            }
            let consecutive = previous.is_some_and(|prev| prev + 1 == index);
            let boundary = index == 0 || matches!(path[index - 1], '/' | '_' | '-' | '.' | ' ');
            let in_file = index >= file_start;
            let bonus = 10
                + if consecutive { 25 } else { 0 }
                + if boundary { 20 } else { 0 }
                + if in_file { 15 } else { 0 };
            if best.is_none_or(|(_, best_bonus)| bonus > best_bonus) {
                best = Some((index, bonus));
            }
            if consecutive || (boundary && in_file) {
                break;
            }
        }
        let (matched, bonus) = best?;
        if let Some(prev) = previous {
            score -= i64::try_from(matched.saturating_sub(prev + 1)).unwrap_or(0);
        }
        score += bonus;
        previous = Some(matched);
        cursor = matched + 1;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::{PathPattern, fuzzy_file_score};

    #[test]
    fn letter_case_is_ignored_only_when_asked() {
        let env = pattern("**/*.env");
        assert!(!env.matches("config/prod.ENV"));
        assert!(!env.matches_folding("config/prod.ENV", false));
        assert!(env.matches_folding("config/prod.ENV", true));
        let secrets = pattern("secrets/**");
        assert!(secrets.matches_folding("Secrets/key.pem", true));
        assert!(pattern("Secrets/key.pem").matches_folding("secrets/KEY.pem", true));
        assert!(!secrets.matches_folding("Secrets/key.pem", false));
    }

    #[test]
    fn fuzzy_file_score_ranks_exact_prefix_substring_then_fuzzy() {
        let exact = fuzzy_file_score("src/main.rs", "main.rs").unwrap();
        let prefix = fuzzy_file_score("src/main_window.rs", "main").unwrap();
        let substring = fuzzy_file_score("src/domain_main.rs", "main").unwrap();
        let fuzzy = fuzzy_file_score("crates/sovra-ui/src/code_view.rs", "cv").unwrap();
        let scattered = fuzzy_file_score("crates/other/src/a_very_long_file.rs", "cv").unwrap();
        assert!(exact > prefix, "{exact} vs {prefix}");
        assert!(prefix > substring, "{prefix} vs {substring}");
        assert!(substring > fuzzy, "{substring} vs {fuzzy}");
        assert!(fuzzy > scattered, "{fuzzy} vs {scattered}");
        assert_eq!(fuzzy_file_score("src/main.rs", "   "), None);
        assert_eq!(fuzzy_file_score("src/main.rs", "zzz"), None);
        assert!(fuzzy_file_score("crates/sovra-ui/src/code_view.rs", "ui cv").is_some());
        assert_eq!(
            fuzzy_file_score("crates/sovra-core/src/code/glob.rs", "ui cv"),
            None
        );
    }

    fn pattern(text: &str) -> PathPattern {
        PathPattern::new(text).expect("valid pattern")
    }

    #[test]
    fn star_stays_inside_one_folder() {
        let rust = pattern("src/*.rs");
        assert!(rust.matches("src/lib.rs"));
        assert!(!rust.matches("src/code/mod.rs"));
        assert!(!rust.matches("lib.rs"));
    }

    #[test]
    fn double_star_crosses_any_number_of_folders_including_none() {
        let env = pattern("**/*.env");
        assert!(env.matches(".env"));
        assert!(env.matches("config/prod/.env"));
        assert!(!env.matches("config/env.txt"));
        assert!(pattern("**").matches("any/depth/file.txt"));
    }

    #[test]
    fn question_mark_is_exactly_one_character() {
        let three = pattern("a?c");
        assert!(three.matches("abc"));
        assert!(!three.matches("ac"));
        assert!(!three.matches("abbc"));
    }

    #[test]
    fn rejects_absolute_parent_and_empty_patterns() {
        for bad in ["", "  ", "/etc/*", "../outside", "a//b", "src/../x"] {
            assert_eq!(PathPattern::new(bad), None, "{bad:?}");
        }
        assert_eq!(pattern("./src/**").as_str(), "src/**");
    }

    #[test]
    fn wildcard_matches_a_small_exhaustive_reference_including_unicode() {
        fn reference(pattern: &[char], text: &[char]) -> bool {
            match pattern.split_first() {
                None => text.is_empty(),
                Some(('*', rest)) => (0..=text.len()).any(|i| reference(rest, &text[i..])),
                Some(('?', rest)) => !text.is_empty() && reference(rest, &text[1..]),
                Some((first, rest)) => text.first() == Some(first) && reference(rest, &text[1..]),
            }
        }
        fn strings(alphabet: &[char], max: usize) -> Vec<String> {
            let mut all = vec![String::new()];
            let mut level = vec![String::new()];
            for _ in 0..max {
                level = level
                    .iter()
                    .flat_map(|prefix| alphabet.iter().map(move |c| format!("{prefix}{c}")))
                    .collect();
                all.extend(level.iter().cloned());
            }
            all
        }
        for pattern in strings(&['a', 'é', '*', '?'], 4) {
            for text in strings(&['a', 'é', '/'], 4) {
                assert_eq!(
                    super::wildcard(&pattern, &text),
                    reference(
                        &pattern.chars().collect::<Vec<_>>(),
                        &text.chars().collect::<Vec<_>>()
                    ),
                    "{pattern:?} {text:?}"
                );
            }
        }
    }

    #[test]
    fn repeated_globstars_are_bounded_and_match_zero_or_many_folders() {
        let glob = pattern(&format!("{}end", "**/".repeat(40)));
        assert!(!glob.matches(&"a/".repeat(80)));
        assert!(glob.matches("end"));
        assert!(glob.matches(&format!("{}end", "a/".repeat(80))));
    }
}
