//! Looking again at a folder that did not change: the same result, and nothing written
//! about its files.

use super::*;
use sovra_core::file_index::{NoticeKind, NoticePage, NoticeQuery};

fn report(store: &LocalFileIndex, root: &IndexedRoot) -> NoticePage {
    store
        .report(&NoticeQuery {
            root_id: root.id.clone(),
            kind: None,
            contains: None,
            match_case: false,
            cursor: None,
            limit: 40,
        })
        .unwrap()
}

/// A file last changed an hour ago.
fn settled(fixture: &Fixture, path: &str, text: &str) {
    fixture.write(path, text);
    std::fs::File::options()
        .write(true)
        .open(fixture.source().join(path))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3_600))
        .unwrap();
}

/// Every saved fact about the files and the notices, with their place in the table.
fn rows(store: &LocalFileIndex) -> Vec<String> {
    let db = store.connect().unwrap();
    [
        "SELECT rowid||'|'||path||'|'||generation||'|'||observed||'|'||extraction||'|'||available FROM index_files ORDER BY rowid",
        "SELECT sequence||'|'||kind||'|'||path||'|'||message FROM index_scan_notices ORDER BY sequence",
        "SELECT sequence||'|'||path FROM index_observations ORDER BY sequence",
    ]
    .iter()
    .flat_map(|sql| {
        db.prepare(sql)
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    })
    .collect()
}

