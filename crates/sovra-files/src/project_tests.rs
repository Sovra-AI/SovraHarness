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
fn parallel_search_keeps_serial_order_visibility_and_result_limits() {
    let p = project();
    let root = std::path::Path::new(&p.root);
    fs::create_dir(root.join("many")).unwrap();
    for n in 0..96 {
        fs::write(
            root.join(format!("many/{n:03}.rs")),
            format!("{}\nunique-{n}", "café needle\n".repeat(4)),
        )
        .unwrap();
    }
    fs::write(root.join("many/denied.rs"), "needle secret").unwrap();
    fs::write(root.join("many/binary.rs"), b"needle\0binary").unwrap();
    fs::write(root.join(".gitignore"), "many/ignored.rs\n").unwrap();
    fs::write(root.join("many/ignored.rs"), "needle ignored").unwrap();
    let visible = |path: &str| !path.ends_with("denied.rs");
    for pattern in ["needle", "unique-95", "absent", "café"] {
        let regex = regex::Regex::new(pattern).unwrap();
        let walked = super::walk(&p.root, "many").unwrap();
        let dir = super::open_root(&p.root).unwrap();
        let mut expected = Vec::new();
        let mut truncated = walked.truncated;
        for path in walked.items.iter().filter(|path| visible(path)) {
            if super::append_matches(&mut expected, super::grep_file(&dir, path, &regex)) {
                truncated = true;
                break;
            }
        }
        let actual = p
            .files
            .grep(&p.root, "many", pattern, &[], &visible)
            .unwrap();
        assert_eq!(actual.items, expected, "{pattern}");
        assert_eq!(actual.truncated, truncated, "{pattern}");
        assert!(actual.items.iter().all(|m| !m.path.contains("denied")
            && !m.path.contains("ignored")
            && !m.path.contains("binary")));
    }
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
fn helper_writes_compare_and_snapshot_existing_and_missing_files() {
    let p = project();
    let before = p
        .files
        .write_text_checked(&p.root, "README.md", Some("# App\n"), "updated\n", true)
        .unwrap();
    assert!(
        p.files
            .write_text_checked(&p.root, "README.md", Some("# App\n"), "stale\n", true)
            .is_err()
    );
    assert_eq!(
        p.files.read_text(&p.root, "README.md").unwrap(),
        "updated\n"
    );
    p.files
        .restore(&p.root, "README.md", before.as_ref().unwrap())
        .unwrap();
    assert_eq!(p.files.read_text(&p.root, "README.md").unwrap(), "# App\n");
    assert_eq!(
        p.files
            .write_text_checked(&p.root, "new.txt", None, "first", true)
            .unwrap(),
        Some(Before::Missing)
    );
    assert!(
        p.files
            .write_text_checked(&p.root, "new.txt", None, "stale create", true)
            .is_err()
    );
    assert!(
        p.files
            .write_text_checked(&p.root, "../outside.txt", None, "escape", true)
            .is_err()
    );
}

#[test]
fn disabling_snapshots_keeps_checked_writes_without_retaining_file_bytes() {
    let p = project();
    assert_eq!(
        p.files
            .write_text_checked(&p.root, "README.md", Some("# App\n"), "changed\n", false)
            .unwrap(),
        None
    );
    assert_eq!(
        p.files
            .write_text_checked(&p.root, "new.txt", None, "created", false)
            .unwrap(),
        None
    );
    assert!(!p.files.snapshots.exists());
    assert!(
        p.files
            .write_text_checked(&p.root, "README.md", Some("# App\n"), "stale", false)
            .is_err()
    );
    assert_eq!(
        p.files.read_text(&p.root, "README.md").unwrap(),
        "changed\n"
    );
}

#[test]
fn concurrent_helper_writes_cannot_overwrite_a_successful_change() {
    let p = project();
    let successes = std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..8)
            .map(|i| {
                let p = &p;
                scope.spawn(move || {
                    p.files.write_text_checked(
                        &p.root,
                        "README.md",
                        Some("# App\n"),
                        &format!("writer {i}\n"),
                        true,
                    )
                })
            })
            .collect();
        jobs.into_iter().flat_map(|job| job.join().unwrap()).count()
    });
    assert_eq!(successes, 1);
}

