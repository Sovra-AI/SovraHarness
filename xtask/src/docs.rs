//! Documentation guardrails: required architecture diagrams, relative links and
//! the README sales-page shape across repository Markdown.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};

const MERMAID_FILES: &[&str] = &[
    "README.md",
    "docs/architecture.md",
    "docs/memory-capture-and-recall.md",
];

/// The product mark already shipped with the app. The README shows this file;
/// it does not add a second logo beside it.
const README_LOGO: &str = "crates/sovra-ui/assets/branding/sovra-logo.svg";

/// Tokens the README mermaid blocks must name so the graphs stay the real
/// layering and protocol, not a second invented architecture.
const README_MERMAID_NEEDLES: &[&str] = &[
    "sovra-core",
    "sovra-ui",
    "sovra-runtime",
    "sovra-app",
    "Command",
    "Event",
    "RunPrompt",
];

/// Visible words on the open README, outside the collapsed developer disclosure.
const SALES_WORD_CAP: usize = 520;
/// One caption, paragraph or list item on that open page.
const SALES_PROSE_CAP: usize = 32;
/// One cell in a visible comparison or feature table.
const SALES_CELL_CAP: usize = 12;

/// Screenshots, icons, headlines and the source-build command the sales page
/// keeps. Presence is checked in the README source.
const SALES_ASSETS: &[&str] = &[
    "docs/assets/readme/app-chat.png",
    "docs/assets/readme/app-groups.png",
    "docs/assets/readme/app-plugins.png",
    "docs/assets/readme/app-training.png",
    "docs/assets/readme/app-skills.png",
    "docs/assets/readme/icon-yours.svg",
    "docs/assets/readme/icon-share.svg",
    "docs/assets/readme/icon-plugins.svg",
    "docs/assets/readme/icon-train.svg",
    "docs/assets/readme/headline-dark.svg",
    "docs/assets/readme/headline-light.svg",
    "./scripts/open-sovra",
];

/// Folders whose Markdown is read, all the way down, besides the checkout's own
/// top level. `packaging`, `examples` and `skills` hold READMEs and shipped skills
/// that point into `docs/`; the plugin template is mirrored to a public repository.
const LINKED_FOLDERS: [&str; 8] = [
    "docs",
    ".github",
    "crates",
    "tests",
    "packaging",
    "examples",
    "skills",
    "xtask",
];

/// Build output and downloaded packages: other people's Markdown, not ours.
const SKIPPED_FOLDERS: [&str; 2] = ["target", "node_modules"];

pub(crate) fn check(root: &Path) -> anyhow::Result<()> {
    let mut errors = Vec::new();
    for relative in MERMAID_FILES {
        if let Err(error) = require_mermaid(&root.join(relative), relative) {
            errors.push(error.to_string());
        }
    }
    let mut sales_note = String::new();
    match read(root.join("README.md")) {
        Ok(source) => {
            if let Err(error) = require_readme_mermaid_needles(&source) {
                errors.push(error.to_string());
            }
            if let Err(error) = require_readme_logo(root, &source) {
                errors.push(error.to_string());
            }
            match require_readme_sales_shape(&source) {
                Ok(shape) => {
                    sales_note = format!(
                        "; README sales page {} words, longest prose {}, longest cell {}",
                        shape.total_words(),
                        shape.max_prose(),
                        shape.max_cell()
                    );
                }
                Err(error) => errors.push(error.to_string()),
            }
        }
        Err(error) => errors.push(error.to_string()),
    }
    let mut documents = Vec::new();
    collect_markdown(root, false, &mut documents)?;
    for directory in LINKED_FOLDERS {
        let path = root.join(directory);
        if path.is_dir() {
            collect_markdown(&path, true, &mut documents)?;
        }
    }
    documents.sort();
    for path in &documents {
        if let Err(error) = check_links(root, path) {
            errors.push(error.to_string());
        }
    }
    if !errors.is_empty() {
        bail!("{}", errors.join("\n"));
    }
    let doc_count = documents.len();
    println!(
        "check-docs: required architecture diagrams present; {doc_count} repository Markdown files have resolving relative links; README logo {README_LOGO} has an accessible name{sales_note}"
    );
    Ok(())
}

fn collect_markdown(
    directory: &Path,
    recursive: bool,
    documents: &mut Vec<PathBuf>,
) -> anyhow::Result<()> {
    for entry in fs::read_dir(directory).with_context(|| format!("read {}", directory.display()))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        // Never follow a symlink into generated output or outside the checkout.
        if kind.is_dir() && recursive {
            if SKIPPED_FOLDERS
                .iter()
                .any(|skipped| entry.file_name() == *skipped)
            {
                continue;
            }
            collect_markdown(&path, true, documents)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "md") {
            documents.push(path);
        }
    }
    Ok(())
}

fn require_mermaid(path: &Path, relative: &str) -> anyhow::Result<()> {
    let source = read(path)?;
    if mermaid_blocks(&source).is_empty() {
        bail!("{relative}: add a GitHub mermaid fence (```mermaid) so the architecture is visible");
    }
    Ok(())
}