#[test]
fn a_second_look_at_an_unchanged_folder_writes_nothing_about_its_files() {
    let fixture = Fixture::new();
    for n in 0..150 {
        settled(&fixture, &format!("notes/{n}.txt"), &format!("Note {n}."));
    }
    settled(&fixture, "blank.txt", " \n");
    settled(&fixture, ".hidden", "left out");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        settled(&fixture, "closed.txt", "Nobody may read this.");
        let closed = fixture.source().join("closed.txt");
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    let first = store.scan(&root.id, &Observer::default()).unwrap();
    // Regression: the report gave the system's own "(os error 13)".
    #[cfg(unix)]
    if first.progress.failed > 0 {
        let said = first.issues.join("\n");
        assert!(said.contains("Sovra is not allowed to open this"), "{said}");
        assert!(!said.contains("os error"), "{said}");
    }
    // As if all of it had been read long ago.
    store
        .connect()
        .unwrap()
        .execute("UPDATE index_files SET observed=modified+1", [])
        .unwrap();
    let (before, first_report) = (rows(&store), report(&store, &root));

    let second = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(rows(&store), before);
    let (one, two) = (&first.progress, &second.progress);
    assert_eq!((two.bytes_read, two.indexed, two.reused), (0, 0, 151));
    assert_eq!(two.removed, 0);
    assert_eq!(
        (two.discovered, two.handled, two.failed, two.skipped),
        (one.discovered, one.handled, one.failed, one.skipped)
    );
    assert_eq!((&two.kinds, &two.areas), (&one.kinds, &one.areas));
    // Files are read side by side, so the examples come in any order.
    let sorted = |issues: &[String]| {
        issues
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(sorted(&second.issues), sorted(&first.issues));
    let second_report = report(&store, &root);
    assert_eq!(second_report.notices, first_report.notices);
    assert_ne!(second_report.scan_id, first_report.scan_id);
}

#[test]
fn a_notice_goes_when_its_cause_is_gone_and_the_others_stay_in_place() {
    let fixture = Fixture::new();
    for name in [".one", ".two", ".three"] {
        settled(&fixture, name, "left out");
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let before = report(&store, &root);
    std::fs::remove_file(fixture.source().join(".two")).unwrap();
    settled(&fixture, ".four", "left out");
    store.scan(&root.id, &Observer::default()).unwrap();
    let after = report(&store, &root);
    assert_eq!(after.total, 3);
    for notice in before.notices.iter().filter(|n| n.path != ".two") {
        assert!(after.notices.contains(notice), "{notice:?}");
    }
    assert_eq!(after.notices.last().unwrap().path, ".four");

    // A scan that ends early has only what it found itself.
    std::fs::rename(fixture.source(), fixture.0.join("elsewhere")).unwrap();
    std::fs::create_dir(fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let failed = report(&store, &root);
    assert_eq!(failed.total, 1);
    assert_eq!(failed.notices[0].kind, NoticeKind::Failed);
}

/// Taking away the right to read a file changes neither its size nor its time.
#[cfg(unix)]
#[test]
fn a_file_that_may_not_be_read_any_more_leaves_the_search() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::new();
    settled(&fixture, "diary.txt", "Diaryneedle.");
    let path = fixture.source().join("diary.txt");
    let allow = |mode| {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!(search(&store, "Diaryneedle").len(), 1);
    allow(0o000);
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!((scanned.progress.failed, scanned.progress.reused), (1, 0));
    assert_eq!(search(&store, "Diaryneedle"), [] as [IndexPassage; 0]);
    allow(0o600);
    let scanned = store.scan(&root.id, &Observer::default()).unwrap();
    assert_eq!((scanned.progress.failed, scanned.progress.reused), (0, 1));
    assert_eq!(search(&store, "Diaryneedle").len(), 1);
}

#[test]
fn a_file_read_again_to_be_sure_is_not_read_every_time() {
    let fixture = Fixture::new();
    settled(&fixture, "a.txt", "Read in the second it was written.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    store
        .connect()
        .unwrap()
        .execute("UPDATE index_files SET observed=modified", [])
        .unwrap();
    let bytes = || {
        let scanned = store.scan(&root.id, &Observer::default()).unwrap();
        assert_eq!(scanned.progress.reused, 1);
        scanned.progress.bytes_read
    };
    assert!(bytes() > 0);
    assert_eq!(bytes(), 0);
}

#[test]
fn the_last_total_is_shown_from_the_start_unless_the_settings_changed() {
    struct Totals(Mutex<Vec<(u64, bool)>>);
    impl ScanObserver for Totals {
        fn cancellation(&self) -> Option<ScanCancellation> {
            None
        }
        fn progress(&self, root: &IndexedRoot) {
            let progress = &root.progress;
            if root.status == IndexStatus::Scanning && progress.visited > 0 {
                self.0
                    .lock()
                    .unwrap()
                    .push((progress.discovered, progress.walk_complete));
            }
        }
    }
    let fixture = Fixture::new();
    for n in 0..300 {
        fixture.write(&format!("{n:03}.txt"), &format!("Page {n}."));
    }
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    // Read again, so that there is something to see on the way.
    let read_again = || {
        store
            .connect()
            .unwrap()
            .execute("UPDATE index_files SET observed=0", [])
            .unwrap();
    };
    read_again();
    let totals = Totals(Mutex::default());
    store.scan(&root.id, &totals).unwrap();
    let totals = totals.0.into_inner().unwrap();
    assert!(
        totals.iter().all(|total| *total == (300, true)),
        "{totals:?}"
    );

    let mut options = root.scan_options;
    options.include_hidden = true;
    store.set_scan_options(&root.id, options).unwrap();
    for n in 0..300 {
        std::fs::remove_file(fixture.source().join(format!("{n:03}.txt"))).unwrap();
    }
    fixture.write(".only", "The only file now.");
    let totals = Totals(Mutex::default());
    let scanned = store.scan(&root.id, &totals).unwrap();
    assert_eq!(scanned.progress.discovered, 1);
    let totals = totals.0.into_inner().unwrap();
    assert!(totals.iter().all(|(total, _)| *total <= 1), "{totals:?}");
}

/// Archives in archives, more than are read.
fn layers() -> Vec<u8> {
    let mut layers = b"The innermost text.".to_vec();
    for name in ["text.txt", "4.zip", "3.zip", "2.zip", "1.zip"] {
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut archive, &layers).unwrap();
        layers = archive.finish().unwrap().into_inner();
    }
    layers
}

/// A document that is over the reading limits is decoded up to them before it fails.
/// Doing that in every scan would keep the computer busy.
#[test]
fn contents_that_could_not_be_decoded_are_tried_again_once_a_day_or_when_they_change() {
    const DAY: u64 = 24 * 60 * 60;
    let fixture = Fixture::new();
    let path = fixture.source().join("layers.zip");
    let write = |bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3 * DAY))
            .unwrap();
    };
    write(&layers());
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let db = store.connect().unwrap();
    let scan = || {
        let progress = store.scan(&root.id, &Observer::default()).unwrap().progress;
        (progress.failed, progress.handled, progress.bytes_read > 0)
    };
    assert_eq!(scan(), (1, 1, true));
    let (saved, said) = (rows(&store), report(&store, &root).notices);
    assert_eq!(said[0].kind, NoticeKind::Failed);
    assert_eq!(scan(), (1, 1, false), "the same contents fail the same way");
    assert_eq!(rows(&store), saved);
    assert_eq!(report(&store, &root).notices, said);

    // A day later, as something else may have been in the way.
    db.execute("UPDATE index_undecoded SET tried=tried-86401", [])
        .unwrap();
    assert_eq!(scan(), (1, 1, true));
    assert_eq!(scan(), (1, 1, false));
    // A larger document budget is another way to read it.
    let mut options = root.scan_options;
    options.documents = sovra_core::file_index::DocumentBudget::Large;
    store.set_scan_options(&root.id, options).unwrap();
    assert_eq!(scan(), (1, 1, true));
    assert_eq!(scan(), (1, 1, false));
    // And so are other contents.
    write(b"Repairedneedle, as plain text.");
    assert_eq!(scan(), (0, 1, true));
    assert_eq!(search(&store, "Repairedneedle").len(), 1);
    assert_eq!(count(&db, "SELECT count(*) FROM index_undecoded"), 0);
}

