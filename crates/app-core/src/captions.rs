//! Captions (design `captions.md` §3): word timings of caption clips and the pure helpers that
//! keep them valid when the text or the clip changes, plus the segmentation of a transcript into
//! caption lines.
//!
//! Words are timing **annotations** of a text clip: sorted, non-overlapping, inside the clip and
//! on char boundaries of its content, but they need not cover every token of the text.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::text::{TextSpan, concat_spans, slice_spans};
use crate::time::Time;

/// The longest `words` list of one clip.
pub const MAX_CAPTION_WORDS: usize = 2_000;

/// When one word of a caption is spoken, relative to the clip start, and which bytes of the
/// clip's `content` it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CaptionWord {
    /// Clip-local, `0 <= start <= end <= clip.duration`.
    pub start: Time,
    pub end: Time,
    /// Byte range `byte_start..byte_end` of `content`, non-empty, on char boundaries.
    pub byte_start: u32,
    pub byte_end: u32,
}

impl CaptionWord {
    pub fn bytes(&self) -> Range<usize> {
        self.byte_start as usize..self.byte_end as usize
    }
}

/// Whether `words` are valid timings of a text clip with `content` and `duration` (§3.1).
pub fn words_valid(content: &str, words: &[CaptionWord], duration: Time) -> bool {
    if words.len() > MAX_CAPTION_WORDS {
        return false;
    }
    let mut previous: Option<&CaptionWord> = None;
    for word in words {
        let times_ok = Time::ZERO <= word.start && word.start <= word.end && word.end <= duration;
        let bytes_ok = word.byte_start < word.byte_end
            && (word.byte_end as usize) <= content.len()
            && content.is_char_boundary(word.byte_start as usize)
            && content.is_char_boundary(word.byte_end as usize);
        let order_ok =
            previous.is_none_or(|p| p.end <= word.start && p.byte_end <= word.byte_start);
        if !(times_ok && bytes_ok && order_ok) {
            return false;
        }
        previous = Some(word);
    }
    true
}

/// The word spoken at clip-local time `local`: the last word with `start <= local`, if `local` is
/// before its end. Zero-length words are never active.
pub fn active_word(words: &[CaptionWord], local: Time) -> Option<&CaptionWord> {
    let index = words.partition_point(|w| w.start <= local).checked_sub(1)?;
    let word = &words[index];
    (local < word.end).then_some(word)
}

/// Tokens of `content`: maximal runs of non-whitespace chars, as byte ranges.
pub fn tokens(content: &str) -> Vec<Range<u32>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (at, c) in content.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                out.push(s as u32..at as u32);
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push(s as u32..content.len() as u32);
    }
    out
}

/// One word per token of `content`, dividing `span` over the tokens in proportion to their char
/// counts: integer flicks, contiguous, the last ends at `span.end`. Empty when there are no
/// tokens or more than [`MAX_CAPTION_WORDS`].
fn spread_over(content: &str, span: Range<Time>) -> Vec<CaptionWord> {
    let tokens = tokens(content);
    if tokens.is_empty() || tokens.len() > MAX_CAPTION_WORDS {
        return Vec::new();
    }
    let chars: Vec<i128> = tokens
        .iter()
        .map(|r| content[r.start as usize..r.end as usize].chars().count() as i128)
        .collect();
    let total: i128 = chars.iter().sum();
    let length = i128::from((span.end - span.start).flicks().max(0));
    let mut done = 0i128;
    let mut start = span.start;
    tokens
        .iter()
        .zip(&chars)
        .map(|(range, &count)| {
            done += count;
            // Lossless: at most `length`, which came from an i64.
            let end = span.start + Time((length * done / total) as i64);
            let word = CaptionWord {
                start,
                end,
                byte_start: range.start,
                byte_end: range.end,
            };
            start = end;
            word
        })
        .collect()
}

