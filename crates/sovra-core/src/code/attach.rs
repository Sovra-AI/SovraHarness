//! Pictures and files attached to the next Code request: pasted into the box or
//! chosen with **Attach**, as `OpenCode`'s prompt box takes images and files.
//! Pictures go to a model that can see them as images; text files go as
//! `OpenCode`'s `Attached file:` blocks. The runtime reads the files; the limits
//! and wording are here.

use serde::{Deserialize, Serialize};

/// Most items one request carries.
pub const MAX_ATTACHMENTS: usize = 6;
/// Largest picture, so a request (and the saved conversation) stays small.
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
/// Largest text file attached whole.
pub const MAX_TEXT_FILE_BYTES: usize = 256 * 1024;

/// Something to attach, as the box hands it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeAttachment {
    /// A picture pasted into the box.
    Image {
        name: String,
        mime_type: String,
        data: Vec<u8>,
    },
    /// A file chosen with Attach, or pasted from the file manager.
    File { path: String },
}

/// One attached item as the box lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachedItem {
    pub id: u64,
    pub name: String,
    pub picture: bool,
    pub bytes: usize,
}

/// The picture type of a file name, for the pictures models take.
pub fn image_mime(name: &str) -> Option<&'static str> {
    let extension = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    })
}

/// The file name a pasted picture is shown under: `Pasted picture 2.png`.
pub fn pasted_name(number: usize, mime_type: &str) -> String {
    let extension = match mime_type {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "png",
    };
    format!("Pasted picture {number}.{extension}")
}

/// Checks one more item fits: the count and its size.
pub fn check(already: usize, picture: bool, bytes: usize, name: &str) -> Result<(), String> {
    if already >= MAX_ATTACHMENTS {
        return Err(format!(
            "A request can carry {MAX_ATTACHMENTS} attachments. Send this one first, or remove one."
        ));
    }
    let limit = if picture {
        MAX_IMAGE_BYTES
    } else {
        MAX_TEXT_FILE_BYTES
    };
    if bytes > limit {
        return Err(format!(
            "{name} is too big to attach ({} KB; the most is {} KB).",
            bytes.div_ceil(1024),
            limit / 1024
        ));
    }
    Ok(())
}

/// The line the conversation shows under a request with attachments.
pub fn shown_line(names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| format!("Attached: {}", names.join(", ")))
}

/// What a model that can't see pictures is told instead of them.
pub fn unseen_pictures(names: &[String]) -> String {
    format!(
        "The developer attached {} ({}), but the current model can't see pictures. Ask what {} or suggest a model that can see pictures.",
        if names.len() == 1 {
            "a picture"
        } else {
            "pictures"
        },
        names.join(", "),
        if names.len() == 1 {
            "it shows"
        } else {
            "they show"
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_known_by_extension() {
        assert_eq!(image_mime("shot.PNG"), Some("image/png"));
        assert_eq!(image_mime("a.jpeg"), Some("image/jpeg"));
        assert_eq!(image_mime("notes.txt"), None);
        assert_eq!(image_mime("README"), None);
        assert_eq!(pasted_name(2, "image/jpeg"), "Pasted picture 2.jpg");
    }

    #[test]
    fn limits_say_what_to_do() {
        assert!(check(0, true, MAX_IMAGE_BYTES, "a.png").is_ok());
        assert!(check(0, true, MAX_IMAGE_BYTES + 1, "a.png").is_err_and(|e| e.contains("too big")));
        assert!(check(0, false, MAX_TEXT_FILE_BYTES + 1, "a.txt").is_err());
        assert!(check(MAX_ATTACHMENTS, false, 1, "a.txt").is_err_and(|e| e.contains("Send")));
        assert_eq!(shown_line(&[]), None);
        assert_eq!(
            shown_line(&["a.png".into(), "b.txt".into()]).as_deref(),
            Some("Attached: a.png, b.txt")
        );
        assert!(unseen_pictures(&["a.png".into()]).contains("a picture (a.png)"));
    }
}
