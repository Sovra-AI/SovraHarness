//! What a phone's look at the window commits it to before it may press anything.

use std::hash::{Hash as _, Hasher as _};

use serde_json::Value;

use crate::development::is_reading_role;

/// The revision of one observation: which elements exist, what the controls are
/// called, whether each is available and the state it is in, and where the keyboard is.
///
/// Text that is still being written (a reply, command output, a status line) and the
/// movement it causes are not part of it: neither where an element is, nor whether it
/// has scrolled out of the window, nor the order elements are reported in. A press is
/// found by its target when it is delivered, so it lands on the control wherever that
/// now is, and a target that is hidden or unavailable by then is refused there. A
/// helper that is writing must not make Stop, Allow or the message box unusable from a
/// phone. An element appearing or going away, a control changing its name or state or
/// becoming unavailable, or the keyboard moving, all change the revision.
pub fn observation_revision(snapshot: &Value, focus: &str) -> String {
    let elements = snapshot["elements"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let mut facts: Vec<_> = elements
        .iter()
        .map(|element| {
            let role = element["role"].as_str();
            // A role-less element is text on the page; with the reading roles its
            // words are content, not the name of something to press.
            let name = (role.is_some() && !is_reading_role(role))
                .then(|| element["label"].as_str())
                .flatten();
            (
                element["target"].as_str(),
                role,
                name,
                ["disabled", "checked", "selected", "expanded"]
                    .map(|state| element[state].as_bool()),
            )
        })
        .collect();
    // What is on screen is reported first, so scrolling reorders the report.
    facts.sort_unstable();
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    snapshot["chat_session"].as_str().hash(&mut hash);
    if let Some(project) = snapshot["chat_project"].as_str() {
        project.hash(&mut hash);
    }
    facts.hash(&mut hash);
    focus.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn element(target: &str, role: Option<&str>, label: &str, y: f32) -> Value {
        json!({
            "target": target, "role": role, "label": label, "visible": true,
            "disabled": null, "checked": null, "selected": null, "expanded": null,
            "bounds": {"x": 0.0, "y": y, "width": 100.0, "height": 20.0},
        })
    }

    fn view(elements: &[Value]) -> Value {
        json!({"elements": elements, "total": 0, "truncated": false})
    }

    #[test]
    fn a_reply_being_written_does_not_make_stop_stale() {
        let before = view(&[
            element("reply", Some("Article"), "Writing the fi", 10.0),
            element("status", Some("Status"), "Thinking… · 3s", 40.0),
            element("clock", Some("Timer"), "3s", 40.0),
            element("hint", None, "12 lines", 40.0),
            element("stop", Some("Button"), "Stop", 60.0),
        ]);
        // More text, a later clock, and everything below pushed down the page.
        let after = view(&[
            element("reply", Some("Article"), "Writing the file now.", 10.0),
            element("status", Some("Status"), "Thinking… · 4s", 80.0),
            element("clock", Some("Timer"), "4s", 80.0),
            element("hint", None, "13 lines", 80.0),
            element("stop", Some("Button"), "Stop", 100.0),
        ]);
        assert_eq!(
            observation_revision(&before, "box"),
            observation_revision(&after, "box")
        );
        // The conversation followed the new text: what was at the top scrolled out of
        // the window, and what is on screen is now reported first.
        let mut reply = element("reply", Some("Article"), "Writing the file now.", -400.0);
        reply["visible"] = false.into();
        let mut earlier = element("save", Some("Button"), "Save", -380.0);
        let shown = earlier.clone();
        earlier["visible"] = false.into();
        let stop = || element("stop", Some("Button"), "Stop", 100.0);
        let at_top = view(&[
            element("reply", Some("Article"), "Writing", 10.0),
            shown,
            stop(),
        ]);
        let scrolled = view(&[stop(), reply, earlier]);
        assert_eq!(
            observation_revision(&at_top, "box"),
            observation_revision(&scrolled, "box")
        );
    }

    #[test]
    fn a_change_to_what_can_be_pressed_is_a_new_revision() {
        let base = || {
            vec![
                element("reply", Some("Article"), "Done.", 10.0),
                element("send", Some("Button"), "Send", 60.0),
            ]
        };
        let revision = observation_revision(&view(&base()), "box");
        let mut switched = view(&base());
        switched["chat_session"] = "other".into();
        assert_ne!(revision, observation_revision(&switched, "box"));
        let regular = observation_revision(&switched, "box");
        switched["chat_project"] = "garden".into();
        assert_ne!(regular, observation_revision(&switched, "box"));
        // The keyboard moved.
        assert_ne!(revision, observation_revision(&view(&base()), "search"));
        // A control was renamed: the same place now does something else.
        let mut renamed = base();
        renamed[1]["label"] = "Stop".into();
        assert_ne!(revision, observation_revision(&view(&renamed), "box"));
        // A control became unavailable or changed state.
        for (field, value) in [
            ("disabled", json!(true)),
            ("selected", json!(true)),
            ("checked", json!(true)),
            ("expanded", json!(true)),
        ] {
            let mut changed = base();
            changed[1][field] = value;
            assert_ne!(
                revision,
                observation_revision(&view(&changed), "box"),
                "{field}"
            );
        }
        // A control appeared (an approval card), or one went away.
        let mut more = base();
        more.push(element("allow", Some("Button"), "Allow", 80.0));
        assert_ne!(revision, observation_revision(&view(&more), "box"));
        let mut fewer = base();
        fewer.pop();
        assert_ne!(revision, observation_revision(&view(&fewer), "box"));
        // Something to read appeared or went away: the page is not the one observed.
        let mut read = base();
        read.insert(0, element("note", Some("Note"), "Changed 1 file", 5.0));
        assert_ne!(revision, observation_revision(&view(&read), "box"));
    }
}