fn require_readme_logo(root: &Path, source: &str) -> anyhow::Result<()> {
    let Some((src, alt)) = html_img_named(source, README_LOGO) else {
        bail!(
            "README.md must include an HTML <img> whose src is {README_LOGO} and whose alt text is a non-empty accessible name"
        );
    };
    if alt.trim().is_empty() {
        bail!("README.md logo <img> needs a non-empty accessible name (alt)");
    }
    let path = root.join(&src);
    if !path.is_file() {
        bail!(
            "README.md logo src `{src}` does not resolve to {}",
            path.display()
        );
    }
    Ok(())
}

/// The `<img>` whose `src` is the shipped logo, and that image's alt text.
fn html_img_named(source: &str, src_value: &str) -> Option<(String, String)> {
    let mut rest = source;
    while let Some(start) = rest.find("<img") {
        let tag = &rest[start..];
        let end = tag.find('>').map_or(tag.len(), |index| index + 1);
        let tag = &tag[..end];
        let src = html_attr(tag, "src");
        let alt = html_attr(tag, "alt");
        if src.as_deref() == Some(src_value) {
            return Some((src_value.to_string(), alt.unwrap_or_default()));
        }
        rest = &rest[start + end..];
    }
    None
}

fn html_attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let start = tag.find(&needle)? + needle.len();
    let value = &tag[start..];
    let bytes = value.as_bytes();
    let quote = *bytes.first()?;
    if quote == b'"' || quote == b'\'' {
        let inner = &value[1..];
        let end = inner.find(quote as char)?;
        return Some(inner[..end].to_string());
    }
    let end = value.find(char::is_whitespace).unwrap_or(value.len());
    Some(value[..end].trim_end_matches('>').to_string())
}

fn require_readme_mermaid_needles(source: &str) -> anyhow::Result<()> {
    let joined = mermaid_blocks(source).join("\n");
    let missing: Vec<&str> = README_MERMAID_NEEDLES
        .iter()
        .copied()
        .filter(|needle| !joined.contains(needle))
        .collect();
    if !missing.is_empty() {
        bail!(
            "README.md mermaid graphs must name crate layering and the protocol ({})",
            missing.join(", ")
        );
    }
    Ok(())
}

fn mermaid_blocks(source: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```mermaid") {
            let mut body = String::new();
            for inner in lines.by_ref() {
                if inner.trim_start().starts_with("```") {
                    break;
                }
                body.push_str(inner);
                body.push('\n');
            }
            blocks.push(body);
        }
    }
    blocks
}

struct SalesBlock {
    kind: &'static str,
    words: usize,
    text: String,
}

struct SalesShape {
    blocks: Vec<SalesBlock>,
}

impl SalesShape {
    fn total_words(&self) -> usize {
        self.blocks.iter().map(|block| block.words).sum()
    }

    fn max_prose(&self) -> usize {
        self.max_kind(&["paragraph", "list-item"])
    }

    fn max_cell(&self) -> usize {
        self.max_kind(&["table-cell"])
    }

    fn max_kind(&self, kinds: &[&str]) -> usize {
        self.blocks
            .iter()
            .filter(|block| kinds.contains(&block.kind))
            .map(|block| block.words)
            .max()
            .unwrap_or(0)
    }

    /// Same numbers the sales-page log records, from this one definition.
    #[cfg(test)]
    fn report(&self) -> String {
        let mut lines = vec![
            format!("total_words={}", self.total_words()),
            format!("max_paragraph_or_list={}", self.max_prose()),
            format!("max_table_cell={}", self.max_cell()),
        ];
        for asset in SALES_ASSETS {
            lines.push((*asset).to_string());
        }
        lines.push(README_LOGO.to_string());
        for block in &self.blocks {
            lines.push(format!("{} {} | {}", block.kind, block.words, block.text));
        }
        lines.join("\n")
    }
}

fn require_readme_sales_shape(source: &str) -> anyhow::Result<SalesShape> {
    let mut errors = Vec::new();
    if let Err(error) = require_img_alts(source) {
        errors.push(error.to_string());
    }
    errors.extend(missing_sales_assets(source));
    if let Err(error) = require_developer_details(source) {
        errors.push(error.to_string());
    }
    let shape = sales_shape(source);
    if shape.total_words() > SALES_WORD_CAP {
        errors.push(format!(
            "README.md visible sales page has {} words (max {SALES_WORD_CAP})",
            shape.total_words()
        ));
    }
    for block in &shape.blocks {
        let cap = match block.kind {
            "paragraph" | "list-item" => Some(SALES_PROSE_CAP),
            "table-cell" => Some(SALES_CELL_CAP),
            _ => None,
        };
        if let Some(cap) = cap
            && block.words > cap
        {
            errors.push(format!(
                "README.md visible {} has {} words (max {cap}): {}",
                block.kind, block.words, block.text
            ));
        }
    }
    if !errors.is_empty() {
        bail!("{}", errors.join("\n"));
    }
    Ok(shape)
}

