//! What a shared file is called when it is saved on this computer, and how the
//! person is told where it went. Saving never replaces a file that is already there.

/// Longest file name, in bytes, that the disks in everyday use all accept.
const MAX_FILE_NAME_BYTES: usize = 255;
/// Longest ending (`.numbers`) still read as the kind of file it is.
const MAX_ENDING_BYTES: usize = 20;

/// Where a shared file was saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedFile {
    /// The name it was given on this computer.
    pub file_name: String,
    /// The name of the folder it is in, such as `Downloads`.
    pub folder: String,
    /// The name it was shared under, when a file here already had that name.
    pub taken: Option<String>,
}

impl SavedFile {
    /// Where the file is, as one or two sentences for the person who saved it.
    pub fn sentence(&self) -> String {
        let Self {
            file_name, folder, ..
        } = self;
        let saved = if folder.is_empty() {
            format!("Saved as “{file_name}”.")
        } else {
            format!("Saved in {folder} as “{file_name}”.")
        };
        match &self.taken {
            Some(name) => {
                format!("{saved} You already had a file called “{name}”, and it was not changed.")
            }
            None => saved,
        }
    }
}

/// The name for copy number `copy` of `name`: `Quote.pdf`, then `Quote (2).pdf`.
/// The ending is kept, and the rest is shortened when a disk would refuse its length.
pub fn numbered_file_name(name: &str, copy: u32) -> String {
    let (stem, ending) = split_ending(name);
    let number = if copy > 1 {
        format!(" ({copy})")
    } else {
        String::new()
    };
    let room = MAX_FILE_NAME_BYTES.saturating_sub(ending.len() + number.len());
    let stem = if stem.len() > room {
        stem[..stem.floor_char_boundary(room)].trim_end()
    } else {
        stem
    };
    format!("{stem}{number}{ending}")
}

/// Splits `backup.tar.gz` into `backup` and `.tar.gz`. A name that only starts with
/// a dot has no ending, and neither has one like `Letter to Mr. Smith`.
fn split_ending(name: &str) -> (&str, &str) {
    let Some(dot) = name.rfind('.').filter(|dot| *dot > 0) else {
        return (name, "");
    };
    let (stem, ending) = name.split_at(dot);
    if ending.len() < 2 || ending.len() > MAX_ENDING_BYTES || ending.contains(char::is_whitespace) {
        return (name, "");
    }
    let inner = stem.len().saturating_sub(4);
    if inner > 0
        && stem
            .get(inner..)
            .is_some_and(|end| end.eq_ignore_ascii_case(".tar"))
    {
        return name.split_at(inner);
    }
    (stem, ending)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_keeps_the_ending() {
        for (name, second) in [
            ("Quote.pdf", "Quote (2).pdf"),
            ("backup.tar.gz", "backup (2).tar.gz"),
            ("Backup.TAR.xz", "Backup (2).TAR.xz"),
            ("README", "README (2)"),
            (".profile", ".profile (2)"),
            (".tar.gz", ".tar (2).gz"),
            ("Letter to Mr. Smith", "Letter to Mr. Smith (2)"),
            ("v1.2 notes.txt", "v1.2 notes (2).txt"),
            ("Quote (2).pdf", "Quote (2) (2).pdf"),
            ("ends with a dot.", "ends with a dot. (2)"),
        ] {
            assert_eq!(numbered_file_name(name, 1), name);
            assert_eq!(numbered_file_name(name, 2), second);
        }
        assert_eq!(numbered_file_name("Quote.pdf", 17), "Quote (17).pdf");
    }

    #[test]
    fn a_long_name_is_shortened_before_its_number_and_ending() {
        for name in [
            format!("{}.pdf", "a".repeat(400)),
            // Four bytes a letter: 200 letters are allowed in a group, and 800 bytes
            // are not allowed on a disk.
            format!("{}.tar.gz", "𝄞".repeat(193)),
            "é".repeat(200),
        ] {
            for copy in [1, 2, 10_000] {
                let named = numbered_file_name(&name, copy);
                assert!(named.len() <= MAX_FILE_NAME_BYTES, "{} bytes", named.len());
                assert!(named.len() > MAX_FILE_NAME_BYTES - 8, "cut too short");
                assert!(named.ends_with(split_ending(&name).1));
                assert_eq!(named.contains(&format!(" ({copy})")), copy > 1);
            }
        }
    }

    #[test]
    fn the_person_is_told_the_final_name_and_what_was_kept() {
        let mut saved = SavedFile {
            file_name: "Quote.pdf".into(),
            folder: "Downloads".into(),
            taken: None,
        };
        assert_eq!(saved.sentence(), "Saved in Downloads as “Quote.pdf”.");
        saved.file_name = "Quote (2).pdf".into();
        saved.taken = Some("Quote.pdf".into());
        assert_eq!(
            saved.sentence(),
            "Saved in Downloads as “Quote (2).pdf”. You already had a file called \
             “Quote.pdf”, and it was not changed."
        );
    }
}
