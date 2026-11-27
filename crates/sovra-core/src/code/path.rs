//! Whether a path a tool names stays inside the project, judged without the disk.

/// Where a requested path lands relative to the project root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectPath {
    /// Inside the project, as a `/`-separated relative path (`""` is the root).
    Inside(String),
    /// Outside the project, as the normalised absolute path (or the raw request when
    /// the root itself isn't absolute).
    Outside(String),
}

/// Resolves `requested` (relative to `root`, or absolute) lexically. Symlinks are the
/// adapter's job: it canonicalises a path that exists and calls this again on the
/// result before acting, so a link can't smuggle an edit out of the project.
#[must_use]
pub fn resolve(root: &str, requested: &str) -> ProjectPath {
    let Some(root) = Absolute::parse(root) else {
        // Fail closed: without an absolute root nothing counts as inside.
        return ProjectPath::Outside(requested.to_owned());
    };
    let requested = requested.replace('\\', "/");
    let target = Absolute::parse(&requested).unwrap_or_else(|| {
        let mut joined = root.clone();
        push_segments(&mut joined.segments, &requested);
        joined
    });
    if target.prefix == root.prefix && target.segments.starts_with(&root.segments) {
        ProjectPath::Inside(target.segments[root.segments.len()..].join("/"))
    } else {
        ProjectPath::Outside(format!("{}{}", target.prefix, target.segments.join("/")))
    }
}

/// A normalised absolute path: `/` or a lower-case `x:/` prefix, then segments.
#[derive(Debug, Clone)]
struct Absolute {
    prefix: String,
    segments: Vec<String>,
}

impl Absolute {
    fn parse(path: &str) -> Option<Self> {
        let path = path.replace('\\', "/");
        let (prefix, rest) = if let Some(rest) = path.strip_prefix('/') {
            ("/".to_owned(), rest)
        } else {
            let (letter, rest) = drive(&path)?;
            (format!("{}:/", letter.to_ascii_lowercase()), rest)
        };
        let mut segments = Vec::new();
        push_segments(&mut segments, rest);
        Some(Self { prefix, segments })
    }
}

/// `C:` or `C:/…`; returns the letter and what follows the drive.
fn drive(path: &str) -> Option<(char, &str)> {
    let mut chars = path.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    let is_drive = chars.next() == Some(':') && matches!(chars.next(), Some('/') | None);
    // The first two characters are ASCII, so byte index 2 is a char boundary.
    is_drive.then(|| (letter, &path[2..]))
}

fn push_segments(segments: &mut Vec<String>, rest: &str) {
    for segment in rest.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ProjectPath, resolve};

    fn inside(path: &str) -> ProjectPath {
        ProjectPath::Inside(path.to_owned())
    }

    fn outside(path: &str) -> ProjectPath {
        ProjectPath::Outside(path.to_owned())
    }

    #[test]
    fn relative_paths_land_inside() {
        assert_eq!(resolve("/work/app", "src/main.rs"), inside("src/main.rs"));
    }

    #[test]
    fn dot_segments_are_normalised() {
        assert_eq!(
            resolve("/work/app", "./src/../Cargo.toml"),
            inside("Cargo.toml")
        );
        assert_eq!(resolve("/work/app", "."), inside(""));
    }

    #[test]
    fn escaping_with_parent_segments_is_outside() {
        assert_eq!(
            resolve("/work/app", "../secrets.txt"),
            outside("/work/secrets.txt")
        );
        assert_eq!(resolve("/work/app", "src/../../x"), outside("/work/x"));
    }

    #[test]
    fn absolute_paths_are_judged_against_the_root() {
        assert_eq!(resolve("/work/app", "/work/app/a.txt"), inside("a.txt"));
        assert_eq!(
            resolve("/work/app", "/work/application/a.txt"),
            outside("/work/application/a.txt")
        );
    }

    #[test]
    fn windows_paths_use_either_slash_and_any_drive_letter_case() {
        assert_eq!(
            resolve(r"C:\work\app", r"c:\work\app\src\lib.rs"),
            inside("src/lib.rs")
        );
        assert_eq!(resolve(r"C:\work\app", r"D:\other"), outside("d:/other"));
    }

    #[test]
    fn a_relative_root_puts_everything_outside() {
        assert_eq!(resolve("work/app", "a.txt"), outside("a.txt"));
    }
}
