//! Bytes as text in standard base64, for what is saved or sent as JSON.

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let triple = chunk.iter().enumerate().fold(0_u32, |acc, (index, byte)| {
            acc | (u32::from(*byte) << (16 - 8 * index))
        });
        for index in 0..4 {
            if index <= chunk.len() {
                let sextet = (triple >> (18 - 6 * index)) & 0x3f;
                text.push(char::from(BASE64[sextet as usize]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// Marks a byte that is not a base64 digit.
const NOT_BASE64: u8 = 0xff;

/// The value of each base64 digit, by byte, so decoding is one lookup per character.
const BASE64_VALUES: [u8; 256] = {
    let mut values = [NOT_BASE64; 256];
    let mut index = 0;
    while index < BASE64.len() {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the index is below 64, the length of the alphabet"
        )]
        {
            values[BASE64[index] as usize] = index as u8;
        }
        index += 1;
    }
    values
};

pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let groups = bytes.len() / 4;
    for (position, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let padding = chunk.iter().rev().take_while(|b| **b == b'=').count();
        if padding > 2 || (padding > 0 && position + 1 != groups) {
            return None;
        }
        let mut triple = 0_u32;
        for (index, byte) in chunk[..4 - padding].iter().enumerate() {
            let value = BASE64_VALUES[usize::from(*byte)];
            if value == NOT_BASE64 {
                return None;
            }
            triple |= u32::from(value) << (18 - 6 * index);
        }
        let [_, first, second, third] = triple.to_be_bytes();
        // Only the one canonical spelling of the bytes is accepted: the bits a
        // padded group does not use must be zero.
        match padding {
            0 => out.extend([first, second, third]),
            1 if third == 0 => out.extend([first, second]),
            2 if second == 0 && third == 0 => out.push(first),
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_round_trips_every_length_and_rejects_other_spellings() {
        for length in 0..40_u8 {
            let bytes: Vec<u8> = (0..length).map(|i| i.wrapping_mul(37)).collect();
            let text = encode(&bytes);
            assert_eq!(decode(&text), Some(bytes), "{text}");
        }
        assert_eq!(encode(b"Man"), "TWFu");
        assert_eq!(encode(b"Ma"), "TWE=");
        assert_eq!(encode(b"M"), "TQ==");
        for bad in [
            "TWF",
            "TW=u",
            "TQ==TWFu",
            "TR==",
            "T@Fu",
            "====",
            "TWE",
            "TWF=",
            "TQ=",
            "T===",
            "TW\u{e9}u",
            "TWFu\n",
            " TWFu",
            "TQ=A",
        ] {
            assert_eq!(decode(bad), None, "{bad}");
        }
        // Every byte value, at every position in a group, in an input as large as a plugin module.
        let large: Vec<u8> = (0..200_000_u32)
            .map(|i| i.to_le_bytes()[0] ^ i.to_le_bytes()[1].wrapping_mul(31))
            .collect();
        assert_eq!(decode(&encode(&large)), Some(large));
    }
}