fn require_img_alts(source: &str) -> anyhow::Result<()> {
    let mut rest = source;
    while let Some(start) = rest.find("<img") {
        let tag_at = &rest[start..];
        let end = tag_at.find('>').map_or(tag_at.len(), |index| index + 1);
        let alt = html_attr(&tag_at[..end], "alt").unwrap_or_default();
        if alt.trim().is_empty() {
            bail!("README.md image <img> needs a non-empty accessible name (alt)");
        }
        rest = &rest[start + end..];
    }
    Ok(())
}

fn missing_sales_assets(source: &str) -> Vec<String> {
    SALES_ASSETS
        .iter()
        .filter(|asset| !source.contains(*asset))
        .map(|asset| format!("README.md sales page is missing `{asset}`"))
        .collect()
}

fn require_developer_details(source: &str) -> anyhow::Result<()> {
    let mut rest = source;
    while let Some(span) = next_element_at(rest, "details") {
        let inner = &rest[span.inner_start..span.inner_end];
        let setup = inner.find("cargo xtask setup");
        let dev = inner.find("cargo xtask dev");
        if let (Some(setup_at), Some(dev_at)) = (setup, dev)
            && setup_at < dev_at
            && inner.contains("```mermaid")
        {
            return Ok(());
        }
        rest = &rest[span.after..];
    }
    bail!(
        "README.md needs a collapsed <details> with `cargo xtask setup` before `cargo xtask dev` and a mermaid diagram"
    )
}

fn sales_shape(source: &str) -> SalesShape {
    let without_details = strip_details_bodies(source);
    let visible = strip_fences(&without_details);
    SalesShape {
        blocks: sales_blocks(&visible),
    }
}

/// The disclosure body is hidden while collapsed. Its summary stays visible.
fn strip_details_bodies(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(span) = next_element_at(rest, "details") {
        out.push_str(&rest[..span.start]);
        let inner = &rest[span.inner_start..span.inner_end];
        if let Some(summary) = element_inner(inner, "summary") {
            out.push_str(summary);
            out.push('\n');
        }
        rest = &rest[span.after..];
    }
    out.push_str(rest);
    out
}

fn strip_fences(source: &str) -> String {
    let mut out = String::new();
    let mut in_fence = false;
    for line in source.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            out.push('\n');
            continue;
        }
        if !in_fence {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

#[derive(Clone, Copy)]
struct ElementSpan {
    start: usize,
    inner_start: usize,
    inner_end: usize,
    after: usize,
}

fn element_inner<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let span = next_element_at(source, name)?;
    Some(&source[span.inner_start..span.inner_end])
}

fn next_element_at(source: &str, name: &str) -> Option<ElementSpan> {
    let start = find_open_tag(source, name)?;
    let after_name = start + 1 + name.len();
    let open_rel = source[after_name..].find('>')?;
    let inner_start = after_name + open_rel + 1;
    let close = format!("</{name}>");
    let close_rel = source[inner_start..].find(&close)?;
    let inner_end = inner_start + close_rel;
    Some(ElementSpan {
        start,
        inner_start,
        inner_end,
        after: inner_end + close.len(),
    })
}

fn find_open_tag(source: &str, name: &str) -> Option<usize> {
    let needle = format!("<{name}");
    let mut offset = 0;
    while let Some(found) = source[offset..].find(&needle) {
        let absolute = offset + found;
        let after = absolute + needle.len();
        let boundary_ok = source[after..]
            .chars()
            .next()
            .is_none_or(|character| !character.is_ascii_alphanumeric());
        if boundary_ok {
            return Some(absolute);
        }
        offset = after;
    }
    None
}

fn sales_blocks(visible: &str) -> Vec<SalesBlock> {
    let mut blocks = Vec::new();
    let mut loose = String::new();
    let mut rest = visible;
    while let Some((name, span)) = earliest_element(rest) {
        loose.push_str(&rest[..span.start]);
        flush_loose(&mut loose, &mut blocks);
        let kind = if name == "p" {
            "paragraph"
        } else {
            "table-cell"
        };
        let inner = rest[span.inner_start..span.inner_end].to_string();
        push_block(&mut blocks, kind, &inner);
        rest = &rest[span.after..];
    }
    loose.push_str(rest);
    flush_loose(&mut loose, &mut blocks);
    blocks
}

fn earliest_element(source: &str) -> Option<(&'static str, ElementSpan)> {
    let mut best: Option<(&str, ElementSpan)> = None;
    for name in ["td", "th", "p"] {
        if let Some(span) = next_element_at(source, name) {
            let closer = best
                .as_ref()
                .is_none_or(|(_, current)| span.start < current.start);
            if closer {
                best = Some((name, span));
            }
        }
    }
    best
}

fn flush_loose(loose: &mut String, blocks: &mut Vec<SalesBlock>) {
    if loose.is_empty() {
        return;
    }
    blocks.extend(loose_blocks(loose));
    loose.clear();
}

