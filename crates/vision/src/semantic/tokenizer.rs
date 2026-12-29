//! The word pieces of the text model: SentencePiece byte-pair encoding, read from its
//! `tokenizer.model` file (a protobuf of pieces with scores). Only what this model uses: no
//! normalisation except lower case, spaces as `▁`, unknown characters as UTF-8 bytes.

use std::collections::HashMap;

use crate::VisionError;

/// Marks the end of a text.
const END: i64 = 1;
/// Fills up a short text.
const PADDING: i64 = 0;
const UNKNOWN: i64 = 3;
const SPACE: char = '\u{2581}';

/// Piece types of the file that are used.
const NORMAL: u64 = 1;
const BYTE: u64 = 6;

/// See the module docs.
#[derive(Debug)]
pub struct Tokenizer {
    /// Id and score (higher merges first) of every normal piece.
    pieces: HashMap<String, (i64, f32)>,
    /// Ids of the 256 byte pieces.
    bytes: Vec<i64>,
}

/// A protobuf field: number and value.
enum Field<'a> {
    Number(u64),
    Fixed32([u8; 4]),
    Bytes(&'a [u8]),
}

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn take<'a>(data: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (head, rest) = data.split_at_checked(len)?;
    *data = rest;
    Some(head)
}

/// The next field of a message; `None` when it is broken.
fn field<'a>(data: &mut &'a [u8]) -> Option<(u64, Field<'a>)> {
    let key = varint(data)?;
    let value = match key & 7 {
        0 => Field::Number(varint(data)?),
        1 => Field::Bytes(take(data, 8)?),
        2 => {
            let len = usize::try_from(varint(data)?).ok()?;
            Field::Bytes(take(data, len)?)
        }
        5 => Field::Fixed32(take(data, 4)?.try_into().ok()?),
        _ => return None,
    };
    Some((key >> 3, value))
}

/// Text, score and type of a `SentencePiece` message.
fn piece(mut data: &[u8]) -> Option<(&str, f32, u64)> {
    let (mut text, mut score, mut kind) = ("", 0.0, NORMAL);
    while !data.is_empty() {
        match field(&mut data)? {
            (1, Field::Bytes(value)) => text = std::str::from_utf8(value).ok()?,
            (2, Field::Fixed32(value)) => score = f32::from_le_bytes(value),
            (3, Field::Number(value)) => kind = value,
            _ => {}
        }
    }
    Some((text, score, kind))
}

impl Tokenizer {
    /// Reads a SentencePiece `tokenizer.model`.
    pub fn parse(mut file: &[u8]) -> Result<Self, VisionError> {
        let broken = || VisionError::Model("the tokenizer file is broken".into());
        let mut pieces = HashMap::new();
        let mut bytes = Vec::with_capacity(256);
        let mut id = 0i64;
        while !file.is_empty() {
            let (1, Field::Bytes(message)) = field(&mut file).ok_or_else(broken)? else {
                continue;
            };
            let (text, score, kind) = piece(message).ok_or_else(broken)?;
            match kind {
                NORMAL => {
                    pieces.insert(text.to_owned(), (id, score));
                }
                // `<0x00>` to `<0xFF>`, in this order.
                BYTE => bytes.push(id),
                _ => {}
            }
            id += 1;
        }
        if pieces.is_empty() || bytes.len() != 256 {
            return Err(broken());
        }
        Ok(Self { pieces, bytes })
    }

    /// The ids of `text`, in lower case and with single spaces, without an end mark.
    pub fn encode(&self, text: &str) -> Vec<i64> {
        let text = text
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(&SPACE.to_string());
        // Pieces as byte ranges; neighbours are joined, the best-scored pair first.
        let mut parts: Vec<(usize, usize)> = text
            .char_indices()
            .map(|(at, c)| (at, at + c.len_utf8()))
            .collect();
        while let Some((at, _)) = parts
            .windows(2)
            .enumerate()
            .filter_map(|(i, pair)| Some((i, self.pieces.get(&text[pair[0].0..pair[1].1])?.1)))
            // The leftmost of equals.
            .reduce(|best, next| if next.1 > best.1 { next } else { best })
        {
            parts[at].1 = parts[at + 1].1;
            parts.remove(at + 1);
        }
        parts
            .into_iter()
            .flat_map(|(start, end)| match self.pieces.get(&text[start..end]) {
                Some(&(id, _)) => vec![id],
                None => text.as_bytes()[start..end]
                    .iter()
                    .map(|&b| self.bytes.get(usize::from(b)).copied().unwrap_or(UNKNOWN))
                    .collect(),
            })
            .collect()
    }