#[test]
fn an_index_from_version_17_learns_which_files_need_no_second_look() {
    let fixture = Fixture::new();
    settled(&fixture, "plan.txt", "Orchid plan, as it is today.");
    std::fs::write(fixture.source().join("layers.zip"), layers()).unwrap();
    std::fs::File::options()
        .write(true)
        .open(fixture.source().join("layers.zip"))
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3_600))
        .unwrap();
    let db = older(&fixture, 17);
    older_root(&db, "home", fixture.source().to_str().unwrap());
    let folder = Dir::open_ambient_dir(fixture.source(), cap_std::ambient_authority()).unwrap();
    db.execute(
        "UPDATE index_roots SET identity=?1",
        [scan::identity(&folder.dir_metadata().unwrap())],
    )
    .unwrap();
    older_file(&db, "home", "plan.txt", "Tulip plan, as it was.", None);
    drop(db);

    let store = fixture.store();
    let scan = || store.scan("home", &Observer::default()).unwrap().progress;
    let first = scan();
    assert_eq!((first.failed, first.handled), (1, 2));
    let saved = rows(&store);
    let second = scan();
    assert_eq!((second.failed, second.reused, second.bytes_read), (1, 1, 0));
    assert_eq!(rows(&store), saved);
    assert_eq!(search(&store, "Orchid").len(), 1);

    let db = store.connect().unwrap();
    assert_eq!(count(&db, "PRAGMA user_version"), SCHEMA_VERSION);
    assert_eq!(count(&db, "SELECT count(*) FROM index_undecoded"), 1);
    assert_eq!(count(&db, "SELECT count(*) FROM index_mounts"), 0);
    // What the older version had read stays in the history.
    let former = "SELECT count(*) FROM index_versions WHERE id='version:home:plan.txt'";
    assert_eq!(count(&db, former), 1);
}

