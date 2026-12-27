//! How long the file actions take. Not run with the others: it says numbers
//! instead of yes or no, and wants a quiet computer and a real disk.
//!
//! `SOVRA_TIMINGS_DIR=/somewhere/on/a/disk cargo nextest run -p sovra-files
//! --run-ignored only --no-capture workflow_files::tests::timings`

use std::time::{Duration, Instant};

use sovra_core::workflows::BuiltinAction;

use super::*;

/// A scratch place on the disk `SOVRA_TIMINGS_DIR` names, with a home folder
/// of its own, so the folders that are closed in one are looked for as they
/// are for a person.
fn desk() -> Desk {
    let scratch = std::env::var_os("SOVRA_TIMINGS_DIR").map_or_else(
        || tempfile::tempdir().expect("a scratch folder"),
        |place| tempfile::tempdir_in(place).expect("a scratch folder"),
    );
    let root = fs::canonicalize(scratch.path()).expect("the scratch folder is there");
    let home = root.join("home");
    for below in [
        ".ssh",
        ".config/autostart",
        ".gnupg",
        ".local/share/keyrings",
    ] {
        fs::create_dir_all(home.join(below)).expect("made");
    }
    let files = LocalWorkflowFiles::new(
        root.join("sovra-records"),
        vec![root.join("Sovra")],
        Some(home),
        now(),
    );
    Desk {
        _scratch: scratch,
        root,
        files,
    }
}

/// The quickest and the middle one. On a busy computer the quickest says more
/// about the work itself.
fn milliseconds(mut times: Vec<Duration>) -> String {
    times.sort();
    let of = |time: Duration| time.as_secs_f64() * 1_000.0;
    format!(
        "{:>10.3} ms at best {:>10.3} ms in the middle",
        of(times[0]),
        of(times[times.len() / 2])
    )
}

fn timed<T>(what: &str, times: usize, mut work: impl FnMut(usize) -> T) {
    let taken = (0..times)
        .map(|index| {
            let began = Instant::now();
            let done = work(index);
            let took = began.elapsed();
            drop(done);
            took
        })
        .collect();
    println!("{what:<44} {}", milliseconds(taken));
}

#[test]
#[ignore = "says how long things take on this computer"]
fn how_long_the_file_actions_take() {
    let desk = desk();
    let numbered = |index: usize| u8::try_from(index % 250).expect("small");
    let place = desk.folder("home/Documents/Invoices");
    timed("open one folder", 200, |_| {
        desk.files
            .open_folder(&place)
            .map_err(|_| ())
            .expect("open")
    });
    for count in [10, 1_000, 50_000] {
        let name = format!("home/Documents/{count}");
        let folder = desk.folder(&name);
        for number in 0..count {
            desk.write(&name, &format!("invoice-{number:05}.pdf"), b"x");
        }
        timed(&format!("list {count} files"), 11, |index| {
            happened(desk.run(&call(
                BuiltinAction::FilesList,
                numbered(index),
                &[("folder", text(&folder))],
            )))
        });
    }
    desk.write(
        "home/Documents",
        "note.txt",
        &b"A line of a note.\n".repeat(500),
    );
    let documents = desk.folder("home/Documents");
    timed("read a text file of 9 KB", 200, |index| {
        happened(desk.run(&call(
            BuiltinAction::FilesReadText,
            numbered(index),
            &[("file", text("note.txt")), ("folder", text(&documents))],
        )))
    });
    desk.folder("home/Documents/Paid");
    let mut number = 0_u32;
    let mut fresh = |mut made: ActionCall| {
        number += 1;
        let mut key = [0_u8; 32];
        key[..4].copy_from_slice(&number.to_le_bytes());
        made.key = RepeatKey(ContentHash(key));
        made
    };
    timed("copy a file of 9 KB", 50, |index| {
        let name = format!("copy-{index}.txt");
        happened(desk.run(&fresh(copy_call(
            &desk,
            1,
            "note.txt",
            "home/Documents",
            "home/Documents/Paid",
            &name,
        ))))
    });
    timed("move a file of 9 KB", 50, |index| {
        let name = format!("copy-{index}.txt");
        happened(desk.run(&fresh(move_call(
            &desk,
            1,
            &name,
            "home/Documents/Paid",
            "home/Documents/Invoices",
        ))))
    });
    let began = Instant::now();
    for index in 0..1_000 {
        happened(desk.run(&fresh(move_call(
            &desk,
            1,
            &format!("invoice-{index:05}.pdf"),
            "home/Documents/1000",
            "home/Documents/Paid",
        ))));
    }
    println!(
        "{:<44} {:>10.0} ms",
        "move 1,000 files, one after another",
        began.elapsed().as_secs_f64() * 1_000.0
    );
}

#[test]
#[ignore = "writes 3 GB and says how long it takes on this computer"]
fn how_long_a_file_of_one_gigabyte_takes() {
    use std::io::Write as _;
    let desk = desk();
    desk.folder("home/Documents/Paid");
    let part: Vec<u8> = (0..1_048_576_u32).map(|at| at.to_le_bytes()[0]).collect();
    let mut big =
        fs::File::create(desk.path("home/Documents").join("film.mov")).expect("a new file");
    for _ in 0..1_024 {
        big.write_all(&part).expect("room for it");
    }
    big.sync_all().expect("on the disk");
    drop(big);
    timed("read 1 GB and nothing else", 1, |_| {
        let mut file = fs::File::open(desk.path("home/Documents").join("film.mov")).expect("there");
        std::io::copy(&mut file, &mut std::io::sink()).expect("read")
    });
    timed("copy a file of 1 GB", 1, |_| {
        happened(desk.run(&copy_call(
            &desk,
            1,
            "film.mov",
            "home/Documents",
            "home/Documents/Paid",
            "film.mov",
        )))
    });
    fs::remove_file(desk.path("home/Documents").join("film.mov")).expect("it was there");
    timed("move a file of 1 GB on one disk", 1, |_| {
        happened(desk.run(&move_call(
            &desk,
            2,
            "film.mov",
            "home/Documents/Paid",
            "home/Documents",
        )))
    });
}
