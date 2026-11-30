use std::fs;

use sovra_core::code::{Before, PathPattern, ProjectFileError, ProjectFiles, glob_patterns};

use super::LocalProjectFiles;

struct Project {
    _dir: tempfile::TempDir,
    root: String,
    files: LocalProjectFiles,
}

fn project() -> Project {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("app");
    fs::create_dir_all(root.join("src/ui")).expect("folders");
    fs::write(
        root.join("src/lib.rs"),
        "pub fn add(a: i32) -> i32 {\n    a + 1\n}\n",
    )
    .expect("lib");
    fs::write(
        root.join("src/ui/App.tsx"),
        "export const App = () => null;\n",
    )
    .expect("app");
    fs::write(root.join("README.md"), "# App\n").expect("readme");
    let files = LocalProjectFiles::new(dir.path().join("snapshots"));
    let root = fs::canonicalize(root)
        .expect("canonical")
        .to_string_lossy()
        .into_owned();
    Project {
        _dir: dir,
        root,
        files,
    }
}

fn all(_: &str) -> bool {
    true
}

#[test]
fn editor_saves_preserve_newer_disk_changes_and_enforce_the_project_boundary() {
    let p = project();
    p.files
        .save_text(&p.root, "README.md", "# App\n", "# Edited\n")
        .expect("save");
    assert_eq!(
        p.files.read_text(&p.root, "README.md").unwrap(),
        "# Edited\n"
    );
    p.files
        .write(&p.root, "README.md", b"# Changed by helper\n")
        .unwrap();
    assert!(
        p.files
            .save_text(&p.root, "README.md", "# Edited\n", "# Stale editor\n")
            .is_err()
    );
    assert_eq!(
        p.files.read_text(&p.root, "README.md").unwrap(),
        "# Changed by helper\n"
    );
    assert!(
        p.files
            .save_text(&p.root, "../outside.txt", "", "escape")
            .is_err()
    );
}

#[test]
fn reads_text_and_refuses_folders_and_missing_files() {
    let p = project();
    assert!(
        p.files
            .read_text(&p.root, "src/lib.rs")
            .expect("read")
            .contains("a + 1")
    );
    assert_eq!(
        p.files.read_text(&p.root, "src"),
        Err(ProjectFileError::IsFolder("src".to_owned()))
    );
    assert_eq!(
        p.files.read_text(&p.root, "nope.rs"),
        Err(ProjectFileError::NotFound("nope.rs".to_owned()))
    );
    fs::write(format!("{}/blob.bin", p.root), [0xff, 0xfe, 0x00]).expect("blob");
    assert_eq!(
        p.files.read_text(&p.root, "blob.bin"),
        Err(ProjectFileError::NotText("blob.bin".to_owned()))
    );
}

#[test]
fn dot_dot_paths_are_refused() {
    let p = project();
    assert_eq!(
        p.files.read_text(&p.root, "../snapshots"),
        Err(ProjectFileError::Escapes("../snapshots".to_owned()))
    );
    assert!(matches!(
        p.files.write(&p.root, "../evil.txt", b"x"),
        Err(ProjectFileError::Escapes(_))
    ));
}

#[cfg(unix)]
#[test]
fn symlinks_cannot_leave_the_project() {
    let p = project();
    let outside = tempfile::tempdir().expect("outside");
    fs::write(outside.path().join("secret.txt"), "secret").expect("secret");
    std::os::unix::fs::symlink(outside.path(), format!("{}/link", p.root)).expect("link");
    assert_eq!(
        p.files.read_text(&p.root, "link/secret.txt"),
        Err(ProjectFileError::Escapes("link/secret.txt".to_owned()))
    );
    let written = p.files.write(&p.root, "link/new.txt", b"x");
    assert!(
        matches!(written, Err(ProjectFileError::Escapes(_))),
        "{written:?}"
    );
    assert!(!outside.path().join("new.txt").exists());
    assert!(matches!(
        p.files.glob(&p.root, "link", &[], &all),
        Err(ProjectFileError::Escapes(_))
    ));
    // A walk from the root doesn't descend into the link either.
    let found = p.files.glob(&p.root, "", &[], &all).expect("glob");
    assert!(found.items.iter().all(|path| !path.starts_with("link")));
}