#[test]
fn sparse_searches_report_incomplete_traversal_of_a_large_project() {
    let p = project();
    let tree = std::path::Path::new(&p.root).join("many");
    fs::create_dir_all(&tree).unwrap();
    for i in 0..=super::MAX_SEARCHED_FILES {
        fs::write(tree.join(format!("{i:05}.txt")), "ordinary line\n").unwrap();
    }
    let found = p
        .files
        .glob(
            &p.root,
            "many",
            &[PathPattern::new("**/absent").unwrap()],
            &all,
        )
        .unwrap();
    assert_eq!(found.items, [] as [String; 0]);
    assert!(
        found.truncated,
        "an unvisited part of the tree may contain a matching file"
    );
    let found = p.files.grep(&p.root, "many", "absent", &[], &all).unwrap();
    assert_eq!(found.items, [] as [sovra_core::code::GrepMatch; 0]);
    assert!(
        found.truncated,
        "no match in visited files is not a complete negative result"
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
    // A file can be the target, as OpenCode's grep path allows.
    let one = p
        .files
        .grep(&p.root, "src/lib.rs", "fn", &[], &all)
        .expect("grep one file");
    assert_eq!(one.items.len(), 1);
    assert_eq!(one.items[0].path, "src/lib.rs");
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

#[test]
fn checked_restore_refuses_a_later_edit_before_restoring_any_file() {
    use sovra_core::code::RestoreFile;
    let p = project();
    let before = p.files.snapshot(&p.root, "README.md").unwrap();
    p.files.write(&p.root, "README.md", b"helper\n").unwrap();
    p.files
        .write(&p.root, "created.txt", b"helper-created\n")
        .unwrap();
    let restore = vec![
        RestoreFile {
            path: "created.txt".into(),
            before: Before::Missing,
            expected: Before::of(Some(b"helper-created\n")),
        },
        RestoreFile {
            path: "README.md".into(),
            before,
            expected: Before::of(Some(b"helper\n")),
        },
    ];
    fs::write(format!("{}/README.md", p.root), "editor\n").unwrap();
    assert!(p.files.restore_checked(&p.root, &restore).is_err());
    assert_eq!(p.files.read_text(&p.root, "README.md").unwrap(), "editor\n");
    assert_eq!(
        p.files.read_text(&p.root, "created.txt").unwrap(),
        "helper-created\n"
    );
    fs::write(format!("{}/README.md", p.root), "helper\n").unwrap();
    p.files.restore_checked(&p.root, &restore).unwrap();
    assert_eq!(p.files.read_text(&p.root, "README.md").unwrap(), "# App\n");
    assert!(matches!(
        p.files.read_text(&p.root, "created.txt"),
        Err(ProjectFileError::NotFound(_))
    ));
}

#[cfg(unix)]
#[test]
fn saving_through_a_link_changes_the_file_it_names_and_keeps_the_link() {
    let p = project();
    let root = std::path::Path::new(&p.root);
    fs::create_dir_all(root.join("docs")).expect("docs");
    fs::write(root.join("docs/GUIDE.md"), "old\n").expect("target");
    std::os::unix::fs::symlink("docs/GUIDE.md", root.join("GUIDE.md")).expect("link");

    p.files
        .save_text(&p.root, "GUIDE.md", "old\n", "new\n")
        .expect("save through the link");

    assert_eq!(
        fs::read_to_string(root.join("docs/GUIDE.md")).expect("target"),
        "new\n"
    );
    assert!(
        fs::symlink_metadata(root.join("GUIDE.md"))
            .expect("link")
            .is_symlink(),
        "the link was replaced by a file"
    );
    assert_eq!(
        p.files.read_text(&p.root, "GUIDE.md").expect("read"),
        "new\n"
    );
}

#[test]
fn a_snapshot_cut_short_on_disk_is_written_again() {
    let p = project();
    let Before::Content { hash } = p.files.snapshot(&p.root, "README.md").expect("snapshot") else {
        panic!("the file exists");
    };
    let stored = p.files.snapshot_path(&hash).expect("path");
    // What a power loss between the write and the sync can leave behind.
    fs::write(&stored, b"").expect("truncate");

    let before = p.files.snapshot(&p.root, "README.md").expect("again");
    fs::write(std::path::Path::new(&p.root).join("README.md"), "changed").expect("edit");
    p.files
        .restore(&p.root, "README.md", &before)
        .expect("restore");
    assert_eq!(
        p.files.read_text(&p.root, "README.md").expect("read"),
        "# App\n"
    );
}

#[cfg(unix)]
#[test]
fn a_named_pipe_is_refused_instead_of_waiting_for_a_writer() {
    let p = project();
    let pipe = std::path::Path::new(&p.root).join("events");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());

    let (done, finished) = std::sync::mpsc::channel();
    let files = p.files.clone();
    let root = p.root;
    std::thread::spawn(move || {
        let _ = done.send((
            files.read_text(&root, "events"),
            files.snapshot(&root, "events"),
        ));
    });
    let (read, snapshot) = finished
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("reading a pipe must not block");
    assert!(matches!(read, Err(ProjectFileError::Io { .. })), "{read:?}");
    assert!(snapshot.is_err());
}

#[test]
fn pictures_come_back_as_media_and_pdfs_as_their_text() {
    use crate::format_tests::{pdf, stream};
    let p = project();
    let root = std::path::Path::new(&p.root);
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(8, 6)
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("png");
    fs::write(root.join("logo.png"), png.get_ref()).expect("write png");
    let picture = p.files.read_media(&p.root, "logo.png").expect("picture");
    assert_eq!(picture.images.len(), 1);
    assert_eq!(picture.images[0].mime_type, "image/png");
    assert!(picture.images[0].data.starts_with(b"\x89PNG"));

    let invoice = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        stream(b"BT /F1 12 Tf 20 100 Td (Garden invoice total: 93 dirhams.) Tj ET", ""),
    ]);
    fs::write(root.join("invoice.pdf"), invoice).expect("write pdf");
    let document = p.files.read_media(&p.root, "invoice.pdf").expect("pdf");
    assert!(document.text.contains("93"), "{}", document.text);
    // Its pages may come along as pictures, as chat attachments do, a few at most.
    assert!(document.images.len() <= 4);
    assert!(
        document
            .images
            .iter()
            .all(|image| image.mime_type.starts_with("image/"))
    );

    assert!(p.files.read_media(&p.root, "../outside.png").is_err());
}