/// Another program that adds a line to a file whenever the scan is about to read on.
struct Writing(PathBuf);
impl ScanObserver for Writing {
    fn cancellation(&self) -> Option<ScanCancellation> {
        use std::io::Write as _;
        let mut file = std::fs::File::options().append(true).open(&self.0).unwrap();
        writeln!(file, "One more line.").unwrap();
        None
    }
    fn progress(&self, _: &IndexedRoot) {}
}

/// Another program that changes the beginning of a file whenever the scan is about to
/// read on.
struct Rewriting(PathBuf, AtomicU64);
impl ScanObserver for Rewriting {
    fn cancellation(&self) -> Option<ScanCancellation> {
        use std::io::Write as _;
        let turn = self.1.fetch_add(1, Ordering::Relaxed);
        let mut file = std::fs::File::options().write(true).open(&self.0).unwrap();
        write!(file, "{turn:06}").unwrap();
        None
    }
    fn progress(&self, _: &IndexedRoot) {}
}

/// Its text would leave the search, and all that was found out about it with it, only to
/// be worked out from the beginning at the next look.
#[test]
fn a_file_that_changes_while_it_is_read_keeps_its_last_reading() {
    // One for the readers, and one so large that it is read in blocks.
    for text in [
        "Orchid diary.\n".to_owned(),
        "Orchid log line.\n".repeat(120_000),
    ] {
        let fixture = Fixture::new();
        settled(&fixture, "app.log", &text);
        let store = fixture.store();
        let root = store.add_root(&fixture.source()).unwrap();
        store.scan(&root.id, &Observer::default()).unwrap();
        let db = store.connect().unwrap();
        let state = || {
            count(&db, "SELECT n FROM index_semantic_changes")
                + count(&db, "SELECT revision FROM index_auto_state")
        };
        let (before, found) = (state(), search(&store, "Orchid"));
        assert_ne!(found, [] as [IndexPassage; 0]);

        fixture.write("app.log", &format!("{text}Tulip ending.\n"));
        let writer = Rewriting(fixture.source().join("app.log"), 0.into());
        let busy = store.scan(&root.id, &writer).unwrap();
        assert_eq!((busy.progress.failed, busy.progress.reused), (0, 1));
        assert_eq!((busy.progress.handled, busy.progress.removed), (1, 0));
        assert_eq!(search(&store, "Orchid"), found);
        assert_eq!(state(), before, "nothing is to be worked out again");
        let said = report(&store, &root).notices;
        assert_eq!((said.len(), said[0].kind), (1, NoticeKind::Partial));

        // Left alone, it is read as it is now.
        let quiet = store.scan(&root.id, &Observer::default()).unwrap();
        assert_eq!((quiet.progress.failed, quiet.progress.indexed), (0, 1));
        assert_eq!(search(&store, "Tulip").len(), 1);
        assert_eq!(report(&store, &root).total, 0);
    }
}

/// A log is written while it is read, every time. Reading it must not wait for a quiet
/// moment that never comes: what was there at the beginning is read, the rest later.
#[test]
fn a_large_log_that_only_grows_is_read_up_to_where_it_was() {
    let fixture = Fixture::new();
    let text = "Orchid log line.\n".repeat(120_000);
    settled(&fixture, "app.log", &text);
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let writer = Writing(fixture.source().join("app.log"));

    // For the first time, and again when there is a last reading.
    for (word, line) in [("Orchid", ""), ("Tulip", "Tulip line.\n")] {
        fixture.write("app.log", &format!("{text}{line}"));
        let busy = store.scan(&root.id, &writer).unwrap().progress;
        assert_eq!((busy.indexed, busy.reused, busy.failed), (1, 0, 0));
        assert_ne!(search(&store, word), [] as [IndexPassage; 0]);
        assert_eq!(report(&store, &root).total, 0, "nothing is wrong with it");
    }

    // What was added meanwhile is not taken for read.
    let quiet = store.scan(&root.id, &Observer::default()).unwrap().progress;
    assert_eq!((quiet.indexed, quiet.reused), (1, 0));
    assert_ne!(search(&store, "\"One more line\""), [] as [IndexPassage; 0]);
}

