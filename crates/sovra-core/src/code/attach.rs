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

/// Why a typed message cannot go to the session's helper with what is attached,
/// if it cannot. Sovra passes pictures and files only to its own helper so far;
/// another program (`engine` is its id) would get the words alone, so the message
/// is refused before it is sent and the person keeps it, with its attachments.
/// The box asks this before sending and the runtime asks it again on arrival.
pub fn engine_refusal(engine: Option<&str>, items: &[AttachedItem]) -> Option<String> {
    let helper = super::engine::engine(engine?)?.name;
    let pictures = items.iter().filter(|item| item.picture).count();
    let files = items.len() - pictures;
    let (what, take_off) = match (pictures, files) {
        (0, 0) => return None,
        (1, 0) => ("a picture", "the picture"),
        (_, 0) => ("pictures", "the pictures"),
        (0, 1) => ("a file", "the file"),
        (0, _) => ("files", "the files"),
        (_, _) => ("pictures or files", "them"),
    };
    Some(format!(
        "{helper} can't be sent {what} from Sovra yet, so your message was not sent. Take {take_off} off and send again, or use a session whose helper is Sovra."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, name: &str, picture: bool) -> AttachedItem {
        AttachedItem {
            id,
            name: name.into(),
            picture,
            bytes: 4,
        }
    }

    #[test]
    fn another_helper_is_not_sent_a_message_whose_attachments_it_would_lose() {
        let picture = [item(1, "shot.png", true)];
        // Sovra's own helper takes them; so does any helper with nothing attached.
        assert_eq!(engine_refusal(None, &picture), None);
        assert_eq!(engine_refusal(Some("claude"), &[]), None);
        // An id Sovra does not know runs on Sovra's own helper.
        assert_eq!(engine_refusal(Some("nobody"), &picture), None);
        assert_eq!(
            engine_refusal(Some("claude"), &picture).as_deref(),
            Some(
                "Claude can't be sent a picture from Sovra yet, so your message was not sent. Take the picture off and send again, or use a session whose helper is Sovra."
            )
        );
        let both = [item(1, "shot.png", true), item(2, "notes.txt", false)];
        assert!(engine_refusal(Some("codex"), &both).is_some_and(|said| {
            said.starts_with("Codex can't be sent pictures or files")
                && said.contains("Take them off")
        }));
        assert!(
            engine_refusal(Some("grok"), &both[1..])
                .is_some_and(|said| said.contains("a file") && said.contains("Take the file off"))
        );
    }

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
