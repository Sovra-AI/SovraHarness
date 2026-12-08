//! `OpenCode`'s `patch` tool language (`packages/util/src/patch.ts`): one
//! `*** Begin Patch` … `*** End Patch` envelope that adds, deletes, updates and
//! moves files. Parsing and working out each file's new text are pure; the runtime
//! reads, asks and writes.

/// One file operation of a patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hunk {
    Add {
        path: String,
        contents: String,
    },
    Delete {
        path: String,
    },
    Update {
        path: String,
        move_to: Option<String>,
        chunks: Vec<UpdateChunk>,
    },
}

impl Hunk {
    pub fn path(&self) -> &str {
        match self {
            Self::Add { path, .. } | Self::Delete { path } | Self::Update { path, .. } => path,
        }
    }
}

/// One `@@` section of an update: the lines it replaces and what replaces them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateChunk {
    pub old_lines: Vec<String>,
    pub new_lines: Vec<String>,
    /// The `@@ <line>` the change follows, found first.
    pub context: Option<String>,
    /// `*** End of File`: the old lines end the file.
    pub end_of_file: bool,
}

const BEGIN: &str = "*** Begin Patch";
const END: &str = "*** End Patch";
const ADD: &str = "*** Add File: ";
const DELETE: &str = "*** Delete File: ";
const UPDATE: &str = "*** Update File: ";
const MOVE: &str = "*** Move to: ";
const END_OF_FILE: &str = "*** End of File";
const BOM: char = '\u{feff}';

fn invalid_header(line: &str, number: usize) -> String {
    format!(
        "Invalid hunk at line {number}: '{line}' is not a valid hunk header. Valid hunk headers: \
         '*** Add File: {{path}}', '*** Delete File: {{path}}', '*** Update File: {{path}}'"
    )
}

fn invalid(number: usize, reason: &str) -> String {
    format!("Invalid hunk at line {number}: {reason}")
}

fn is_boundary(line: &str) -> bool {
    line == END || line.starts_with(ADD) || line.starts_with(DELETE) || line.starts_with(UPDATE)
}

/// `cat <<'EOF' … EOF` around the patch, as models sometimes send it.
fn strip_heredoc(input: &str) -> &str {
    let rest = input.strip_prefix("cat").map_or(input, str::trim_start);
    let Some(rest) = rest.strip_prefix("<<") else {
        return input;
    };
    let (quote, rest) = match rest.chars().next() {
        Some(quote @ ('\'' | '"')) => (Some(quote), &rest[1..]),
        _ => (None, rest),
    };
    let word_len = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    if word_len == 0 {
        return input;
    }
    let (word, rest) = rest.split_at(word_len);
    let rest = match quote {
        Some(quote) => match rest.strip_prefix(quote) {
            Some(rest) => rest,
            None => return input,
        },
        None => rest,
    };
    let Some(newline) = rest.find('\n') else {
        return input;
    };
    if !rest[..newline].trim().is_empty() {
        return input;
    }
    let body = &rest[newline + 1..];
    let Some(last) = body.rfind('\n') else {
        return input;
    };
    if body[last + 1..].trim_end() != word {
        return input;
    }
    &body[..last]
}