/// There is nothing to keep of a file that was never read.
#[test]
fn a_new_file_that_changes_while_it_is_read_is_reported() {
    let fixture = Fixture::new();
    settled(&fixture, "new.log", "Orchid diary.\n");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    let busy = store
        .scan(&root.id, &Writing(fixture.source().join("new.log")))
        .unwrap();
    assert_eq!((busy.progress.failed, busy.progress.reused), (1, 0));
    assert_eq!(report(&store, &root).notices[0].kind, NoticeKind::Failed);
}

/// A look that nobody asked for, after a change was noticed.
struct Unattended;
impl ScanObserver for Unattended {
    fn cancellation(&self) -> Option<ScanCancellation> {
        None
    }
    fn progress(&self, _: &IndexedRoot) {}
    fn unattended(&self) -> bool {
        true
    }
}

/// One line more in a log must not cost the whole log every half minute.
#[test]
fn a_large_file_that_keeps_changing_is_not_read_at_every_look() {
    const MINUTE: Duration = Duration::from_secs(60);
    let fixture = Fixture::new();
    let mut log = "Orchid log line.\n".repeat(120_000);
    let minutes = log.len() as u64 * 60_000 / (1024 * 1024);
    settled(&fixture, "app.log", &log);
    settled(&fixture, "note.txt", "Rose note.");
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    let mut change = |line: &str| {
        log.push_str(line);
        fixture.write("app.log", &log);
    };
    let look = || store.scan(&root.id, &Unattended).unwrap().progress;

    // Read as soon as the first change is noticed, and then left alone for a while.
    change("Tulip line.\n");
    let first = look();
    assert_eq!((first.indexed, first.look_again_ms), (1, None));
    assert_eq!(search(&store, "Tulip").len(), 1);
    change("Lily line.\n");
    fixture.write("note.txt", "Violet note.");
    let second = look();
    assert_eq!((second.indexed, second.reused, second.failed), (1, 1, 0));
    assert!(second.bytes_read < 100, "{} bytes", second.bytes_read);
    assert_eq!(search(&store, "Violet").len(), 1, "small files do not wait");
    assert_eq!(search(&store, "Tulip").len(), 1, "its last reading stays");
    assert_eq!(search(&store, "Lily"), [] as [IndexPassage; 0]);
    // The folder is looked at again when the file may be read, changed or not.
    let wait = second.look_again_ms.unwrap();
    assert!((minutes - 60_000..=minutes).contains(&wait), "{wait}");
    assert_eq!(store.list().unwrap()[0].progress.look_again_ms, Some(wait));
    store.readings.age(3 * MINUTE);
    let later = look();
    assert_eq!((later.indexed, later.look_again_ms), (1, None));
    assert_eq!(search(&store, "Lily").len(), 1);

    // Somebody who presses Refresh does not wait.
    change("Daisy line.\n");
    assert_eq!(look().indexed, 0);
    let asked = store.scan(&root.id, &Observer::default()).unwrap().progress;
    assert_eq!((asked.indexed, asked.look_again_ms), (1, None));
    assert_eq!(search(&store, "Daisy").len(), 1);
}