    /// [`Self::encode`] with the end mark, cut or filled up to `len`.
    pub fn padded(&self, text: &str, len: usize) -> Vec<i64> {
        let mut ids = self.encode(text);
        ids.truncate(len.saturating_sub(1));
        ids.push(END);
        ids.resize(len, PADDING);
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(number: u64, value: &[u8]) -> Vec<u8> {
        let mut out = vec![(number << 3 | 2) as u8, value.len() as u8];
        out.extend(value);
        out
    }

    /// A small file in the real format: four special pieces, 256 bytes, then `normal`.
    fn file(normal: &[(&str, f32)]) -> Vec<u8> {
        let piece = |text: &str, score: f32, kind: u8| {
            let mut body = message(1, text.as_bytes());
            body.push(2 << 3 | 5);
            body.extend(score.to_le_bytes());
            body.extend([3 << 3, kind]);
            message(1, &body)
        };
        let mut out = Vec::new();
        for name in ["<pad>", "<eos>", "<bos>", "<unk>"] {
            out.extend(piece(name, 0.0, 3));
        }
        for byte in 0..=255u8 {
            out.extend(piece(&format!("<0x{byte:02X}>"), 0.0, BYTE as u8));
        }
        for (text, score) in normal {
            out.extend(piece(text, *score, NORMAL as u8));
        }
        // Another field of the file (the trainer's settings), skipped.
        out.extend(message(2, b"settings"));
        out
    }

    fn tokenizer() -> Tokenizer {
        let normal = [
            ("r", -10.0),
            ("o", -11.0),
            ("w", -12.0),
            ("e", -13.0),
            ("ż", -14.0),
            ("\u{2581}", -15.0),
            ("ow", -1.0),
            ("ro", -2.0),
            ("er", -3.0),
            ("row", -4.0),
            ("rower", -5.0),
            ("\u{2581}ro", -6.0),
        ];
        Tokenizer::parse(&file(&normal)).expect("a valid file")
    }

    #[test]
    fn the_best_scored_pair_is_joined_first() {
        // r o w e r -> r ow e r -> r ow er -> row er -> rower.
        assert_eq!(tokenizer().encode("rower"), [270]);
        assert_eq!(tokenizer().encode("ro"), [267]);
    }

    #[test]
    fn case_and_spaces_do_not_matter() {
        let t = tokenizer();
        assert_eq!(t.encode("  ROWER\t\n ro "), t.encode("rower ro"));
        assert_eq!(t.encode("rower ro"), [270, 271]);
        assert_eq!(t.encode("Ż"), [264]);
        assert!(t.encode(" ").is_empty());
    }

    #[test]
    fn unknown_characters_become_their_bytes() {
        assert_eq!(tokenizer().encode("é"), [4 + 0xc3, 4 + 0xa9]);
    }

    #[test]
    fn texts_are_filled_up_and_cut() {
        let t = tokenizer();
        assert_eq!(t.padded("rower", 4), [270, END, PADDING, PADDING]);
        assert_eq!(t.padded("r w r w r w", 3).len(), 3);
        assert_eq!(t.padded("r w r w r w", 3)[2], END);
    }

    #[test]
    fn broken_files_are_refused() {
        assert!(Tokenizer::parse(b"").is_err());
        assert!(Tokenizer::parse(b"\x0a\xff\x01").is_err());
        let mut cut = file(&[("a", 0.0)]);
        cut.truncate(cut.len() - 3);
        assert!(Tokenizer::parse(&cut).is_err());
    }
}