/// Reads a patch into its file operations.
///
/// # Errors
/// What is wrong with the patch and where, in `OpenCode`'s words.
pub fn parse(text: &str) -> Result<Vec<Hunk>, String> {
    let lines: Vec<&str> = strip_heredoc(text.trim())
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    if lines.first().map(|line| line.trim()) != Some(BEGIN) {
        return Err(format!("The first line of the patch must be '{BEGIN}'"));
    }
    let end = lines.len() - 1;
    if end == 0 || lines[end].trim() != END {
        return Err(format!("The last line of the patch must be '{END}'"));
    }
    let mut hunks = Vec::new();
    let mut index = 1;
    while index < end {
        let header = lines[index].trim();
        if index == 1
            && let Some(rest) = header.strip_prefix("*** Environment ID:")
            && !rest.trim().is_empty()
        {
            index += 1;
            continue;
        }
        if let Some(path) = header.strip_prefix(ADD) {
            let path = path.trim().to_owned();
            let mut contents = String::new();
            index += 1;
            while index < end && !is_boundary(lines[index].trim()) {
                let Some(line) = lines[index].strip_prefix('+') else {
                    let line = lines[index].trim();
                    return Err(invalid(
                        index + 1,
                        &format!(
                            "Invalid Add File line for '{path}': expected a line starting with '+', got '{line}'"
                        ),
                    ));
                };
                // Every + line is a whole line of the file, so a final empty one is a blank last line.
                contents.push_str(line);
                contents.push('\n');
                index += 1;
            }
            hunks.push(Hunk::Add { path, contents });
            continue;
        }
        if let Some(path) = header.strip_prefix(DELETE) {
            let path = path.trim().to_owned();
            if index + 1 < end {
                let next = lines[index + 1].trim();
                if !is_boundary(next) {
                    if next.starts_with("*** ") {
                        return Err(invalid_header(next, index + 2));
                    }
                    return Err(invalid(
                        index + 2,
                        &format!(
                            "Unexpected line after Delete File '{path}': '{next}'. Delete hunks do not contain body lines"
                        ),
                    ));
                }
            }
            hunks.push(Hunk::Delete { path });
            index += 1;
            continue;
        }
        if let Some(path) = header.strip_prefix(UPDATE) {
            let path = path.trim().to_owned();
            let mut next = index + 1;
            while next < lines.len() && lines[next].trim_end() == END_OF_FILE {
                next += 1;
            }
            let mut move_to = None;
            if let Some(line) = lines.get(next).map(|line| line.trim_end())
                && (line == MOVE.trim_end() || line.starts_with(MOVE))
            {
                let target = line.get(MOVE.len()..).unwrap_or("").trim();
                if target.is_empty() {
                    return Err(invalid(
                        next + 1,
                        &format!("Move destination for '{path}' must not be empty"),
                    ));
                }
                move_to = Some(target.to_owned());
                next += 1;
            }
            let (chunks, after) = parse_update(&lines, next, end, &path, index)?;
            hunks.push(Hunk::Update {
                path,
                move_to,
                chunks,
            });
            index = after;
            continue;
        }
        return Err(invalid_header(header, index + 1));
    }
    Ok(hunks)
}