/// Some files are changed all over while they are read. Resting as long after that as
/// after a reading that succeeded could keep their old text for hours.
#[test]
fn a_large_file_that_could_not_be_read_is_tried_again_soon() {
    const MINUTE: Duration = Duration::from_secs(60);
    let fixture = Fixture::new();
    // It rests about four minutes after it was read.
    let log = "Orchid log line.\n".repeat(250_000);
    settled(&fixture, "app.log", &log);
    let store = fixture.store();
    let root = store.add_root(&fixture.source()).unwrap();
    store.scan(&root.id, &Observer::default()).unwrap();
    fixture.write("app.log", &format!("{log}Tulip line.\n"));
    let writer = Rewriting(fixture.source().join("app.log"), 0.into());
    let busy = store.scan(&root.id, &writer).unwrap();
    assert_eq!((busy.progress.failed, busy.progress.reused), (0, 1));

    let look = || store.scan(&root.id, &Unattended).unwrap().progress;
    let soon = look();
    assert_eq!(
        soon.indexed, 0,
        "not at once: every try reads the whole file"
    );
    store.readings.age(MINUTE);
    assert_eq!(look().indexed, 1);
    assert_eq!(search(&store, "Tulip").len(), 1);
}

/// A program that writes in blocks: its log may end in the middle of a letter each time
/// somebody looks. It begins to write when the scan is about to read on for the nth time.
struct InBlocks {
    log: PathBuf,
    more: Vec<u8>,
    first: u64,
    asked: AtomicU64,
}
impl ScanObserver for InBlocks {
    fn cancellation(&self) -> Option<ScanCancellation> {
        use std::io::Write as _;
        if self.asked.fetch_add(1, Ordering::Relaxed) >= self.first {
            let mut file = std::fs::File::options()
                .append(true)
                .open(&self.log)
                .unwrap();
            file.write_all(&self.more).unwrap();
        }
        None
    }
    fn progress(&self, _: &IndexedRoot) {}
}

/// A line of a log, what comes before the first one, where the log is cut inside the
/// line, a word in it, and whether it can be read while it grows.
struct Cut {
    line: Vec<u8>,
    start: Vec<u8>,
    at: usize,
    word: &'static str,
    at_once: bool,
}

fn cut_logs() -> Vec<Cut> {
    const LINE: &str = "Größe der Blüte 🌺 gemessen.\n";
    const JAPANESE: &str = "花の大きさを測る。\n";
    let utf8 = |at| Cut {
        line: LINE.into(),
        start: vec![],
        at,
        word: "Blüte",
        at_once: true,
    };
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let utf16 = |at| Cut {
        line: wide(LINE),
        start: vec![0xff, 0xfe],
        at,
        word: "Blüte",
        at_once: true,
    };
    let picture = LINE.find('🌺').unwrap();
    vec![
        // Between the two bytes of a letter, and after three of the four of a picture.
        utf8(LINE.find('ö').unwrap() + 1),
        utf8(picture + 3),
        // Between the halves of a letter, and between the two parts of a picture.
        utf16(5),
        utf16(wide(&LINE[..picture]).len() + 2),
        // Which old encoding it is, is guessed: this one may have to be tried again.
        Cut {
            line: encoding_rs::SHIFT_JIS.encode(JAPANESE).0.into_owned(),
            start: vec![],
            at: 1,
            word: "花の大きさを測る",
            at_once: false,
        },
    ]
}

