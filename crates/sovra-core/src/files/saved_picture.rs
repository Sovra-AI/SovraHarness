//! How a picture's preview is saved with its message.
//!
//! A chat is saved whole after every step of a reply, so its pictures are written over
//! and over. As text they take a third more room than their bytes. Until 0.83.1 each byte
//! was a number of its own, which took three and a half times as much and was slow to
//! read. Those are still read, under the name they had then.

use std::fmt;

use serde::de::{SeqAccess, Visitor};
use serde::{Deserializer, Serializer};

use crate::base64;

pub(super) fn serialize<S: Serializer>(picture: &[u8], to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&base64::encode(picture))
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
    from.deserialize_any(Picture)
}

struct Picture;

impl<'de> Visitor<'de> for Picture {
    type Value = Vec<u8>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a picture as text or as a list of bytes")
    }

    /// Text that is no picture is left out: it must not cost the person the chat.
    fn visit_str<E>(self, text: &str) -> Result<Vec<u8>, E> {
        Ok(base64::decode(text).unwrap_or_default())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut bytes: A) -> Result<Vec<u8>, A::Error> {
        let mut picture = Vec::with_capacity(bytes.size_hint().unwrap_or_default());
        while let Some(byte) = bytes.next_element()? {
            picture.push(byte);
        }
        Ok(picture)
    }
}
