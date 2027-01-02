use super::*;

/// A made-up key, in two parts so that no credential check takes this file for a leak.
fn fake_key() -> String {
    format!("{}{}", "AKIA", "MADEUPKEY0000000")
}

fn line(key: &str) -> String {
    format!("const key = \"{key}\";\n")
}

#[test]
fn a_key_in_an_ordinary_file_is_found_and_plain_text_is_not() {
    assert!(holds_secret(line(&fake_key()).as_bytes()));
    assert!(!holds_secret(b"const greeting = \"hello\";\n"));
    assert!(!holds_secret(b""));
}

#[test]
fn a_file_that_is_not_text_is_not_read_as_text() {
    let mut picture = vec![0x89, b'P', b'N', b'G', 0, 0];
    picture.extend(line(&fake_key()).as_bytes());
    assert!(looks_binary(&picture));
    assert!(!holds_secret(&picture));
    // Letters that are not valid text do not hide what follows them.
    let mut old_letters = vec![0xE9, 0xE8, b'\n'];
    old_letters.extend(line(&fake_key()).as_bytes());
    assert!(holds_secret(&old_letters));
}

#[test]
fn text_from_windows_programs_is_read_too() {
    for (mark, big) in [([0xFF, 0xFE], false), ([0xFE, 0xFF], true)] {
        let mut wide = mark.to_vec();
        for unit in line(&fake_key()).encode_utf16() {
            wide.extend(if big {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            });
        }
        assert!(!looks_binary(&wide));
        assert!(holds_secret(&wide), "big end first: {big}");
    }
}

#[test]
fn only_the_start_of_a_very_large_file_is_checked() {
    let mut early = line(&fake_key()).into_bytes();
    early.resize(READ_LIMIT + 10, b' ');
    assert!(holds_secret(&early));
    let mut late = vec![b' '; READ_LIMIT];
    late.extend(line(&fake_key()).as_bytes());
    assert!(!holds_secret(&late), "the guide says that this is not seen");
}

#[test]
fn a_later_change_is_asked_about_only_for_a_password_it_adds() {
    let other = format!("{}{}", "AKIA", "ANOTHERFAKE00000");
    let saved = line(&fake_key());
    let changed = format!("// a new line\n{saved}");
    assert!(adds_secret(None, saved.as_bytes()), "a new file");
    assert!(!adds_secret(Some(saved.as_bytes()), changed.as_bytes()));
    assert!(adds_secret(
        Some(saved.as_bytes()),
        format!("{saved}{}", line(&other)).as_bytes()
    ));
    assert!(!adds_secret(Some(saved.as_bytes()), b"clean now\n"));
}

#[test]
fn the_line_that_leaves_a_file_out_names_that_file_only() {
    assert_eq!(leave_out_line("config.js"), "/config.js");
    assert_eq!(leave_out_line("src/a b.ts"), "/src/a b.ts");
    assert_eq!(leave_out_line("#notes"), "/#notes");
    assert_eq!(leave_out_line("!odd"), "/!odd");
    assert_eq!(
        leave_out_line("pages/[id]*?.ts"),
        "/pages/\\[id\\]\\*\\?.ts"
    );
    assert_eq!(leave_out_line("back\\slash"), "/back\\\\slash");
    assert_eq!(leave_out_line("ends with "), "/ends with\\ ");
    assert_eq!(leave_out_line("two\nlines"), "/two?lines");
    assert_eq!(leave_out_line("caf\u{FFFD}.txt"), "/caf*.txt");
}

#[test]
fn what_is_left_out_is_said_in_plain_words() {
    assert_eq!(left_out_note(0), None);
    let said = [
        left_out_note(1).unwrap(),
        left_out_note(3).unwrap(),
        ASKED_AGAIN.to_owned(),
    ];
    assert!(said[1].contains("These 3 hold"));
    for words in said {
        let lower = words.to_lowercase();
        for jargon in ["commit", "git", "repositor", "worktree", "branch", "agent"] {
            assert!(!lower.contains(jargon), "{jargon} in: {words}");
        }
        assert!(words.ends_with('.'));
    }
}