/// Words spread over `0..duration` by char count (the merge of a clip without timings into one
/// with timings).
pub fn spread_words(content: &str, duration: Time) -> Vec<CaptionWord> {
    spread_over(content, Time::ZERO..duration.max(Time::ZERO))
}

/// Words after `content` changed from `old` (with `words`) to `new`, for a clip of `duration`:
/// - `words` empty: empty (a caption without timings stays without);
/// - `new` equal to `old`: unchanged;
/// - `new` has no tokens: empty;
/// - each word is exactly one token of `old` and `new` has as many tokens as `old`: the same
///   times, with the ranges of the new tokens at the same token indices;
/// - otherwise the span `words[0].start..words.last().end` is divided over the new tokens in
///   proportion to their char counts ([`spread_words`] over that span).
pub fn retime_words(
    old: &str,
    words: &[CaptionWord],
    new: &str,
    duration: Time,
) -> Vec<CaptionWord> {
    if words.is_empty() {
        return Vec::new();
    }
    if old == new {
        return words.to_vec();
    }
    let new_tokens = tokens(new);
    if new_tokens.is_empty() {
        return Vec::new();
    }
    let old_tokens = tokens(old);
    if old_tokens.len() == new_tokens.len() {
        let indices: Option<Vec<usize>> = words
            .iter()
            .map(|w| {
                old_tokens
                    .iter()
                    .position(|t| t.start == w.byte_start && t.end == w.byte_end)
            })
            .collect();
        if let Some(indices) = indices {
            return words
                .iter()
                .zip(indices)
                .map(|(w, i)| CaptionWord {
                    byte_start: new_tokens[i].start,
                    byte_end: new_tokens[i].end,
                    ..*w
                })
                .collect();
        }
    }
    let first = words[0].start.clamp(Time::ZERO, duration);
    let last = words[words.len() - 1].end.clamp(first, duration);
    spread_over(new, first..last)
}

/// Words of a clip whose content under its start moved by `content_shift` (a start trim by `d`
/// shifts by `d`) and whose duration is now `duration`: times move by `-content_shift` and are
/// clamped into `0..=duration`. A word cut off by a trim becomes zero-length (never highlighted);
/// the text is untouched.
pub fn shift_words(words: &mut [CaptionWord], content_shift: Time, duration: Time) {
    for word in words {
        word.start = (word.start - content_shift).clamp(Time::ZERO, duration);
        word.end = (word.end - content_shift).clamp(Time::ZERO, duration);
    }
}

/// One half of a split caption: its text and words.
pub type CaptionPart = (String, Vec<CaptionWord>);

/// How a timeline split at a clip-local offset divides a caption ([`split_words_at`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptionSplit {
    /// No word timings: both halves keep the content as it is.
    NoWords,
    /// Every word starts before the cut: both halves keep the content, the right half has no
    /// words.
    AllLeft,
    /// Every word starts at or after the cut: both halves keep the content, the left half has no
    /// words.
    AllRight,
    /// The text divides at the first word after the cut.
    Divided {
        left: CaptionPart,
        right: CaptionPart,
    },
}

/// Splits the text and words of a clip at clip-local time `offset` (design §3.3), for a timeline
/// split. `k` = index of the first word with `start >= offset`. With `0 < k < n`, the left half
/// keeps `content[..b].trim_end()` and words `..k` (ends clamped to `offset`), the right half gets
/// `content[b..]` (with `b = words[k].byte_start`) and words `k..` moved by `-offset` in time and
/// `-b` in bytes. Otherwise the text is not divided (the text-clip rule: both halves keep it) and
/// the half without timed words gets none.
pub fn split_words_at(content: &str, words: &[CaptionWord], offset: Time) -> CaptionSplit {
    let k = words.partition_point(|w| w.start < offset);
    if words.is_empty() {
        return CaptionSplit::NoWords;
    }
    if k == 0 {
        return CaptionSplit::AllRight;
    }
    if k == words.len() {
        return CaptionSplit::AllLeft;
    }
    let b = words[k].byte_start;
    let left_text = content[..b as usize].trim_end().to_owned();
    let left_len = left_text.len() as u32;
    let left_words = words[..k]
        .iter()
        .map(|w| CaptionWord {
            start: w.start.min(offset),
            end: w.end.min(offset),
            byte_start: w.byte_start,
            byte_end: w.byte_end.min(left_len),
        })
        .filter(|w| w.byte_start < w.byte_end)
        .collect();
    let right_words = words[k..]
        .iter()
        .map(|w| CaptionWord {
            start: w.start - offset,
            end: w.end - offset,
            byte_start: w.byte_start - b,
            byte_end: w.byte_end - b,
        })
        .collect();
    CaptionSplit::Divided {
        left: (left_text, left_words),
        right: (content[b as usize..].to_owned(), right_words),
    }
}

