//! What kind of block a `thinking` block's signature says it is. The signature is base64 of a protobuf message, whose field
//! 2 is the envelope, field 1 of that its header, and field 8 of that the kind: `thinking`, or `narration` for what Claude
//! said between its calls. Claude Code 2.1.358 reads the same tag. One that doesn't read this way has no kind.

/// How much of the signature is read: the kind is in its first 40 bytes, and the rest can run to tens of KB.
const HEAD: usize = 88;

pub fn is_narration(signature: &str) -> bool {
    kind(&decoded(signature)).is_some_and(|kind| kind == b"narration")
}

fn kind(bytes: &[u8]) -> Option<&[u8]> {
    field(field(field(bytes, 2)?, 1)?, 8)
}

/// The start of `text`, decoded from base64, up to the first character that isn't of it.
fn decoded(text: &str) -> Vec<u8> {
    let (mut out, mut held, mut bits) = (Vec::new(), 0u32, 0);
    for byte in text.bytes().take(HEAD) {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => break,
        };
        held = (held << 6 | u32::from(value)) & 0xffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    out
}

/// The bytes of the length-delimited field `wanted`, as many of them as there are.
fn field(mut bytes: &[u8], wanted: u64) -> Option<&[u8]> {
    while !bytes.is_empty() {
        let key = varint(&mut bytes)?;
        match key & 7 {
            0 => {
                varint(&mut bytes)?;
            }
            2 => {
                let len = usize::try_from(varint(&mut bytes)?).ok()?.min(bytes.len());
                let (inside, rest) = bytes.split_at(len);
                if key >> 3 == wanted {
                    return Some(inside);
                }
                bytes = rest;
            }
            _ => return None,
        }
    }
    None
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (first, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(first & 0x7f) << shift;
        if first & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::is_narration;

    #[test]
    fn only_a_signature_tagged_narration_is_one() {
        // The first bytes of two signatures Claude Code 2.1.358 kept, up to the kind.
        assert!(is_narration("CAQS6gcKEQgkGAI4AUIJbmFycmF0aW9u"));
        assert!(!is_narration("CAQS6R0KEAgkGAI4AUIIdGhpbmtpbmc="));
        for other in ["", "sig", "////////////////////////", "bmFycmF0aW9u"] {
            assert!(!is_narration(other), "{other}");
        }
    }
}