struct XorSnapshotCipher(u8);

impl sovra_core::VaultCipher for XorSnapshotCipher {
    fn encrypt(
        &self,
        domain: &str,
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, sovra_core::VaultError> {
        let mut out = sovra_core::vault::SVE1_MAGIC.to_vec();
        let tag = domain
            .bytes()
            .chain(aad.iter().copied())
            .fold(self.0, |acc, b| acc.wrapping_add(b).rotate_left(1));
        out.push(tag);
        out.extend(plaintext.iter().map(|b| b ^ tag ^ self.0));
        Ok(out)
    }

    fn decrypt(
        &self,
        domain: &str,
        aad: &[u8],
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, sovra_core::VaultError> {
        let rest = ciphertext
            .strip_prefix(sovra_core::vault::SVE1_MAGIC)
            .ok_or(sovra_core::VaultError::InvalidCiphertext)?;
        let (&tag, body) = rest
            .split_first()
            .ok_or(sovra_core::VaultError::InvalidCiphertext)?;
        let expected = domain
            .bytes()
            .chain(aad.iter().copied())
            .fold(self.0, |acc, b| acc.wrapping_add(b).rotate_left(1));
        if tag != expected {
            return Err(sovra_core::VaultError::InvalidCiphertext);
        }
        Ok(body.iter().map(|b| b ^ tag ^ self.0).collect())
    }
}

#[test]
fn rewind_snapshots_encrypt_fail_closed_when_locked_and_migrate() {
    let p = project();
    let root = std::path::Path::new(&p.root);
    let secret = "const API_SECRET: &str = \"vault-snapshot-secret\";\n";
    fs::write(root.join("lib.rs"), secret).expect("write source");

    let vault =
        sovra_core::SharedVaultCipher::unlocked(std::sync::Arc::new(XorSnapshotCipher(0x4B)));
    let encrypted_files =
        LocalProjectFiles::new(p.files.snapshots.clone()).with_vault(vault.clone());

    let before = encrypted_files
        .snapshot(&p.root, "lib.rs")
        .expect("snapshot succeeds");
    let Before::Content { ref hash } = before else {
        panic!("expected content snapshot");
    };
    let snap_path = p.files.snapshots.join(hash);
    let raw = fs::read(&snap_path).expect("snapshot file written");
    assert!(sovra_core::vault::is_encrypted_blob(&raw));
    assert!(
        !raw.windows("vault-snapshot-secret".len())
            .any(|w| w == b"vault-snapshot-secret")
    );

    // Overwrite project file and restore from encrypted snapshot.
    fs::write(root.join("lib.rs"), "modified\n").expect("overwrite");
    encrypted_files
        .restore(&p.root, "lib.rs", &before)
        .expect("restore from encrypted snapshot");
    assert_eq!(fs::read_to_string(root.join("lib.rs")).unwrap(), secret);

    // Locked vault fails closed on both snapshot and restore.
    vault.lock();
    assert!(encrypted_files.snapshot(&p.root, "lib.rs").is_err());
    assert!(encrypted_files.restore(&p.root, "lib.rs", &before).is_err());
    assert!(encrypted_files.migrate_snapshots_vault(false).is_err());

    // Plaintext store refuses SVE1 snapshot.
    assert!(p.files.restore(&p.root, "lib.rs", &before).is_err());

    // Unlock and migrate snapshot to plaintext.
    vault.unlock(std::sync::Arc::new(XorSnapshotCipher(0x4B)));
    encrypted_files
        .migrate_snapshots_vault(false)
        .expect("decrypt migration succeeds");
    let raw_plain = fs::read(&snap_path).expect("read migrated plain");
    assert!(!sovra_core::vault::is_encrypted_blob(&raw_plain));
    assert_eq!(raw_plain, secret.as_bytes());

    fs::write(root.join("lib.rs"), "changed again\n").expect("overwrite");
    p.files
        .restore(&p.root, "lib.rs", &before)
        .expect("plaintext restore works after decrypt migration");
    assert_eq!(fs::read_to_string(root.join("lib.rs")).unwrap(), secret);

    // Migrate back to encrypted (idempotent).
    encrypted_files
        .migrate_snapshots_vault(true)
        .expect("encrypt migration succeeds");
    encrypted_files
        .migrate_snapshots_vault(true)
        .expect("idempotent encrypt migration");
    assert!(sovra_core::vault::is_encrypted_blob(
        &fs::read(&snap_path).unwrap()
    ));
    fs::write(root.join("lib.rs"), "third edit\n").expect("overwrite");
    encrypted_files
        .restore(&p.root, "lib.rs", &before)
        .expect("restore works after re-encrypt migration");
    assert_eq!(fs::read_to_string(root.join("lib.rs")).unwrap(), secret);
}
