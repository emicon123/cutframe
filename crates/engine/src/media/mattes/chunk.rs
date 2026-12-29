//! The file format of the mattes (design `local-cutout.md` §4.2): a header, a table with one entry
//! per matte and one raw-deflate block per matte, all numbers little-endian.
//!
//! ```text
//! magic "CFMT" | version u32 | width u32 | height u32 | count u32
//! count x (time i64 | offset u32 | len u32 | flags u8)     offsets from the start of the file
//! data
//! ```
//!
//! Every matte decodes alone, so scrubbing, reverse and speed curves are lookups.

use std::io::{Read, Write};
use std::ops::Range;

use app_core::Time;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

use super::{CHUNK, MATTE_VERSION};

const MAGIC: [u8; 4] = *b"CFMT";
const HEADER: usize = 20;
const ENTRY: usize = 17;
/// The first matte of a new scene: nothing is mixed or trailed across it.
const CUT: u8 = 1;
/// Zero everywhere; no data.
const EMPTY: u8 = 2;

/// Longest side of a matte, in pixels.
pub const MAX_MATTE_SIDE: u32 = 4096;
/// Most mattes of one chunk: four seconds at 240 per second, with room to spare.
pub const MAX_CHUNK_FRAMES: usize = 1024;

/// Why bytes are not a chunk, or a chunk cannot be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ChunkError {
    #[error("not a matte file of this version")]
    Format,
    #[error("the matte file is shorter than it says")]
    Truncated,
    #[error("the matte file is damaged")]
    Damaged,
    #[error("a matte of the wrong size or at the wrong time")]
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    time: Time,
    data: Range<usize>,
    cut: bool,
    empty: bool,
}

/// Four seconds of mattes ([`CHUNK`]) as they are on disk, compressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    size: (u32, u32),
    entries: Vec<Entry>,
    bytes: Vec<u8>,
}

impl Chunk {
    /// Reads a file that was made by [`ChunkBuilder`]. Checks everything but the compressed data
    /// ([`Self::decode`] does).
    pub fn parse(bytes: Vec<u8>) -> Result<Self, ChunkError> {
        let word = |at: usize| {
            let word = bytes.get(at..at + 4).ok_or(ChunkError::Truncated)?;
            Ok(u32::from_le_bytes(word.try_into().expect("four bytes")))
        };
        if bytes.get(..4).ok_or(ChunkError::Truncated)? != MAGIC || word(4)? != MATTE_VERSION {
            return Err(ChunkError::Format);
        }
        let size = (word(8)?, word(12)?);
        let count = word(16)? as usize;
        if !valid_size(size) || !(1..=MAX_CHUNK_FRAMES).contains(&count) {
            return Err(ChunkError::Damaged);
        }
        let table = HEADER..HEADER + count * ENTRY;
        let table = bytes.get(table).ok_or(ChunkError::Truncated)?;
        let mut entries: Vec<Entry> = Vec::with_capacity(count);
        for entry in table.as_chunks::<ENTRY>().0 {
            let time = i64::from_le_bytes(entry[..8].try_into().expect("eight bytes"));
            let number = |at: usize| {
                u32::from_le_bytes(entry[at..at + 4].try_into().expect("four bytes")) as usize
            };
            let (offset, len, flags) = (number(8), number(12), entry[16]);
            let data = offset..offset.checked_add(len).ok_or(ChunkError::Damaged)?;
            if data.end > bytes.len() {
                return Err(ChunkError::Truncated);
            }
            if flags & !(CUT | EMPTY) != 0
                || entries
                    .last()
                    .is_some_and(|last| last.time.flicks() >= time)
            {
                return Err(ChunkError::Damaged);
            }
            entries.push(Entry {
                time: Time(time),
                data,
                cut: flags & CUT != 0,
                empty: flags & EMPTY != 0,
            });
        }
        let start = entries[0].time;
        if start.flicks().rem_euclid(CHUNK.flicks()) != 0
            || entries[count - 1].time - start >= CHUNK
        {
            return Err(ChunkError::Damaged);
        }
        Ok(Self {
            size,
            entries,
            bytes,
        })
    }

    /// The file.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Width and height of every matte.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// How many mattes it holds, at least one.
    pub fn frames(&self) -> usize {
        self.entries.len()
    }

    /// The media time of the first matte, a multiple of [`CHUNK`].
    pub fn start(&self) -> Time {
        self.entries[0].time
    }

    /// The media time of matte `index`.
    pub fn time(&self, index: usize) -> Time {
        self.entries[index].time
    }

