//! Libraries and fonts from the public web, for a page that may not reach it.
//!
//! The AI names packages the way it would in any web page. Sovra itself downloads each
//! one from a known public library site, pins its exact version and contents, and serves
//! it to the sealed page as a local file. The page next to private records therefore
//! gets real charts, calendars and fonts without gaining any way to send a byte out.

use serde::{Deserialize, Serialize};

pub const MAX_SCREEN_PACKAGES: usize = 10;
pub const MAX_PACKAGE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_PACKAGES_BYTES: usize = 6 * 1024 * 1024;
const LIBRARY: &str = "https://cdn.jsdelivr.net/npm/";
const CDNJS: &str = "https://cdnjs.cloudflare.com/ajax/libs/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageKind {
    Script,
    Style,
}

/// One pinned package. The checksum is of the text the page is given, so a file that
/// changed on the library site is refused instead of run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenPackage {
    pub name: String,
    pub url: String,
    pub kind: PackageKind,
    pub sha256: String,
}

/// The checksum a package is pinned to.
pub fn checksum(text: &str) -> String {
    crate::plugins::sha256_hex(text.as_bytes())
}

/// Where a package is, before its version is settled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageAddress {
    Npm {
        package: String,
        version: Option<String>,
        /// Empty means the package's own default file.
        path: String,
    },
    /// A cdnjs address, which always names an exact version.
    Fixed(String),
}

impl PackageAddress {
    pub fn is_pinned(&self) -> bool {
        match self {
            Self::Npm { version, .. } => version.as_deref().is_some_and(exact),
            Self::Fixed(_) => true,
        }
    }

    #[must_use]
    pub fn at(self, exact_version: &str) -> Self {
        match self {
            Self::Npm { package, path, .. } => Self::Npm {
                package,
                version: Some(exact_version.to_owned()),
                path,
            },
            fixed @ Self::Fixed(_) => fixed,
        }
    }

    pub fn url(&self) -> String {
        match self {
            Self::Npm {
                package,
                version,
                path,
            } => {
                let version = version
                    .as_ref()
                    .map(|version| format!("@{version}"))
                    .unwrap_or_default();
                let slash = if path.is_empty() { "" } else { "/" };
                format!("{LIBRARY}{package}{version}{slash}{path}")
            }
            Self::Fixed(url) => url.clone(),
        }
    }

    /// Asks the library site which exact version a loose one means today.
    pub fn version_lookup(&self) -> Option<String> {
        let Self::Npm {
            package, version, ..
        } = self
        else {
            return None;
        };
        let wanted = version
            .as_ref()
            .map(|version| format!("?specifier={version}"))
            .unwrap_or_default();
        Some(format!(
            "https://data.jsdelivr.com/v1/packages/npm/{package}/resolved{wanted}"
        ))
    }
}

/// `1.2.3`, with or without a pre-release name after it.
pub fn exact(version: &str) -> bool {
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let mut parts = core.split('.');
    let number = |part: Option<&str>| {
        part.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    };
    number(parts.next()) && number(parts.next()) && number(parts.next()) && parts.next().is_none()
}

