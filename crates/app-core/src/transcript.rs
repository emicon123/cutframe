//! The transcript of a caption track (design `speech-tools.md` §4.4): its timed words, by
//! reference.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::command::CommandError;
use crate::model::{ClipId, ClipSource, Project, Track, TrackKind};
use crate::time::TimeRange;

/// Word `index` of the word timings of the caption `clip`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct WordRef {
    pub clip: ClipId,
    pub index: u32,
}

/// A timed word of a caption track, in timeline time.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SpokenWord<'a> {
    pub word: WordRef,
    pub text: &'a str,
    pub time: TimeRange,
    /// Its index in the track. A caption without word timings takes an index of its own, so the
    /// words around it are not neighbours.
    pub number: usize,
}

/// The timed words of `track` in time order.
pub(crate) fn spoken_words(track: &Track) -> Vec<SpokenWord<'_>> {
    let mut number = 0;
    let mut spoken = Vec::new();
    for clip in &track.clips {
        let ClipSource::Text { content, words, .. } = &clip.source else {
            continue;
        };
        for (index, word) in words.iter().enumerate() {
            spoken.push(SpokenWord {
                word: WordRef {
                    clip: clip.id,
                    index: index as u32,
                },
                text: &content[word.bytes()],
                time: TimeRange::new(clip.start + word.start, clip.start + word.end),
                number,
            });
            number += 1;
        }
        if words.is_empty() {
            number += 1;
        }
    }
    spoken
}

/// The time to cut for `words` (any order, repeats count once), all of one caption track (design
/// §4.4): one range per run of consecutive words, from the start of the first to the end of the
/// last, pauses and line breaks included. A run without a length has no range. Fails with
/// [`CommandError::ClipNotFound`], and with [`CommandError::InvalidValue`] for no words, a word
/// that is not there, and clips that are not on one caption track.
pub fn word_ranges(project: &Project, words: &[WordRef]) -> Result<Vec<TimeRange>, CommandError> {
    let first = words.first().ok_or(CommandError::InvalidValue)?;
    let (track, _) = project
        .clip(first.clip)
        .ok_or(CommandError::ClipNotFound(first.clip))?;
    let track = &project.tracks[track];
    if track.kind != TrackKind::Caption {
        return Err(CommandError::InvalidValue);
    }
    let mut wanted: HashSet<WordRef> = words.iter().copied().collect();
    // (number of the last word, range)
    let mut runs: Vec<(usize, TimeRange)> = Vec::new();
    for spoken in spoken_words(track) {
        if !wanted.remove(&spoken.word) {
            continue;
        }
        match runs.last_mut() {
            Some((last, range)) if *last + 1 == spoken.number => {
                *last = spoken.number;
                range.end = spoken.time.end;
            }
            _ => runs.push((spoken.number, spoken.time)),
        }
    }
    if let Some(left) = wanted.iter().next() {
        return Err(match project.clip(left.clip) {
            Some(_) => CommandError::InvalidValue,
            None => CommandError::ClipNotFound(left.clip),
        });
    }
    let ranges = runs.into_iter().map(|(_, range)| range);
    Ok(ranges.filter(|r| r.start < r.end).collect())
}

#[cfg(test)]
mod tests;