fn loose_blocks(source: &str) -> Vec<SalesBlock> {
    let mut blocks = Vec::new();
    let mut paragraph = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks);
            continue;
        }
        if let Some(text) = heading_text(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            push_block(&mut blocks, "heading", text);
            continue;
        }
        if let Some(cells) = markdown_cells(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            for cell in cells {
                push_block(&mut blocks, "table-cell", &cell);
            }
            continue;
        }
        if let Some(item) = list_marker_body(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            push_block(&mut blocks, "list-item", &item);
            continue;
        }
        paragraph.push(trimmed.to_string());
    }
    flush_paragraph(&mut paragraph, &mut blocks);
    blocks
}

fn flush_paragraph(paragraph: &mut Vec<String>, blocks: &mut Vec<SalesBlock>) {
    if paragraph.is_empty() {
        return;
    }
    let text = paragraph.join(" ");
    paragraph.clear();
    push_block(blocks, "paragraph", &text);
}

fn heading_text(line: &str) -> Option<&str> {
    let hashes = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    line.get(hashes..)?.strip_prefix(' ').map(str::trim)
}

fn markdown_cells(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('|') {
        return None;
    }
    let cells: Vec<String> = trimmed
        .trim_matches('|')
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect();
    if cells.iter().all(|cell| is_separator_cell(cell)) {
        return Some(Vec::new());
    }
    Some(cells)
}

fn is_separator_cell(cell: &str) -> bool {
    !cell.is_empty()
        && cell
            .chars()
            .all(|character| matches!(character, '-' | ':' | ' '))
}

fn list_marker_body(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if let Some(body) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        return Some(body.to_string());
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    trimmed[digits..]
        .strip_prefix(". ")
        .or_else(|| trimmed[digits..].strip_prefix(") "))
        .map(ToString::to_string)
}

fn push_block(blocks: &mut Vec<SalesBlock>, kind: &'static str, raw: &str) {
    let words = rendered_words(raw);
    if words.is_empty() {
        return;
    }
    blocks.push(SalesBlock {
        kind,
        words: words.len(),
        text: words.join(" "),
    });
}

/// Link text counts. Image alt text, tags, fences and decorative marks do not.
fn rendered_words(raw: &str) -> Vec<String> {
    let linked = markdown_links_to_text(raw);
    let text = strip_html_tags(&linked);
    let decoded = decode_basic_entities(&text).replace(['`', '*'], "");
    decoded
        .split_whitespace()
        .filter(|token| token.chars().any(char::is_alphanumeric))
        .map(ToString::to_string)
        .collect()
}

fn markdown_links_to_text(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find('[') {
        let after = &rest[start + 1..];
        if let Some(rel_bracket) = after.find("](") {
            let text = &after[..rel_bracket];
            let after_url = &after[rel_bracket + 2..];
            if !text.contains('\n')
                && let Some(rel_paren) = after_url.find(')')
            {
                let image = start > 0 && rest.as_bytes()[start - 1] == b'!';
                let prefix_end = if image { start - 1 } else { start };
                out.push_str(&rest[..prefix_end]);
                if !image {
                    out.push_str(text);
                }
                rest = &after_url[rel_paren + 1..];
                continue;
            }
        }
        out.push_str(&rest[..=start]);
        rest = &rest[start + 1..];
    }
    out.push_str(rest);
    out
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::new();
    let mut chars = input.chars();
    while let Some(character) = chars.next() {
        if character == '<' {
            for next in chars.by_ref() {
                if next == '>' {
                    break;
                }
            }
            out.push(' ');
            continue;
        }
        out.push(character);
    }
    out
}

fn decode_basic_entities(input: &str) -> String {
    input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
}

fn check_links(root: &Path, file: &Path) -> anyhow::Result<()> {
    let source = read(file)?;
    let relative = file.strip_prefix(root).unwrap_or(file);
    let base = file.parent().unwrap_or(root);
    let mut missing = Vec::new();
    for (line, url) in markdown_links(&source) {
        if let Some(target) = local_markdown_target(&url) {
            let resolved = if Path::new(target).is_absolute() {
                PathBuf::from(target)
            } else {
                base.join(target)
            };
            if !resolved.exists() {
                missing.push(format!(
                    "{}:{line}: relative link `{url}` does not resolve to an existing path",
                    relative.display()
                ));
            }
        }
    }
    if !missing.is_empty() {
        bail!("{}", missing.join("\n"));
    }
    Ok(())
}

fn markdown_links(source: &str) -> Vec<(usize, String)> {
    let mut links = Vec::new();
    let mut in_fence = false;
    for (index, line) in source.lines().enumerate() {
        let line_no = index + 1;
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        collect_inline_links(line, line_no, &mut links);
        if let Some(url) = reference_definition(line) {
            links.push((line_no, url));
        }
    }
    links
}

fn collect_inline_links(line: &str, line_no: usize, out: &mut Vec<(usize, String)>) {
    let mut rest = line;
    while let Some(start) = rest.find("](") {
        let after = &rest[start + 2..];
        let Some(end) = after.find(')') else {
            break;
        };
        out.push((line_no, inline_link_url(&after[..end])));
        rest = &after[end + 1..];
    }
}