/// Reads what an AI wrote: `chart.js`, `chart.js@4`, `font:Figtree`, or a full address on
/// jsDelivr, unpkg, cdnjs or Google Fonts.
pub fn addresses(text: &str) -> Result<Vec<PackageAddress>, String> {
    let text = text.trim();
    if let Some(family) = text.strip_prefix("font:") {
        return Ok(vec![font(family)?]);
    }
    if let Some(query) = [
        "https://fonts.googleapis.com/css2?",
        "https://fonts.googleapis.com/css?",
    ]
    .iter()
    .find_map(|start| text.strip_prefix(start))
    {
        let query = query.replace("&amp;", "&");
        let fonts = query
            .split('&')
            .filter_map(|part| part.strip_prefix("family="))
            .flat_map(|families| families.split('|'))
            .map(|family| font(family.split(':').next().unwrap_or_default()))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(fonts);
    }
    let refused = || {
        format!(
            "`{}` cannot be used as a package. Give an npm name such as `chart.js`, `font:Figtree`, or a file on cdn.jsdelivr.net/npm, unpkg.com or cdnjs.cloudflare.com.",
            text.chars().take(120).collect::<String>()
        )
    };
    let safe = |path: &str| {
        !path.is_empty()
            && path.len() <= 200
            && path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"@/._-+^~".contains(&b))
            && !path.split('/').any(|part| matches!(part, "" | "." | ".."))
    };
    if let Some(path) = text.strip_prefix(CDNJS) {
        return if safe(path) && path.split('/').count() >= 3 {
            Ok(vec![PackageAddress::Fixed(text.to_owned())])
        } else {
            Err(refused())
        };
    }
    let path = [LIBRARY, "https://unpkg.com/", "npm:"]
        .iter()
        .find_map(|start| text.strip_prefix(start))
        .unwrap_or(text);
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    if !safe(path) {
        return Err(refused());
    }
    let scoped = path.starts_with('@');
    let mut parts = path.splitn(if scoped { 3 } else { 2 }, '/');
    let mut name = parts.next().unwrap_or_default().to_owned();
    if scoped {
        name = format!("{name}/{}", parts.next().ok_or_else(refused)?);
    }
    let file = parts.next().unwrap_or_default().to_owned();
    let (package, version) = match name[1..].find('@') {
        Some(at) => (name[..=at].to_owned(), Some(name[at + 2..].to_owned())),
        None => (name, None),
    };
    if package.is_empty() || version.as_deref() == Some("") {
        return Err(refused());
    }
    Ok(vec![PackageAddress::Npm {
        package,
        version: version.filter(|version| version != "latest"),
        path: file,
    }])
}

fn font(family: &str) -> Result<PackageAddress, String> {
    let slug = family
        .trim()
        .replace("%20", " ")
        .split(|c: char| c == '+' || c == '-' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("Give the font's family name, for example `font:Figtree`.".into());
    }
    Ok(PackageAddress::Npm {
        package: format!("@fontsource-variable/{slug}"),
        version: None,
        path: String::new(),
    })
}

/// The same font without adjustable weights, for a family that has no variable file.
pub fn plain_font(address: &PackageAddress) -> Option<PackageAddress> {
    let PackageAddress::Npm { package, path, .. } = address else {
        return None;
    };
    Some(PackageAddress::Npm {
        package: package
            .strip_prefix("@fontsource-variable/")
            .map(|slug| format!("@fontsource/{slug}"))?,
        version: None,
        path: path.clone(),
    })
}

/// Libraries a script plainly uses but did not ask for. Small models forget the list
/// more often than the code.
pub fn used_without_asking(script: &str, named: &[String]) -> Vec<&'static str> {
    [
        (
            &["ui.chart(", "new Chart("][..],
            "chart.js",
            &["chart.js@4"][..],
        ),
        (&["echarts."], "echarts", &["echarts@6"]),
        (&["ui.icon(", "lucide."], "lucide", &["lucide@1"]),
        (
            &["new Sortable(", "Sortable.create("],
            "sortablejs",
            &["sortablejs@1"],
        ),
        (
            &["new Tabulator("],
            "tabulator",
            &[
                "tabulator-tables@6",
                "tabulator-tables@6/dist/css/tabulator_simple.min.css",
            ],
        ),
        (
            &["FullCalendar."],
            "fullcalendar",
            &["fullcalendar@6/index.global.min.js"],
        ),
        (&["dayjs("], "dayjs", &["dayjs@1"]),
        (&["confetti("], "confetti", &["canvas-confetti@1"]),
        (&["d3."], "/d3", &["d3@7"]),
    ]
    .into_iter()
    .filter(|(uses, name, _)| {
        uses.iter().any(|word| script.contains(word))
            && !named
                .iter()
                .any(|asked| format!("/{asked}").to_ascii_lowercase().contains(name))
    })
    .flat_map(|(_, _, add)| add.iter().copied())
    .collect()
}

/// The browser would stop at the first line of a module loaded as a plain script.
pub fn is_module(script: &str) -> bool {
    let code = script.trim_start().trim_start_matches('\u{feff}');
    let end = script.trim_end();
    let tail = &end[end
        .char_indices()
        .rev()
        .take(400)
        .last()
        .map_or(0, |(at, _)| at)..];
    code.lines().take(40).any(|line| {
        let line = line.trim_start();
        line.starts_with("import ") || line.starts_with("import{") || line.starts_with("export ")
    }) || ["export{", "export {", "export default"]
        .iter()
        .any(|word| tail.contains(word))
}