/// `content` without the words flagged in `remove` (one flag per word of `words`, which are valid).
///
/// Where words went, one run of whitespace stays between what is left on both sides (the first
/// one), and whitespace left at either end goes. Text between words that is not whitespace stays.
/// Kept words and spans get their new byte ranges; times do not change.
pub fn remove_words(
    content: &str,
    words: &[CaptionWord],
    spans: &[TextSpan],
    remove: &[bool],
) -> (String, Vec<CaptionWord>, Vec<TextSpan>) {
    if !remove.contains(&true) {
        return (content.to_owned(), words.to_vec(), spans.to_vec());
    }
    // The text between removed words, each piece without the whitespace that would double up.
    let mut pieces: Vec<Range<usize>> = Vec::new();
    let mut spaced = true;
    let mut add = |from: usize, to: usize| {
        let mut text = &content[from..to];
        if spaced {
            text = text.trim_start();
        }
        if !text.is_empty() {
            spaced = text.ends_with(char::is_whitespace);
            pieces.push(to - text.len()..to);
        }
    };
    let mut from = 0;
    for (word, _) in words.iter().zip(remove).filter(|(_, gone)| **gone) {
        add(from, word.byte_start as usize);
        from = word.byte_end as usize;
    }
    add(from, content.len());

    let mut text = String::with_capacity(content.len());
    // (bytes of `content`, their start in `text`)
    let mut placed: Vec<(Range<usize>, u32)> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        placed.push((piece.clone(), text.len() as u32));
        text.push_str(&content[piece]);
    }
    text.truncate(text.trim_end().len());

    let mut kept = Vec::with_capacity(words.len());
    let mut at = placed.iter().peekable();
    for (word, _) in words.iter().zip(remove).filter(|(_, gone)| !**gone) {
        // Kept words are in order and each lies in one piece.
        while at
            .next_if(|(p, _)| p.end <= word.byte_start as usize)
            .is_some()
        {}
        let Some((piece, start)) = at.peek() else {
            break;
        };
        let new = |byte: u32| {
            let offset = (byte as usize).saturating_sub(piece.start) as u32;
            (start + offset).min(text.len() as u32)
        };
        let word = CaptionWord {
            byte_start: new(word.byte_start),
            byte_end: new(word.byte_end),
            ..*word
        };
        // A "word" of whitespace only may be gone with the whitespace.
        if word.byte_start < word.byte_end {
            kept.push(word);
        }
    }

    let parts: Vec<(u32, Vec<TextSpan>)> = placed
        .iter()
        .map(|(p, start)| (*start, slice_spans(spans, p.start as u32..p.end as u32)))
        .collect();
    let parts: Vec<(u32, &[TextSpan])> = parts.iter().map(|(s, p)| (*s, &p[..])).collect();
    let spans = slice_spans(&concat_spans(&parts), 0..text.len() as u32);
    (text, kept, spans)
}

/// A recognised word in timeline time (from speech-to-text, ADR-0011 §6), text already trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedWord {
    pub text: String,
    pub start: Time,
    pub end: Time,
}

