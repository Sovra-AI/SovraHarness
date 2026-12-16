//! Guards the one-test-binary-per-crate layout.
//!
//! A crate with `autotests = false` builds only `tests/integration.rs`; every other
//! `tests/*.rs` file is a module of it. Cargo silently ignores a test file nobody
//! declared, so a new file would never compile or run. This check names it instead.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context as _, bail};

const ROOT_FILE: &str = "integration.rs";

pub(crate) fn check(root: &Path) -> anyhow::Result<()> {
    let mut problems = Vec::new();
    let crates = std::fs::read_dir(root.join("crates")).context("list crates/")?;
    let mut crate_dirs: Vec<_> = crates
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    crate_dirs.sort();
    for dir in crate_dirs {
        let Ok(manifest) = std::fs::read_to_string(dir.join("Cargo.toml")) else {
            continue;
        };
        if !opts_out_of_autotests(&manifest) {
            continue;
        }
        let tests = dir.join("tests");
        let declared = match std::fs::read_to_string(tests.join(ROOT_FILE)) {
            Ok(source) => declared_modules(&source),
            Err(_) => {
                problems.push(format!(
                    "{}: autotests = false but tests/{ROOT_FILE} is missing",
                    dir.display()
                ));
                continue;
            }
        };
        for file in test_files(&tests)? {
            if !declared.contains(&file) {
                problems.push(format!(
                    "{}/tests/{file}.rs is never compiled: add `mod {file};` to tests/{ROOT_FILE}",
                    dir.display()
                ));
            }
        }
    }
    if !problems.is_empty() {
        bail!("{}", problems.join("\n"));
    }
    println!("every integration test file is part of its crate's test binary");
    Ok(())
}

fn opts_out_of_autotests(manifest: &str) -> bool {
    manifest.lines().any(|line| {
        line.split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<String>()
            == "autotests=false"
    })
}

/// File stems of `tests/*.rs`, without the root file.
fn test_files(tests: &Path) -> anyhow::Result<Vec<String>> {
    let entries = std::fs::read_dir(tests).with_context(|| format!("list {}", tests.display()))?;
    let mut stems: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|e| e == "rs"))
        .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
        .filter(|stem| format!("{stem}.rs") != ROOT_FILE)
        .collect();
    stems.sort();
    Ok(stems)
}

/// `mod name;` lines at the top level of the root file.
fn declared_modules(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("mod ")?.strip_suffix(';')?;
            Some(rest.trim().to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_autotests_opt_out() {
        assert!(opts_out_of_autotests("[package]\nautotests = false\n"));
        assert!(opts_out_of_autotests("autotests=false # one binary"));
        assert!(!opts_out_of_autotests("[package]\nname = \"x\"\n"));
        assert!(!opts_out_of_autotests("# autotests = false"));
    }

    #[test]
    fn lists_only_top_level_module_declarations() {
        let source = "//! doc\n\nmod shell;\nmod styling;\n    mod nested;\n// mod gone;\n";
        let declared = declared_modules(source);
        assert_eq!(
            declared.into_iter().collect::<Vec<_>>(),
            ["shell", "styling"]
        );
    }

    #[test]
    fn this_workspace_declares_every_test_file() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask lives inside the workspace");
        check(root).expect("every tests/*.rs is declared in tests/integration.rs");
    }
}