/// A stylesheet with its fonts inside it, since the page can load nothing else.
#[derive(Debug)]
pub struct StyleParts<'a> {
    css: &'a str,
    /// Byte range of each `url(…)`, with the file it names when that can be used.
    links: Vec<(std::ops::Range<usize>, Option<String>)>,
}

impl<'a> StyleParts<'a> {
    pub fn read(css: &'a str, from: &str) -> Self {
        let (mut links, mut at) = (Vec::new(), 0);
        while let Some(start) = css[at..].find("url(").map(|found| found + at) {
            let Some(end) = css[start..].find(')').map(|found| start + found + 1) else {
                break;
            };
            let target = css[start + 4..end - 1].trim().trim_matches(['"', '\'']);
            if !target.starts_with("data:") && !target.starts_with('#') {
                links.push((start..end, beside(from, target)));
            }
            at = end;
        }
        Self { css, links }
    }

    /// Font files worth having, the Latin and Arabic alphabets first. Others fall back
    /// to the computer's own font.
    pub fn fonts(&self) -> Vec<String> {
        let mut fonts: Vec<String> = Vec::new();
        for (_, file) in &self.links {
            if let Some(file) = file
                && std::path::Path::new(file)
                    .extension()
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("woff2"))
                && !fonts.contains(file)
            {
                fonts.push(file.clone());
            }
        }
        let rank = |file: &str| {
            if file.contains("-latin-ext-") {
                2
            } else if file.contains("-latin-") {
                0
            } else if file.contains("-arabic-") {
                1
            } else {
                3
            }
        };
        fonts.sort_by_key(|file| rank(file));
        fonts.truncate(6);
        fonts
    }

    /// `found` gives the base64 of a font file. Every other link is emptied: it could
    /// only fail, and the failure would look like a broken screen.
    pub fn sealed(&self, found: impl Fn(&str) -> Option<String>) -> String {
        let mut out = String::with_capacity(self.css.len());
        let mut at = 0;
        for (range, file) in &self.links {
            out.push_str(&self.css[at..range.start]);
            match file.as_deref().and_then(&found) {
                Some(data) => {
                    out.push_str("url(data:font/woff2;base64,");
                    out.push_str(&data);
                    out.push(')');
                }
                None => out.push_str("url(data:,)"),
            }
            at = range.end;
        }
        out.push_str(&self.css[at..]);
        // "Figtree Variable" is the package's name for it; everyone writes "Figtree".
        out.replace(" Variable'", "'").replace(" Variable\"", "\"")
    }
}