/// How [`segment`] breaks a transcript into lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentOptions {
    /// Chars per line including spaces (default 32, vertical canvases 20).
    pub max_chars: usize,
    /// Longest line (default 5 s).
    pub max_duration: Time,
    /// A pause this long starts a new line (default 600 ms).
    pub min_gap: Time,
}

impl Default for SegmentOptions {
    fn default() -> Self {
        Self {
            max_chars: 32,
            max_duration: Time::from_seconds(5),
            min_gap: Time(crate::time::FLICKS_PER_SECOND * 6 / 10),
        }
    }
}

/// How long a line stays on screen after its last word, capped at the next line's start.
pub const CAPTION_HOLD: Time = Time(crate::time::FLICKS_PER_SECOND / 5);

/// One caption to add: timeline times, the text, and words relative to `start`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewCaption {
    pub start: Time,
    pub end: Time,
    pub text: String,
    pub words: Vec<CaptionWord>,
}

/// Groups recognised words into caption lines (design §3.4). The current line closes **before**
/// a word when the line is not empty and any of:
/// 1. the pause since the line's last word is at least `min_gap`;
/// 2. adding `" " + word` makes the line longer than `max_chars` chars;
/// 3. the line would last longer than `max_duration`;
/// 4. the previous word ends a sentence (`.`, `?`, `!`, `…`);
/// 5. the previous word ends a clause (`,`, `;`, `:`) and the line has at least 60 % of
///    `max_chars`.
///
/// A word longer than `max_chars` is its own line. Words are made sorted and non-overlapping
/// first (whisper times can overlap slightly; every word lasts at least one flick). A line starts at its first word and ends
/// [`CAPTION_HOLD`] after its last word, capped at the next line's start; it is never empty.
pub fn segment(words: &[TimedWord], options: &SegmentOptions) -> Vec<NewCaption> {
    // Sanitised times, empty words dropped.
    let mut clean: Vec<(&str, Time, Time)> = Vec::with_capacity(words.len());
    let mut floor = Time::ZERO;
    for word in words {
        let text = word.text.trim();
        if text.is_empty() {
            continue;
        }
        let start = word.start.max(floor);
        // At least one flick, so lines never share a start.
        let end = word.end.max(start + Time(1));
        clean.push((text, start, end));
        floor = end;
    }

    let mut lines: Vec<Vec<(&str, Time, Time)>> = Vec::new();
    let mut line: Vec<(&str, Time, Time)> = Vec::new();
    let mut chars = 0usize;
    for word in clean {
        let (text, start, end) = word;
        let word_chars = text.chars().count();
        if let (Some(first), Some(last)) = (line.first(), line.last()) {
            let previous = last.0;
            let breaks = start - last.2 >= options.min_gap
                || chars + 1 + word_chars > options.max_chars
                || end - first.1 > options.max_duration
                || previous.ends_with(['.', '?', '!', '…'])
                || (previous.ends_with([',', ';', ':']) && chars >= options.max_chars * 6 / 10);
            if breaks {
                lines.push(std::mem::take(&mut line));
                chars = 0;
            }
        }
        chars += if line.is_empty() {
            word_chars
        } else {
            word_chars + 1
        };
        line.push(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }

    let starts: Vec<Time> = lines.iter().map(|l| l[0].1).collect();
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let start = line[0].1;
            let last_end = line[line.len() - 1].2;
            let mut end = last_end + CAPTION_HOLD;
            if let Some(&next) = starts.get(index + 1) {
                end = end.min(next.max(last_end));
            }
            let end = end.max(start + Time(1));
            let mut text = String::new();
            let mut timed = Vec::with_capacity(line.len());
            for &(word, w_start, w_end) in line {
                if !text.is_empty() {
                    text.push(' ');
                }
                let byte_start = text.len() as u32;
                text.push_str(word);
                timed.push(CaptionWord {
                    start: w_start - start,
                    end: (w_end - start).min(end - start),
                    byte_start,
                    byte_end: text.len() as u32,
                });
            }
            NewCaption {
                start,
                end,
                text,
                words: timed,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