    /// Whether matte `index` starts a new scene.
    pub fn is_cut(&self, index: usize) -> bool {
        self.entries[index].cut
    }

    /// The matte shown at `time`: the last one at or before it, the first one before all of them.
    pub fn at(&self, time: Time) -> usize {
        let after = self.entries.partition_point(|entry| entry.time <= time);
        after.saturating_sub(1)
    }

    /// Whether a new scene starts after `from` and not after `to`.
    pub(super) fn cut_between(&self, from: Time, to: Time) -> bool {
        let entries = self.entries.iter();
        entries
            .filter(|entry| entry.cut)
            .any(|entry| entry.time > from && entry.time <= to)
    }

    /// The pixels of matte `index`: rows of one byte per pixel, 0 = background.
    pub fn decode(&self, index: usize) -> Result<Vec<u8>, ChunkError> {
        let entry = &self.entries[index];
        let len = self.size.0 as usize * self.size.1 as usize;
        if entry.empty {
            return Ok(vec![0; len]);
        }
        let mut pixels = Vec::with_capacity(len + 1);
        // One byte more than expected, so data that is too long is noticed and never expanded.
        DeflateDecoder::new(&self.bytes[entry.data.clone()])
            .take(len as u64 + 1)
            .read_to_end(&mut pixels)
            .map_err(|_| ChunkError::Damaged)?;
        if pixels.len() != len {
            return Err(ChunkError::Damaged);
        }
        Ok(pixels)
    }
}

fn valid_size((width, height): (u32, u32)) -> bool {
    let side = 1..=MAX_MATTE_SIDE;
    side.contains(&width) && side.contains(&height)
}

/// Makes a [`Chunk`] matte by matte.
#[derive(Debug)]
pub struct ChunkBuilder {
    size: (u32, u32),
    start: Time,
    entries: Vec<(Time, u8, Vec<u8>)>,
}

impl ChunkBuilder {
    /// For chunk `chunk` with mattes of `size` pixels.
    pub fn new(chunk: i64, size: (u32, u32)) -> Result<Self, ChunkError> {
        if !valid_size(size) {
            return Err(ChunkError::Invalid);
        }
        Ok(Self {
            size,
            start: super::chunk_start(chunk),
            entries: Vec::new(),
        })
    }

    /// Adds the matte of the source frame shown from `time` on. The first one of a chunk counts from
    /// the chunk's start, whatever its time: the frame shown there may have started before. `cut`: it is the
    /// first of a new scene. `alpha`: one byte per pixel, row by row.
    pub fn push(&mut self, time: Time, cut: bool, alpha: &[u8]) -> Result<(), ChunkError> {
        let time = if self.entries.is_empty() {
            self.start
        } else {
            time
        };
        let len = self.size.0 as usize * self.size.1 as usize;
        if alpha.len() != len
            || self.entries.last().is_some_and(|(last, ..)| *last >= time)
            || time - self.start >= CHUNK
            || self.entries.len() == MAX_CHUNK_FRAMES
        {
            return Err(ChunkError::Invalid);
        }
        let mut flags = if cut { CUT } else { 0 };
        let mut data = Vec::new();
        if alpha.iter().all(|value| *value == 0) {
            flags |= EMPTY;
        } else {
            let mut encoder = DeflateEncoder::new(data, Compression::default());
            // Writing to memory does not fail.
            data = encoder
                .write_all(alpha)
                .and_then(|()| encoder.finish())
                .map_err(|_| ChunkError::Invalid)?;
        }
        self.entries.push((time, flags, data));
        Ok(())
    }

    /// The finished chunk; an error when it has no matte.
    pub fn finish(self) -> Result<Chunk, ChunkError> {
        let count = u32::try_from(self.entries.len()).map_err(|_| ChunkError::Invalid)?;
        if count == 0 {
            return Err(ChunkError::Invalid);
        }
        let mut bytes = Vec::from(MAGIC);
        for word in [MATTE_VERSION, self.size.0, self.size.1, count] {
            bytes.extend(word.to_le_bytes());
        }
        let mut offset = HEADER + self.entries.len() * ENTRY;
        for (time, flags, data) in &self.entries {
            let word = |value: usize| u32::try_from(value).map_err(|_| ChunkError::Invalid);
            bytes.extend(time.flicks().to_le_bytes());
            bytes.extend(word(offset)?.to_le_bytes());
            bytes.extend(word(data.len())?.to_le_bytes());
            bytes.push(*flags);
            offset += data.len();
        }
        for (.., data) in &self.entries {
            bytes.extend(data);
        }
        Chunk::parse(bytes)
    }
}