fn beside(from: &str, target: &str) -> Option<String> {
    let target = target.split(['?', '#']).next().unwrap_or_default();
    if target.contains("://") || target.starts_with('/') {
        return None;
    }
    // A package's default file answers at the package's own address, with no file name.
    let path = from
        .strip_prefix(LIBRARY)
        .or_else(|| from.strip_prefix(CDNJS))?;
    let start = &from[..from.len() - path.len()];
    let mut folder: Vec<&str> = path.split('/').collect();
    let names_file = folder.len() > if path.starts_with('@') { 2 } else { 1 };
    if names_file {
        folder.pop();
    }
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                folder.pop()?;
            }
            part => folder.push(part),
        }
    }
    let file = folder.join("/");
    file.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"@/._-+".contains(&b))
        .then(|| format!("{start}{file}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> String {
        addresses(text).expect(text)[0].url()
    }

    #[test]
    fn packages_come_only_from_known_library_sites() {
        for (text, expected) in [
            ("chart.js", "https://cdn.jsdelivr.net/npm/chart.js"),
            ("chart.js@latest", "https://cdn.jsdelivr.net/npm/chart.js"),
            (
                "https://unpkg.com/lucide@1.94.0/dist/umd/lucide.js?module",
                "https://cdn.jsdelivr.net/npm/lucide@1.94.0/dist/umd/lucide.js",
            ),
            (
                "@phosphor-icons/web@2/src/regular/style.css",
                "https://cdn.jsdelivr.net/npm/@phosphor-icons/web@2/src/regular/style.css",
            ),
            (
                "font:Source Serif 4",
                "https://cdn.jsdelivr.net/npm/@fontsource-variable/source-serif-4",
            ),
            (
                "https://cdnjs.cloudflare.com/ajax/libs/Chart.js/4.4.1/chart.umd.js",
                "https://cdnjs.cloudflare.com/ajax/libs/Chart.js/4.4.1/chart.umd.js",
            ),
        ] {
            assert_eq!(url(text), expected);
        }
        let google = addresses(
            "https://fonts.googleapis.com/css2?family=DM+Sans:wght@400;700&amp;family=Fraunces&display=swap",
        )
        .expect("two fonts");
        assert_eq!(google.len(), 2);
        assert!(google[0].url().ends_with("/dm-sans"));
        for bad in [
            "https://evil.example/x.js",
            "http://cdn.jsdelivr.net/npm/x",
            "https://cdn.jsdelivr.net/gh/someone/thing/x.js",
            "a/../../b",
            "x,y",
            "//evil.example",
            "",
            "https://cdn.jsdelivr.net/npm/a@1.0.0%2f..",
        ] {
            assert!(addresses(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_an_exact_version_is_pinned() {
        for (text, pinned) in [
            ("a@1.2.3", true),
            ("a@1.2.3-beta.1", true),
            ("a@1.2", false),
            ("a", false),
        ] {
            let address = &addresses(text).expect(text)[0];
            assert_eq!(address.is_pinned(), pinned, "{text}");
        }
        let address = addresses("chart.js@4").expect("valid").remove(0);
        assert!(
            address
                .version_lookup()
                .is_some_and(|url| url.ends_with("chart.js/resolved?specifier=4"))
        );
        assert_eq!(
            address.at("4.6.3").url(),
            "https://cdn.jsdelivr.net/npm/chart.js@4.6.3"
        );
    }

    #[test]
    fn a_font_is_carried_inside_its_stylesheet_and_nothing_else_is_linked() {
        let css = "@font-face{font-family:'Figtree Variable';src:url(files/figtree-cyrillic-wght.woff2)}\
                   @font-face{src:url(\"./files/figtree-latin-wght.woff2\") format('woff2')}\
                   a{background:url(https://evil.example/x.png)}b{mask:url(#m)}";
        let parts = StyleParts::read(
            css,
            "https://cdn.jsdelivr.net/npm/@fontsource-variable/figtree@5.3.1",
        );
        let fonts = parts.fonts();
        assert_eq!(
            fonts[0],
            "https://cdn.jsdelivr.net/npm/@fontsource-variable/figtree@5.3.1/files/figtree-latin-wght.woff2"
        );
        let sealed = parts.sealed(|file| file.contains("latin").then(|| "QUJD".to_owned()));
        assert!(sealed.contains("url(data:font/woff2;base64,QUJD) format"));
        assert!(sealed.contains("font-family:'Figtree'"));
        assert!(sealed.contains("url(#m)"));
        assert!(!sealed.contains("evil") && !sealed.contains("files/"));
        let nested = StyleParts::read(
            "url(../font/a.woff2)",
            "https://cdn.jsdelivr.net/npm/x@1.0.0/css/a.css",
        );
        assert_eq!(
            nested.fonts(),
            ["https://cdn.jsdelivr.net/npm/x@1.0.0/font/a.woff2"]
        );
    }

    #[test]
    fn a_forgotten_library_is_added_once() {
        assert_eq!(used_without_asking("ui.chart({})", &[]), ["chart.js@4"]);
        assert_eq!(
            used_without_asking("new Chart(a)", &["https://x/Chart.js/4/c.js".into()]),
            [] as [&str; 0]
        );
        assert_eq!(used_without_asking("const d = 3;", &[]), [] as [&str; 0]);
    }

    #[test]
    fn a_module_is_told_from_a_plain_script() {
        assert!(is_module("/* a */\nimport x from 'y';"));
        assert!(is_module("var a=1;export{a as default};"));
        assert!(!is_module("!function(){exports.a=1}();"));
    }
}