/// Half a letter at the end is no reason to take the whole log for text in an old
/// encoding: its words would be saved as gibberish.
#[test]
fn a_growing_log_that_ends_in_half_a_letter_keeps_its_words() {
    for (n, cut) in cut_logs().into_iter().enumerate() {
        // From the beginning, after the first time through the log, after the second, and
        // not at all.
        for first in [0, 36, 71, 1_000] {
            if first == 1_000 && !cut.at_once {
                continue;
            }
            let fixture = Fixture::new();
            let log = fixture.source().join("app.log");
            let (begun, ended) = cut.line.split_at(cut.at);
            let mut text = cut.start.clone();
            text.extend(cut.line.repeat(2_200_000 / cut.line.len()));
            text.extend(begun);
            std::fs::write(&log, &text).unwrap();
            let store = fixture.store();
            let root = store.add_root(&fixture.source()).unwrap();
            let writer = InBlocks {
                log: log.clone(),
                more: [ended, begun].concat(),
                first,
                asked: 0.into(),
            };
            let busy = store.scan(&root.id, &writer).unwrap().progress;

            let asked = writer.asked.load(Ordering::Relaxed);
            let case = format!("log {n}, from {first} of {asked}: {busy:?}");
            let db = store.connect().unwrap();
            let bodies: Vec<String> = db
                .prepare("SELECT body FROM index_chunks")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert!(bodies.iter().all(|body| body.contains(cut.word)), "{case}");
            if cut.at_once {
                assert_eq!((busy.indexed, busy.failed), (1, 0), "{case}");
                assert_ne!(bodies, [] as [String; 0], "{case}");
            }
            if first != 0 {
                continue;
            }
            // When the program is done, all of it is read.
            let mut whole = std::fs::read(&log).unwrap();
            whole.extend(ended);
            std::fs::write(&log, whole).unwrap();
            let quiet = store.scan(&root.id, &Observer::default()).unwrap().progress;
            assert_eq!((quiet.indexed, quiet.failed), (1, 0), "{case}");
            assert_ne!(search(&store, cut.word), [] as [IndexPassage; 0], "{case}");
        }
    }
}

/// A log that is emptied and begun again just as Sovra opens it.
#[test]
fn a_large_file_that_is_emptied_as_it_is_opened_keeps_its_last_reading() {
    struct Emptying(PathBuf, AtomicU64, u64);
    impl ScanObserver for Emptying {
        fn cancellation(&self) -> Option<ScanCancellation> {
            if self.1.fetch_add(1, Ordering::Relaxed) == self.2 {
                std::fs::write(&self.0, "Begun again.\n").unwrap();
            }
            None
        }
        fn progress(&self, _: &IndexedRoot) {}
    }
    for first in 7..12 {
        let fixture = Fixture::new();
        let text = "Orchid log line.\n".repeat(120_000);
        settled(&fixture, "app.log", &text);
        let store = fixture.store();
        let root = store.add_root(&fixture.source()).unwrap();
        store.scan(&root.id, &Observer::default()).unwrap();
        fixture.write("app.log", &format!("{text}Tulip line.\n"));
        let writer = Emptying(fixture.source().join("app.log"), 0.into(), first);
        let busy = store.scan(&root.id, &writer).unwrap().progress;
        assert_eq!(busy.failed, 0, "from {first}: {busy:?}");
        let found = search(&store, "Orchid").len() + search(&store, "Begun").len();
        assert_ne!(found, 0, "from {first}: {busy:?}");
    }
}

/// A scan that ended early has not read what it was about to read.
#[test]
fn a_large_file_does_not_rest_after_a_scan_that_was_stopped() {
    struct Stopping(AtomicU64, ScanCancellation);
    impl ScanObserver for Stopping {
        fn cancellation(&self) -> Option<ScanCancellation> {
            (self.0.fetch_add(1, Ordering::Relaxed) > 12).then_some(self.1)
        }
        fn progress(&self, _: &IndexedRoot) {}
    }
    for reason in [ScanCancellation::Requested, ScanCancellation::Interrupted] {
        let fixture = Fixture::new();
        let text = "Orchid log line.\n".repeat(120_000);
        settled(&fixture, "app.log", &text);
        let store = fixture.store();
        let root = store.add_root(&fixture.source()).unwrap();
        store.scan(&root.id, &Observer::default()).unwrap();
        fixture.write("app.log", &format!("{text}Tulip line.\n"));
        let stopped = store.scan(&root.id, &Stopping(0.into(), reason)).unwrap();
        assert_eq!(stopped.progress.indexed, 0);
        assert_ne!(search(&store, "Orchid"), [] as [IndexPassage; 0]);

        let next = store.scan(&root.id, &Unattended).unwrap().progress;
        assert_eq!((next.indexed, next.look_again_ms), (1, None));
        assert_eq!(search(&store, "Tulip").len(), 1);
    }
}