/// The address inside `(...)`: `path.md`, `path.md "Title"` or `<path with space.md>`.
/// A title after the address is not part of it.
fn inline_link_url(inside: &str) -> String {
    let inside = inside.trim();
    if inside.starts_with('<') {
        let address = inside
            .split_once('>')
            .map_or(inside, |(address, _)| address);
        return trim_link_url(address);
    }
    trim_link_url(inside.split_whitespace().next().unwrap_or_default())
}

fn reference_definition(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') {
        return None;
    }
    let close = trimmed.find("]:")?;
    let url = trimmed[close + 2..].trim();
    if url.is_empty() || url.contains(' ') && !url.starts_with('<') {
        // Allow `<path with space>` later; a title after the URL is common:
        // `[id]: path "title"`
        let token = url.split_whitespace().next().unwrap_or("");
        if token.is_empty() {
            return None;
        }
        return Some(trim_link_url(token));
    }
    Some(trim_link_url(url))
}

fn trim_link_url(url: &str) -> String {
    url.trim()
        .trim_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_string()
}

fn local_markdown_target(url: &str) -> Option<&str> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    if url.split_once(':').is_some_and(|(scheme, _)| {
        matches!(scheme, "http" | "https" | "mailto" | "ftp" | "irc" | "data")
    }) {
        return None;
    }
    let path = url.split_once('#').map_or(url, |(path, _)| path);
    if path.is_empty() {
        return None;
    }
    Some(path)
}