#[test]
fn lists_folders_first_without_git() {
    let p = project();
    fs::create_dir_all(format!("{}/.git", p.root)).expect("git");
    let listed = p.files.list(&p.root, "").expect("list");
    let names: Vec<(&str, bool)> = listed
        .items
        .iter()
        .map(|e| (e.path.as_str(), e.is_folder))
        .collect();
    assert_eq!(names, [("src", true), ("README.md", false)]);
    let nested = p.files.list(&p.root, "src").expect("list");
    assert_eq!(nested.items[0].path, "src/ui");
}

#[test]
fn globs_skip_git_ignored_files_and_hidden_ones() {
    let p = project();
    fs::write(format!("{}/.gitignore", p.root), "dist/\n").expect("ignore");
    fs::create_dir_all(format!("{}/dist", p.root)).expect("dist");
    fs::write(format!("{}/dist/out.tsx", p.root), "x").expect("out");
    fs::write(format!("{}/.env", p.root), "KEY=1").expect("env");
    let patterns = glob_patterns("*.{rs,tsx}").expect("patterns");
    let found = p.files.glob(&p.root, "", &patterns, &all).expect("glob");
    assert_eq!(found.items, ["src/lib.rs", "src/ui/App.tsx"]);
    let everything = p
        .files
        .glob(&p.root, "", &[], &|path: &str| path != ".env")
        .expect("glob");
    assert!(everything.items.contains(&".gitignore".to_owned()));
    assert!(!everything.items.contains(&".env".to_owned()));
}

#[test]
fn grep_finds_lines_and_respects_include_and_visibility() {
    let p = project();
    let found = p
        .files
        .grep(&p.root, "", r"fn \w+", &[], &all)
        .expect("grep");
    assert_eq!(found.items.len(), 1);
    assert_eq!(found.items[0].path, "src/lib.rs");
    assert_eq!(found.items[0].line, 1);
    let only_tsx = PathPattern::new("**/*.tsx").expect("pattern");
    let found = p
        .files
        .grep(&p.root, "", "App|fn", &[only_tsx], &all)
        .expect("grep");
    assert_eq!(found.items[0].path, "src/ui/App.tsx");
    let hidden = p
        .files
        .grep(&p.root, "", "fn", &[], &|path: &str| path != "src/lib.rs")
        .expect("grep");
    assert_eq!(hidden.items, Vec::new());
    assert!(matches!(
        p.files.grep(&p.root, "", "(", &[], &all),
        Err(ProjectFileError::Pattern(_))
    ));
}

#[test]
fn writes_create_folders_and_replace_atomically() {
    let p = project();
    p.files
        .write(&p.root, "src/new/mod.rs", b"// new\n")
        .expect("write");
    assert_eq!(
        fs::read_to_string(format!("{}/src/new/mod.rs", p.root)).expect("read"),
        "// new\n"
    );
    p.files
        .write(&p.root, "README.md", b"# Two\n")
        .expect("write");
    let leftovers: Vec<_> = fs::read_dir(&p.root)
        .expect("dir")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty());
    assert!(matches!(
        p.files.write(&p.root, "src", b"x"),
        Err(ProjectFileError::IsFolder(_))
    ));
}

#[cfg(unix)]
#[test]
fn writes_keep_a_script_executable() {
    use std::os::unix::fs::PermissionsExt as _;
    let p = project();
    let script = format!("{}/run.sh", p.root);
    fs::write(&script, "#!/bin/sh\n").expect("script");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
    p.files
        .write(&p.root, "run.sh", b"#!/bin/sh\necho hi\n")
        .expect("write");
    let mode = fs::metadata(&script).expect("meta").permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
}

#[test]
fn snapshots_restore_content_and_missing_files() {
    let p = project();
    let before = p.files.snapshot(&p.root, "src/lib.rs").expect("snapshot");
    assert!(matches!(before, Before::Content { .. }));
    p.files
        .write(&p.root, "src/lib.rs", b"changed")
        .expect("write");
    p.files
        .restore(&p.root, "src/lib.rs", &before)
        .expect("restore");
    assert!(
        p.files
            .read_text(&p.root, "src/lib.rs")
            .expect("read")
            .contains("a + 1")
    );

    let missing = p.files.snapshot(&p.root, "src/added.rs").expect("snapshot");
    assert_eq!(missing, Before::Missing);
    p.files.write(&p.root, "src/added.rs", b"x").expect("write");
    p.files
        .restore(&p.root, "src/added.rs", &missing)
        .expect("restore");
    assert!(!std::path::Path::new(&format!("{}/src/added.rs", p.root)).exists());

    let bogus = Before::Content {
        hash: "../../etc/passwd".to_owned(),
    };
    assert!(p.files.restore(&p.root, "src/lib.rs", &bogus).is_err());
}