fn parse_update(
    lines: &[&str],
    start: usize,
    end: usize,
    path: &str,
    hunk: usize,
) -> Result<(Vec<UpdateChunk>, usize), String> {
    const UNEXPECTED: &str =
        "Every line should start with ' ' (context line), '+' (added line), or '-' (removed line)";
    let mut chunks: Vec<UpdateChunk> = Vec::new();
    let mut index = start;
    let mut after_end_of_file = false;
    let empty = |chunk: &UpdateChunk| chunk.old_lines.is_empty() && chunk.new_lines.is_empty();
    while index < end {
        let line = lines[index];
        let update_line = line.trim_end();
        let is_context = update_line == "@@" || update_line.starts_with("@@ ");
        if after_end_of_file {
            if update_line.is_empty() {
                index += 1;
                continue;
            }
            if is_context {
                after_end_of_file = false;
            } else if is_boundary(update_line) {
                break;
            } else {
                return Err(invalid(
                    index + 1,
                    &format!(
                        "Expected update hunk to start with a @@ context marker, got: '{line}'"
                    ),
                ));
            }
        }
        if update_line == END_OF_FILE {
            match chunks.last_mut() {
                Some(chunk) if empty(chunk) => {
                    return Err(invalid(index + 1, "Update hunk does not contain any lines"));
                }
                Some(chunk) => {
                    chunk.end_of_file = true;
                    after_end_of_file = true;
                }
                None => {}
            }
            index += 1;
            continue;
        }
        if is_boundary(update_line) {
            break;
        }
        if is_context {
            if chunks.last().is_some_and(empty) {
                return Err(invalid(
                    index + 1,
                    &format!("Unexpected line found in update hunk: '{line}'. {UNEXPECTED}"),
                ));
            }
            chunks.push(UpdateChunk {
                context: (update_line != "@@").then(|| update_line["@@ ".len()..].to_owned()),
                ..UpdateChunk::default()
            });
            index += 1;
            continue;
        }
        if chunks.is_empty() {
            chunks.push(UpdateChunk::default());
        }
        let chunk = chunks.last_mut().expect("a chunk was just ensured");
        if line.is_empty() {
            chunk.old_lines.push(String::new());
            chunk.new_lines.push(String::new());
        } else if let Some(rest) = line.strip_prefix(' ') {
            chunk.old_lines.push(rest.to_owned());
            chunk.new_lines.push(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix('-') {
            chunk.old_lines.push(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix('+') {
            chunk.new_lines.push(rest.to_owned());
        } else {
            let reason = if empty(chunk) {
                format!("Unexpected line found in update hunk: '{line}'. {UNEXPECTED}")
            } else {
                format!("Expected update hunk to start with a @@ context marker, got: '{line}'")
            };
            return Err(invalid(index + 1, &reason));
        }
        index += 1;
    }
    let Some(last) = chunks.last() else {
        return Err(invalid(
            hunk + 1,
            &format!("Update file hunk for path '{path}' is empty"),
        ));
    };
    if empty(last) {
        let line = lines[index].trim();
        let reason = if line == END {
            "Update hunk does not contain any lines".to_owned()
        } else {
            format!("Unexpected line found in update hunk: '{line}'. {UNEXPECTED}")
        };
        return Err(invalid(index + 1, &reason));
    }
    Ok((chunks, index))
}

/// A file's text without its leading byte-order marks, and whether it had any.
pub fn split_bom(text: &str) -> (&str, bool) {
    let stripped = text.trim_start_matches(BOM);
    (stripped, stripped.len() != text.len())
}

/// `text` with one byte-order mark when `bom`, none otherwise.
pub fn join_bom(text: &str, bom: bool) -> String {
    let (stripped, _) = split_bom(text);
    if bom {
        format!("{BOM}{stripped}")
    } else {
        stripped.to_owned()
    }
}

/// The file's new text after an update's chunks, keeping its byte-order mark.
///
/// # Errors
/// Which lines could not be found, in `OpenCode`'s words.
pub fn derive(path: &str, chunks: &[UpdateChunk], original: &str) -> Result<String, String> {
    let (text, bom) = split_bom(original);
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let mut replacements = replacements(&lines, path, chunks)?;
    replacements.sort_by_key(|(start, _, _)| *start);
    for (start, remove, insert) in replacements.into_iter().rev() {
        lines.splice(start..start + remove, insert);
    }
    if lines.last().is_none_or(|line| !line.is_empty()) {
        lines.push(String::new());
    }
    let joined = lines.join("\n");
    let (next, next_bom) = split_bom(&joined);
    Ok(join_bom(next, bom || next_bom))
}

type Replacement = (usize, usize, Vec<String>);

fn replacements(
    lines: &[String],
    path: &str,
    chunks: &[UpdateChunk],
) -> Result<Vec<Replacement>, String> {
    let mut found_all = Vec::new();
    let mut from = 0;
    for chunk in chunks {
        if let Some(context) = &chunk.context {
            let Some(at) = seek(lines, std::slice::from_ref(context), from, false) else {
                return Err(format!("Failed to find context '{context}' in {path}"));
            };
            from = at + 1;
        }
        if chunk.old_lines.is_empty() {
            found_all.push((lines.len(), 0, chunk.new_lines.clone()));
            continue;
        }
        let mut old = chunk.old_lines.as_slice();
        let mut new = chunk.new_lines.as_slice();
        let mut found = seek(lines, old, from, chunk.end_of_file);
        if found.is_none() && old.last().is_some_and(String::is_empty) {
            old = &old[..old.len() - 1];
            if new.last().is_some_and(String::is_empty) {
                new = &new[..new.len() - 1];
            }
            found = seek(lines, old, from, chunk.end_of_file);
        }
        let Some(at) = found else {
            if chunk.old_lines.iter().all(String::is_empty) {
                let expected = if chunk.old_lines.len() == 1 {
                    "an expected blank line".to_owned()
                } else {
                    format!("{} consecutive blank lines", chunk.old_lines.len())
                };
                return Err(format!("Failed to find {expected} in {path}"));
            }
            return Err(format!(
                "Failed to find expected lines in {path}:\n{}",
                chunk.old_lines.join("\n")
            ));
        };
        found_all.push((at, old.len(), new.to_vec()));
        from = at + old.len();
    }
    Ok(found_all)
}

/// Where `pattern` starts at or after `from`: exact first, then ignoring trailing
/// spaces, then surrounding spaces, then typographic quotes, dashes and spaces.
fn seek(lines: &[String], pattern: &[String], from: usize, end_of_file: bool) -> Option<usize> {
    type Compare = fn(&str, &str) -> bool;
    const COMPARES: [Compare; 4] = [
        |a, b| a == b,
        |a, b| a.trim_end() == b.trim_end(),
        |a, b| a.trim() == b.trim(),
        |a, b| normalize(a.trim()) == normalize(b.trim()),
    ];
    if pattern.is_empty() || pattern.len() > lines.len() {
        return None;
    }
    let matches = |offset: usize, compare: Compare| {
        pattern
            .iter()
            .zip(&lines[offset..])
            .all(|(want, have)| compare(have, want))
    };
    let last = lines.len() - pattern.len();
    if end_of_file {
        return (last >= from)
            .then(|| COMPARES.into_iter().any(|compare| matches(last, compare)))
            .filter(|found| *found)
            .map(|_| last);
    }
    COMPARES
        .into_iter()
        .find_map(|compare| (from..=last).find(|&offset| matches(offset, compare)))
}

fn normalize(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
            '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
            '\u{00A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => ' ',
            other => other,
        })
        .collect()
}

/// The tool's report: one `A`/`D`/`M` line per file, as `OpenCode` writes it.
pub fn report(files: &[(char, String)]) -> String {
    let mut out = String::from("Success. Updated the following files:");
    for (status, path) in files {
        out.push('\n');
        out.push(*status);
        out.push(' ');
        out.push_str(path);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(old: &[&str], new: &[&str]) -> UpdateChunk {
        UpdateChunk {
            old_lines: old.iter().map(|line| (*line).to_owned()).collect(),
            new_lines: new.iter().map(|line| (*line).to_owned()).collect(),
            ..UpdateChunk::default()
        }
    }

    #[test]
    fn the_upstream_example_parses_into_its_three_operations() {
        let hunks = parse(
            "*** Begin Patch\n*** Add File: hello.txt\n+Hello world\n*** Update File: src/app.py\n\
             *** Move to: src/main.py\n@@ def greet():\n-print(\"Hi\")\n+print(\"Hello, world!\")\n\
             *** Delete File: obsolete.txt\n*** End Patch",
        )
        .unwrap();
        assert_eq!(
            hunks,
            [
                Hunk::Add {
                    path: "hello.txt".into(),
                    contents: "Hello world\n".into()
                },
                Hunk::Update {
                    path: "src/app.py".into(),
                    move_to: Some("src/main.py".into()),
                    chunks: vec![UpdateChunk {
                        context: Some("def greet():".into()),
                        ..chunk(&["print(\"Hi\")"], &["print(\"Hello, world!\")"])
                    }],
                },
                Hunk::Delete {
                    path: "obsolete.txt".into()
                },
            ]
        );
    }

    #[test]
    fn envelopes_heredocs_and_line_endings_are_accepted() {
        let wrapped = "cat <<'EOF'\n*** Begin Patch\r\n*** Delete File: a\r\n*** End Patch\nEOF";
        assert_eq!(parse(wrapped).unwrap(), [Hunk::Delete { path: "a".into() }]);
        assert_eq!(
            parse("*** Delete File: a\n*** End Patch").unwrap_err(),
            "The first line of the patch must be '*** Begin Patch'"
        );
        assert_eq!(
            parse("*** Begin Patch\n*** Delete File: a").unwrap_err(),
            "The last line of the patch must be '*** End Patch'"
        );
        assert_eq!(
            parse("*** Begin Patch\n*** Environment ID: x\n*** End Patch").unwrap(),
            []
        );
    }

    #[test]
    fn malformed_hunks_say_where_and_why() {
        assert!(
            parse("*** Begin Patch\n*** Frobnicate: a\n*** End Patch")
                .unwrap_err()
                .starts_with(
                    "Invalid hunk at line 2: '*** Frobnicate: a' is not a valid hunk header"
                )
        );
        assert!(
            parse("*** Begin Patch\n*** Add File: a\nno plus\n*** End Patch")
                .unwrap_err()
                .contains("expected a line starting with '+'")
        );
        assert!(
            parse("*** Begin Patch\n*** Delete File: a\nbody\n*** End Patch")
                .unwrap_err()
                .contains("Delete hunks do not contain body lines")
        );
        assert!(
            parse("*** Begin Patch\n*** Update File: a\n*** End Patch")
                .unwrap_err()
                .contains("Update file hunk for path 'a' is empty")
        );
        assert!(
            parse("*** Begin Patch\n*** Update File: a\n*** Move to: \n-x\n*** End Patch")
                .unwrap_err()
                .contains("must not be empty")
        );
    }

    #[test]
    fn updates_apply_chunks_in_order_and_keep_the_last_newline() {
        let original = "fn a() {}\nfn b() {\n    1\n}\nfn c() {}\n";
        let chunks = [
            chunk(&["fn a() {}"], &["fn a() -> u8 { 0 }"]),
            UpdateChunk {
                context: Some("fn b() {".into()),
                ..chunk(&["    1"], &["    2"])
            },
        ];
        assert_eq!(
            derive("lib.rs", &chunks, original).unwrap(),
            "fn a() -> u8 { 0 }\nfn b() {\n    2\n}\nfn c() {}\n"
        );
        // Pure additions go at the end.
        assert_eq!(
            derive("lib.rs", &[chunk(&[], &["fn d() {}"])], "fn c() {}").unwrap(),
            "fn c() {}\nfn d() {}\n"
        );
    }

    #[test]
    fn matching_forgives_spaces_and_typographic_punctuation() {
        let original = "say(\u{201C}hi\u{201D})   \n  x\u{2014}y\n";
        let chunks = [
            chunk(&["say(\"hi\")"], &["say(\"hello\")"]),
            chunk(&["x-y"], &["x+y"]),
        ];
        assert_eq!(
            derive("a.txt", &chunks, original).unwrap(),
            "say(\"hello\")\nx+y\n"
        );
    }

    #[test]
    fn end_of_file_chunks_match_only_the_end() {
        let original = "x\ny\nx\n";
        let at_end = UpdateChunk {
            end_of_file: true,
            ..chunk(&["x"], &["z"])
        };
        assert_eq!(derive("a", &[at_end], original).unwrap(), "x\ny\nz\n");
        let hunks = parse(
            "*** Begin Patch\n*** Update File: a\n@@\n-x\n+z\n*** End of File\n*** End Patch",
        )
        .unwrap();
        assert!(
            matches!(&hunks[0], Hunk::Update { chunks, .. } if chunks[0].end_of_file),
            "{hunks:?}"
        );
    }

    #[test]
    fn missing_lines_fail_with_what_was_expected() {
        assert_eq!(
            derive("a", &[chunk(&["nope"], &["x"])], "yes\n").unwrap_err(),
            "Failed to find expected lines in a:\nnope"
        );
        let in_context = UpdateChunk {
            context: Some("fn missing()".into()),
            ..chunk(&["a"], &["b"])
        };
        assert_eq!(
            derive("a", &[in_context], "a\n").unwrap_err(),
            "Failed to find context 'fn missing()' in a"
        );
        assert_eq!(
            derive("a", &[chunk(&["", ""], &["x"])], "a\n").unwrap_err(),
            "Failed to find 2 consecutive blank lines in a"
        );
    }

    #[test]
    fn byte_order_marks_survive_an_update() {
        assert_eq!(
            derive("a", &[chunk(&["a"], &["b"])], "\u{feff}a\n").unwrap(),
            "\u{feff}b\n"
        );
        assert_eq!(split_bom("\u{feff}\u{feff}x"), ("x", true));
        assert_eq!(join_bom("\u{feff}x", false), "x");
    }

    #[test]
    fn the_report_lists_each_file_with_its_status() {
        assert_eq!(
            report(&[('A', "a".into()), ('M', "b".into()), ('D', "c".into())]),
            "Success. Updated the following files:\nA a\nM b\nD c"
        );
    }
}