fn read(path: impl AsRef<Path>) -> anyhow::Result<String> {
    let path = path.as_ref();
    fs::read_to_string(path).with_context(|| format!("read {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask lives in the workspace")
            .to_path_buf()
    }

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sovra-xtask-docs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(dir.join("docs")).unwrap();
        dir
    }

    fn write_minimal_graphs(root: &Path) {
        let logo = root.join("crates/sovra-ui/assets/branding");
        fs::create_dir_all(&logo).unwrap();
        fs::write(
            logo.join("sovra-logo.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();
        let mermaid = "```mermaid\nflowchart TB\n  app[\"sovra-app\"] --> ui[\"sovra-ui\"]\n  ui --> runtime[\"sovra-runtime\"]\n  runtime --> core[\"sovra-core\"]\n  ui -->|Command RunPrompt| runtime\n  runtime -->|Event| ui\n```\n";
        fs::write(
            root.join("README.md"),
            passing_sales_readme("See [architecture](docs/architecture.md).\n", mermaid),
        )
        .unwrap();
        fs::write(
            root.join("docs/architecture.md"),
            format!("# Architecture\n\n{mermaid}"),
        )
        .unwrap();
        fs::write(
            root.join("docs/memory-capture-and-recall.md"),
            format!("# Memory\n\n{mermaid}"),
        )
        .unwrap();
    }

    #[test]
    fn workspace_readme_and_docs_pass_the_shipped_check() {
        check(&workspace_root()).expect("README and top-level docs must satisfy check-docs");
    }

    #[test]
    fn shipped_readme_html_header_uses_the_product_logo() {
        let root = workspace_root();
        let readme = root.join("README.md");
        let source = fs::read_to_string(&readme).expect("shipped README");
        require_readme_logo(&root, &source).expect("shipped README logo");
        let logo = root.join(README_LOGO);
        assert!(logo.is_file(), "shipped logo missing at {}", logo.display());
        eprintln!(
            "checked shipped README {} for HTML img src {README_LOGO} with a non-empty alt; file {}",
            readme.display(),
            logo.display()
        );
    }

    #[test]
    fn readme_logo_without_an_accessible_name_fails() {
        let root = scratch();
        let logo = root.join(README_LOGO);
        fs::create_dir_all(logo.parent().expect("logo parent")).unwrap();
        fs::write(&logo, "<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();
        let source = format!("<img src=\"{README_LOGO}\" alt=\"\">\n");
        let error = require_readme_logo(&root, &source).expect_err("empty alt must fail");
        assert!(error.to_string().contains("accessible name"), "{error:#}");
    }

    #[test]
    fn missing_mermaid_fails() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(root.join("README.md"), "# App\n\nNo graph.\n").unwrap();
        let error = check(&root).expect_err("README without mermaid must fail");
        assert!(
            error.to_string().contains("mermaid"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn mermaid_without_protocol_names_fails() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(
            root.join("README.md"),
            "# App\n\n```mermaid\nflowchart LR\n  a-->b\n```\n",
        )
        .unwrap();
        let error = check(&root).expect_err("README mermaid must name the protocol");
        assert!(
            error.to_string().contains("Command") || error.to_string().contains("protocol"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn broken_relative_link_fails() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(
            root.join("docs/architecture.md"),
            "# Architecture\n\n```mermaid\nflowchart LR\n  a-->b\n```\n\nSee [missing](nope.md).\n",
        )
        .unwrap();
        let error = check(&root).expect_err("broken relative link must fail");
        assert!(
            error.to_string().contains("nope.md"),
            "unexpected error: {error:#}"
        );
    }

    #[test]
    fn http_links_and_same_file_anchors_are_ignored() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(
            root.join("docs/architecture.md"),
            "# Architecture\n\n```mermaid\nflowchart LR\n  a-->b\n```\n\nSee [web](https://example.com) and [here](#architecture).\n",
        )
        .unwrap();
        check(&root).expect("http and fragment-only links are not files");
    }

    #[test]
    fn links_inside_code_fences_are_ignored() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(
            root.join("docs/architecture.md"),
            "# Architecture\n\n```mermaid\nflowchart LR\n  a-->b\n```\n\n```md\n[missing](nope.md)\n```\n",
        )
        .unwrap();
        check(&root).expect("fenced example links are not live links");
    }

    #[test]
    fn anchor_suffix_still_resolves_the_file() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(
            root.join("docs/architecture.md"),
            "# Architecture\n\n```mermaid\nflowchart LR\n  a-->b\n```\n\nSee [memory](memory-capture-and-recall.md#one-ordinary-chat-turn).\n",
        )
        .unwrap();
        check(&root).expect("fragment after a real path still resolves");
    }

    #[test]
    fn nested_guides_and_contributor_files_are_checked() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::create_dir_all(root.join("docs/nested")).unwrap();
        fs::write(root.join("docs/nested/guide.md"), "[missing](missing.md)\n").unwrap();
        fs::write(root.join("CONTRIBUTING.md"), "[missing](missing.md)\n").unwrap();
        let error = check(&root).expect_err("nested and contributor links must be checked");
        let message = error.to_string();
        assert!(message.contains("docs/nested/guide.md"), "{message}");
        assert!(message.contains("CONTRIBUTING.md"), "{message}");
    }

    #[test]
    fn nested_links_resolve_from_their_own_directory() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::create_dir_all(root.join("docs/nested")).unwrap();
        fs::write(
            root.join("docs/nested/guide.md"),
            "[architecture](../architecture.md)\n",
        )
        .unwrap();
        check(&root).expect("nested relative links use the guide's directory");
    }

    #[test]
    fn a_link_with_a_title_resolves_to_its_file() {
        assert_eq!(inline_link_url("path.md \"Title\""), "path.md");
        assert_eq!(inline_link_url(" path.md#part 'Title' "), "path.md#part");
        assert_eq!(inline_link_url("<my file.md> \"Title\""), "my file.md");
        assert_eq!(inline_link_url("path.md"), "path.md");
        assert_eq!(inline_link_url(""), "");
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(
            root.join("docs/guide.md"),
            "[architecture](architecture.md \"How it fits together\")\n",
        )
        .unwrap();
        check(&root).expect("a title after the address is not part of the path");
        fs::write(
            root.join("docs/guide.md"),
            "[gone](gone.md \"A title does not hide a dead link\")\n",
        )
        .unwrap();
        let message = check(&root).expect_err("dead link").to_string();
        assert!(message.contains("docs/guide.md"), "{message}");
    }

    #[test]
    fn packaging_examples_skills_and_xtask_are_checked_but_build_output_is_not() {
        for folder in [
            "packaging/relay",
            "examples/template",
            "skills/a-skill",
            "xtask",
        ] {
            let root = scratch();
            write_minimal_graphs(&root);
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(root.join(folder).join("README.md"), "[gone](gone.md)\n").unwrap();
            let message = check(&root)
                .expect_err("a dead link there must fail")
                .to_string();
            assert!(message.contains("README.md"), "{folder}: {message}");
        }
        let root = scratch();
        write_minimal_graphs(&root);
        for generated in ["examples/plugin/target/doc", "docs/node_modules/pkg"] {
            fs::create_dir_all(root.join(generated)).unwrap();
            fs::write(root.join(generated).join("README.md"), "[gone](gone.md)\n").unwrap();
        }
        check(&root).expect("other people's Markdown in build output is not ours to check");
    }

    fn passing_sales_readme(extra: &str, mermaid: &str) -> String {
        use std::fmt::Write as _;
        let mut images = String::new();
        for asset in SALES_ASSETS {
            // Installer names are bare filenames. Picture paths contain a slash.
            if !asset.contains('/') {
                continue;
            }
            writeln!(images, "<img src=\"{asset}\" alt=\"{asset}\">").unwrap();
        }
        format!(
            "<img src=\"{README_LOGO}\" alt=\"Sovra logo\">\n\n{images}\n\
             {extra}\n\
             <details>\n<summary>For developers</summary>\n\n\
             cargo xtask setup\n\ncargo xtask dev\n\n{mermaid}</details>\n"
        )
    }

    fn words(count: usize) -> String {
        (1..=count)
            .map(|index| format!("w{index}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn minimal_mermaid() -> &'static str {
        "```mermaid\nflowchart TB\n  app[\"sovra-app\"] --> ui[\"sovra-ui\"]\n  ui --> runtime[\"sovra-runtime\"]\n  runtime --> core[\"sovra-core\"]\n  ui -->|Command RunPrompt| runtime\n  runtime -->|Event| ui\n```\n"
    }

    #[test]
    fn shipped_readme_sales_page_meets_the_word_caps() {
        let source =
            fs::read_to_string(workspace_root().join("README.md")).expect("shipped README");
        let shape = require_readme_sales_shape(&source).expect("sales shape");
        assert!(
            shape.total_words() <= SALES_WORD_CAP,
            "visible words {}",
            shape.total_words()
        );
        assert!(
            shape.max_prose() <= SALES_PROSE_CAP,
            "longest prose {}",
            shape.max_prose()
        );
        assert!(
            shape.max_cell() <= SALES_CELL_CAP,
            "longest cell {}",
            shape.max_cell()
        );
        let report = shape.report();
        assert!(
            report.contains("docs/assets/readme/app-chat.png"),
            "{report}"
        );
        assert!(report.contains("./scripts/open-sovra"), "{report}");
        assert!(report.contains(README_LOGO), "{report}");
        eprintln!("{report}");
    }

    #[test]
    fn sales_page_over_the_prose_cap_fails_check() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(
            root.join("README.md"),
            passing_sales_readme(&format!("<p>{}</p>\n", words(33)), minimal_mermaid()),
        )
        .unwrap();
        let error = check(&root).expect_err("a 33-word paragraph must fail");
        assert!(
            error.to_string().contains("33 words") && error.to_string().contains("max 32"),
            "{error:#}"
        );
    }

    #[test]
    fn sales_page_over_the_list_cap_fails_check() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(
            root.join("README.md"),
            passing_sales_readme(&format!("- {}\n", words(33)), minimal_mermaid()),
        )
        .unwrap();
        let error = check(&root).expect_err("a 33-word list item must fail");
        assert!(error.to_string().contains("list-item"), "{error:#}");
    }

    #[test]
    fn sales_page_over_the_cell_cap_fails_check() {
        let root = scratch();
        write_minimal_graphs(&root);
        fs::write(
            root.join("README.md"),
            passing_sales_readme(
                &format!("<table><tr><td>{}</td></tr></table>\n", words(13)),
                minimal_mermaid(),
            ),
        )
        .unwrap();
        let error = check(&root).expect_err("a 13-word cell must fail");
        assert!(
            error.to_string().contains("table-cell") && error.to_string().contains("max 12"),
            "{error:#}"
        );
    }

    #[test]
    fn sales_page_over_the_total_cap_fails_check() {
        let root = scratch();
        write_minimal_graphs(&root);
        let chunk = format!("<p>{}</p>\n", words(32));
        fs::write(
            root.join("README.md"),
            passing_sales_readme(&chunk.repeat(20), minimal_mermaid()),
        )
        .unwrap();
        let error = check(&root).expect_err("more than 520 visible words must fail");
        assert!(error.to_string().contains("max 520"), "{error:#}");
    }

    #[test]
    fn sales_page_missing_screenshot_or_installer_fails_check() {
        let root = scratch();
        write_minimal_graphs(&root);
        let readme = passing_sales_readme("", minimal_mermaid()).replace(
            "docs/assets/readme/app-groups.png",
            "docs/assets/readme/app-missing.png",
        );
        fs::write(root.join("README.md"), &readme).unwrap();
        let error = check(&root).expect_err("a missing screenshot must fail");
        assert!(error.to_string().contains("app-groups.png"), "{error:#}");
        let readme = passing_sales_readme("", minimal_mermaid())
            .replace("./scripts/open-sovra", "./scripts/missing-command");
        fs::write(root.join("README.md"), readme).unwrap();
        let error = check(&root).expect_err("a missing source command must fail");
        assert!(
            error.to_string().contains("./scripts/open-sovra"),
            "{error:#}"
        );
    }

    #[test]
    fn sales_page_empty_image_alt_fails_check() {
        let root = scratch();
        write_minimal_graphs(&root);
        let readme = passing_sales_readme(
            "<img src=\"docs/assets/readme/app-chat.png\" alt=\"\">\n",
            minimal_mermaid(),
        );
        fs::write(root.join("README.md"), readme).unwrap();
        let error = check(&root).expect_err("an empty image alt must fail");
        assert!(error.to_string().contains("accessible name"), "{error:#}");
    }

    #[test]
    fn developer_details_body_does_not_count_toward_the_sales_caps() {
        let essay = words(40);
        let readme = passing_sales_readme(
            &format!("<details><summary>Notes</summary><p>{essay}</p></details>\n"),
            minimal_mermaid(),
        );
        let shape = sales_shape(&readme);
        assert!(
            shape.max_prose() <= SALES_PROSE_CAP,
            "details body was counted: {}",
            shape.report()
        );
        assert!(
            !shape.report().contains("w40"),
            "details body leaked into the sales page:\n{}",
            shape.report()
        );
        check_shape_accepts_short_page(&readme);
    }

    fn check_shape_accepts_short_page(readme: &str) {
        require_readme_sales_shape(readme).expect("short page");
    }

    #[test]
    fn image_alt_is_not_counted_and_link_text_is() {
        let alt = words(40);
        let readme = passing_sales_readme(
            &format!(
                "<p><img src=\"docs/assets/readme/app-chat.png\" alt=\"{alt}\">Hello</p>\n\
                 <p>[two words](https://example.com/alpha/beta/gamma)</p>\n"
            ),
            minimal_mermaid(),
        );
        let shape = sales_shape(&readme);
        let report = shape.report();
        assert!(report.contains("paragraph 1 | Hello"), "{report}");
        assert!(report.contains("paragraph 2 | two words"), "{report}");
        assert!(!report.contains("w40"), "{report}");
        assert!(!report.contains("example.com"), "{report}");
    }

    #[test]
    fn picture_element_is_not_parsed_as_a_paragraph_tag() {
        let readme = passing_sales_readme(
            "<p><picture><source srcset=\"docs/assets/readme/headline-dark.svg\"><img src=\"docs/assets/readme/headline-light.svg\" alt=\"Headline\"></picture></p>\n<p>Hello there friend</p>\n",
            minimal_mermaid(),
        );
        let shape = sales_shape(&readme);
        assert!(
            shape
                .blocks
                .iter()
                .any(|block| block.text == "Hello there friend"),
            "{}",
            shape.report()
        );
        assert!(
            shape
                .blocks
                .iter()
                .all(|block| block.words <= SALES_PROSE_CAP),
            "{}",
            shape.report()
        );
    }

    fn workspace_package_version(manifest: &str) -> String {
        let mut in_package = false;
        for line in manifest.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                in_package = trimmed == "[workspace.package]";
                continue;
            }
            if in_package && let Some(value) = trimmed.strip_prefix("version") {
                let value = value
                    .trim()
                    .trim_start_matches('=')
                    .trim()
                    .trim_matches('"');
                assert!(!value.is_empty(), "workspace package version is empty");
                return value.to_string();
            }
        }
        panic!("Cargo.toml has no [workspace.package] version");
    }

    #[test]
    fn readme_shows_the_workspace_version_and_the_clone_command() {
        let root = workspace_root();
        let readme = fs::read_to_string(root.join("README.md")).expect("README");
        let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("Cargo.toml");
        let version = workspace_package_version(&manifest);
        let command = "./scripts/open-sovra";
        let shown = format!("Version {version}");
        assert!(
            readme.contains(&shown),
            "README must show the workspace version {version}"
        );
        assert!(!readme.contains("img.shields.io/github/v/release"));
        assert!(!readme.contains("releases/latest/download"));
        assert!(readme.contains("git clone https://github.com/Sovra-AI/SovraHarness.git"));
        assert!(readme.contains(command));
        let getting_started =
            fs::read_to_string(root.join("docs/getting-started.md")).expect("getting started");
        assert!(!getting_started.contains("releases/latest/download"));
        assert!(!getting_started.contains("SovraHarness-osx-Setup.pkg"));
        assert!(!getting_started.contains("SovraHarness-win-Setup.exe"));
        assert!(!getting_started.contains("SovraHarness.AppImage"));
        assert!(getting_started.contains("git clone https://github.com/Sovra-AI/SovraHarness.git"));
        assert!(getting_started.contains(command));
        let windows = "scripts\\open-sovra.cmd";
        assert!(readme.contains(windows), "README names the Windows command");
        assert!(
            getting_started.contains(windows),
            "getting started names the Windows command"
        );
        let windows_script =
            fs::read_to_string(root.join("scripts/open-sovra.cmd")).expect("open-sovra.cmd");
        let windows_setup = windows_script
            .find("cargo xtask setup")
            .expect("Windows command calls checkout setup");
        let windows_launch = windows_script
            .find("cargo xtask dev")
            .expect("Windows command calls the desktop launch");
        assert!(
            windows_setup < windows_launch,
            "Windows setup must run before the desktop launch"
        );
        println!("package version {version}");
        println!("command {command}");
        println!("windows command {windows}");
        println!("pass");
    }

    #[test]
    fn open_sovra_explains_setup_then_the_desktop_launch() {
        let root = workspace_root();
        let script = fs::read_to_string(root.join("scripts/open-sovra")).expect("open-sovra");
        let setup_at = script
            .find("cargo xtask setup")
            .expect("script calls checkout setup");
        let launch_at = script
            .find("cargo xtask dev")
            .expect("script calls the desktop launch");
        assert!(
            setup_at < launch_at,
            "setup must run before the desktop launch"
        );
        for run in 1..=2 {
            let output = std::process::Command::new(root.join("scripts/open-sovra"))
                .arg("--explain")
                .current_dir(&root)
                .output()
                .expect("explain mode runs");
            assert!(
                output.status.success(),
                "explain run {run} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let text = String::from_utf8(output.stdout).expect("explain output is utf-8");
            assert!(
                text.contains("cargo xtask setup") && text.contains("cargo xtask dev"),
                "explain run {run} did not print the launch: {text}"
            );
            println!("explain run {run}");
            println!("{text}");
        }
        println!("pass");
    }
}
