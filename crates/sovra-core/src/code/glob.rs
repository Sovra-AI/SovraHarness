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

#[cfg(test)]
mod tests {
    use super::PathPattern;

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
