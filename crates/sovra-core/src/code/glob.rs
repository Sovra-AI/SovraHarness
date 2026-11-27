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
        let pattern: Vec<&str> = self.0.split('/').collect();
        let path: Vec<&str> = relative.split('/').collect();
        segments_match(&pattern, &path)
    }
}

fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| segments_match(rest, &path[skip..])),
        Some((first, rest)) => path.split_first().is_some_and(|(segment, remaining)| {
            segment_matches(first, segment) && segments_match(rest, remaining)
        }),
    }
}

/// `*` and `?` matching inside one segment, by tracking which text prefixes the
/// pattern so far can match. Linear in pattern × text, no backtracking blow-up.
fn segment_matches(pattern: &str, text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let mut reachable = vec![false; text.len() + 1];
    reachable[0] = true;
    for symbol in pattern.chars() {
        let mut next = vec![false; text.len() + 1];
        for (at, _) in reachable.iter().enumerate().filter(|(_, hit)| **hit) {
            match symbol {
                '*' => next[at..].fill(true),
                '?' if at < text.len() => next[at + 1] = true,
                literal if text.get(at) == Some(&literal) => next[at + 1] = true,
                _ => {}
            }
        }
        reachable = next;
    }
    reachable[text.len()]
}

#[cfg(test)]
mod tests {
    use super::PathPattern;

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
}
