//! Caption edits (design `captions.md` §3.5): adding a caption track from a transcript or a
//! subtitle file, and splitting and merging caption lines. Timing edits of lines reuse
//! `trim_clip` and `move_clips`; text edits reuse `set_text`.

use serde::{Deserialize, Serialize};

use super::clips::text_name;
use super::{Command, CommandError, HistoryLabel};
use crate::captions::{CaptionWord, MAX_CAPTION_WORDS, NewCaption, spread_words, words_valid};
use crate::model::{Clip, ClipId, ClipSource, Project, Track, TrackId, TrackKind};
use crate::text::{MAX_TEXT_LEN, TextStyle};
use crate::time::{MAX_IPC_FLICKS, Time};
use crate::timeline::retime_keyframes;

/// `t` rounded to the nearest multiple of `frame` (halves up).
fn round_to_frame(t: Time, frame: Time) -> Time {
    let (t, f) = (i128::from(t.flicks()), i128::from(frame.flicks()));
    let n = (t + f / 2).div_euclid(f);
    // Saturating: callers check the range afterwards.
    Time(i64::try_from(n * f).unwrap_or(i64::MAX))
}

/// Where the captions of an [`AddCaptions`] came from; picks the history label only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptionOrigin {
    /// Speech-to-text (`addCaptions`).
    Transcription,
    /// A subtitle file (`importSubtitles`).
    Import,
}

/// Vertical position range of new captions, canvas heights from the centre.
pub const CAPTION_POSITION_RANGE: std::ops::RangeInclusive<f32> = -0.5..=0.5;

/// Adds a new caption track at the top of the overlay section with one text clip per caption
/// (`addCaptions` / `importSubtitles`, design §3.5).
///
/// Starts and ends are rounded to the project frame grid (nearest; at least one frame); an overlap
/// moves the later start to the earlier end (a line left shorter than a frame is dropped); lines
/// with blank text are dropped; words shift by the start's rounding and are clamped into the
/// clip (invalid word lists are dropped). Each clip gets `style`, its words, default visual props
/// with `position.y = position_y`, and its first line (40 chars) as name.
///
/// Fails, changing nothing, with [`CommandError::InvalidValue`] (no caption left, `style` out of
/// range, `position_y` outside [`CAPTION_POSITION_RANGE`], a text longer than [`MAX_TEXT_LEN`])
/// and [`CommandError::InvalidResult`] (times past the supported range). Undo removes the track
/// and its clips; redo recreates the same ids.
#[derive(Debug)]
pub struct AddCaptions {
    captions: Vec<NewCaption>,
    style: TextStyle,
    position_y: f32,
    origin: CaptionOrigin,
    track: TrackId,
    ids: Vec<ClipId>,
    inserted: bool,
}

impl AddCaptions {
    pub fn new(
        captions: Vec<NewCaption>,
        style: TextStyle,
        position_y: f32,
        origin: CaptionOrigin,
    ) -> Self {
        Self {
            ids: captions.iter().map(|_| ClipId::new()).collect(),
            captions,
            style,
            position_y,
            origin,
            track: TrackId::new(),
            inserted: false,
        }
    }

    /// The id of the track `apply` creates.
    pub fn track_id(&self) -> TrackId {
        self.track
    }

    /// The clips `apply` would create, in time order.
    fn clips(&self, project: &Project) -> Result<Vec<Clip>, CommandError> {
        let range_ok =
            self.position_y.is_finite() && CAPTION_POSITION_RANGE.contains(&self.position_y);
        if !range_ok || self.style.check().is_err() {
            return Err(CommandError::InvalidValue);
        }
        let frame = project.settings.frame_rate.frame_duration();
        let mut order: Vec<usize> = (0..self.captions.len()).collect();
        order.sort_by_key(|&i| self.captions[i].start);
        let mut clips: Vec<Clip> = Vec::new();
        let mut previous_end = Time::ZERO;
        for index in order {
            let caption = &self.captions[index];
            if caption.text.len() > MAX_TEXT_LEN {
                return Err(CommandError::InvalidValue);
            }
            if caption.text.trim().is_empty() {
                continue;
            }
            let start = round_to_frame(caption.start.max(Time::ZERO), frame);
            let end = round_to_frame(caption.end, frame).max(start + frame);
            let start = start.max(previous_end);
            if end.flicks() > MAX_IPC_FLICKS {
                return Err(CommandError::InvalidValue);
            }
            if end - start < frame {
                continue;
            }
            let duration = end - start;
            let delta = start - caption.start;
            let mut words: Vec<CaptionWord> = caption
                .words
                .iter()
                .map(|w| CaptionWord {
                    start: (w.start - delta).clamp(Time::ZERO, duration),
                    end: (w.end - delta).clamp(Time::ZERO, duration),
                    ..*w
                })
                .collect();
            if !words_valid(&caption.text, &words, duration) {
                words.clear();
            }
            let mut clip = Clip::text(text_name(&caption.text), start, duration, "");
            clip.id = self.ids[index];
            clip.source = ClipSource::Text {
                content: caption.text.clone(),
                style: self.style.clone(),
                words,
                spans: Vec::new(),
            };
            if let Some(visual) = &mut clip.visual {
                visual.position.value.y = self.position_y;
            }
            previous_end = end;
            clips.push(clip);
        }
        if clips.is_empty() {
            return Err(CommandError::InvalidValue);
        }
        Ok(clips)
    }
}

impl Command for AddCaptions {
    fn label(&self) -> HistoryLabel {
        match self.origin {
            CaptionOrigin::Transcription => HistoryLabel::AddCaptions,
            CaptionOrigin::Import => HistoryLabel::ImportSubtitles,
        }
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let clips = self.clips(project)?;
        let mut track = Track::new(
            TrackKind::Caption,
            project.next_track_name(TrackKind::Caption),
        );
        track.id = self.track;
        track.clips = clips;
        project.tracks.insert(0, track);
        if let Err(err) = project.validate() {
            project.tracks.remove(0);
            return Err(CommandError::InvalidResult(err));
        }
        self.inserted = true;
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if std::mem::take(&mut self.inserted)
            && let Some(index) = project.track_index(self.track)
        {
            project.tracks.remove(index);
        }
    }
}

/// The track index and clip index of a clip on an unlocked caption track, or the error the
/// caption commands report.
fn caption_clip(project: &Project, id: ClipId) -> Result<(usize, usize), CommandError> {
    let (track_index, _) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
    let track = &project.tracks[track_index];
    if track.kind != TrackKind::Caption {
        return Err(CommandError::InvalidValue);
    }
    if track.locked {
        return Err(CommandError::TrackLocked(track.id));
    }
    let clip_index = track
        .clips
        .iter()
        .position(|c| c.id == id)
        .expect("the clip is on its track");
    Ok((track_index, clip_index))
}

/// Splits one caption at byte `at` of its content (`splitCaption`, design §3.5).
///
/// The left half keeps `content[..at].trim_end()`, the right half gets `content[at..]
/// .trim_start()`; both must be non-empty. The split time is the start of the first word with
/// `byte_start >= at` (none: the last word's end) or, without words, `duration x chars(left) /
/// chars(all)`; rounded to the frame grid. Words starting before `at` stay left (clamped into the
/// left half), the others move right. The right half has a new id, the same style and visual
/// (keyframes partitioned as by a timeline split) and no link.
///
/// Fails, changing nothing, with [`CommandError::ClipNotFound`], [`CommandError::TrackLocked`]
/// and [`CommandError::InvalidValue`] (not a caption-track clip, `at` not a char boundary inside
/// the content, a blank half, a half shorter than one frame).
#[derive(Debug)]
pub struct SplitCaption {
    clip: ClipId,
    at: u32,
    right: ClipId,
    previous: Option<(usize, usize, Clip)>,
}

impl SplitCaption {
    pub fn new(clip: ClipId, at: u32) -> Self {
        Self {
            clip,
            at,
            right: ClipId::new(),
            previous: None,
        }
    }

    /// The id of the right half.
    pub fn right_id(&self) -> ClipId {
        self.right
    }

    /// The two halves of the caption.
    fn halves(&self, project: &Project, clip: &Clip) -> Result<(Clip, Clip), CommandError> {
        let ClipSource::Text {
            content,
            words,
            spans,
            ..
        } = &clip.source
        else {
            return Err(CommandError::InvalidValue);
        };
        let at = self.at as usize;
        if at == 0 || at >= content.len() || !content.is_char_boundary(at) {
            return Err(CommandError::InvalidValue);
        }
        let left_text = content[..at].trim_end();
        let right_text = content[at..].trim_start();
        if left_text.is_empty() || right_text.is_empty() {
            return Err(CommandError::InvalidValue);
        }
        let offset = if words.is_empty() {
            let left = content[..at].chars().count() as i128;
            let all = content.chars().count() as i128;
            // Lossless: at most the duration.
            Time((i128::from(clip.duration.flicks()) * left / all) as i64)
        } else {
            words
                .iter()
                .find(|w| w.byte_start as usize >= at)
                .map_or(words[words.len() - 1].end, |w| w.start)
        };
        let frame = project.settings.frame_rate.frame_duration();
        let cut = round_to_frame(clip.start + offset, frame);
        if cut - clip.start < frame || clip.end() - cut < frame {
            return Err(CommandError::InvalidValue);
        }
        let offset = cut - clip.start;
        let right_duration = clip.end() - cut;
        let (left_len, right_off) = (
            left_text.len() as u32,
            (content.len() - right_text.len()) as u32,
        );

        let mut left_words = Vec::new();
        let mut right_words = Vec::new();
        for w in words {
            if (w.byte_start as usize) < at {
                left_words.push(CaptionWord {
                    start: w.start.min(offset),
                    end: w.end.min(offset),
                    byte_start: w.byte_start,
                    byte_end: w.byte_end.min(left_len),
                });
            } else {
                right_words.push(CaptionWord {
                    start: (w.start - offset).clamp(Time::ZERO, right_duration),
                    end: (w.end - offset).clamp(Time::ZERO, right_duration),
                    byte_start: w.byte_start.max(right_off) - right_off,
                    byte_end: w.byte_end - right_off,
                });
            }
        }
        left_words.retain(|w| w.byte_start < w.byte_end);
        right_words.retain(|w| w.byte_start < w.byte_end);

        let mut left = clip.clone();
        left.duration = offset;
        let mut right = clip.clone();
        right.id = self.right;
        right.renew_effect_ids();
        right.start = cut;
        right.duration = right_duration;
        right.link = None;
        right.name = text_name(right_text);
        retime_keyframes(&mut left, Time::ZERO);
        retime_keyframes(&mut right, offset);
        let left_spans = crate::text::slice_spans(spans, 0..left_len);
        let right_spans = crate::text::slice_spans(spans, right_off..content.len() as u32);
        for (half, text, mut half_words, half_spans) in [
            (&mut left, left_text, left_words, left_spans),
            (&mut right, right_text, right_words, right_spans),
        ] {
            if !words_valid(text, &half_words, half.duration) {
                half_words.clear();
            }
            if let ClipSource::Text {
                content,
                words,
                spans,
                ..
            } = &mut half.source
            {
                *content = text.to_owned();
                *words = half_words;
                *spans = half_spans;
            }
        }
        Ok((left, right))
    }
}

impl Command for SplitCaption {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SplitCaption
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let (track_index, clip_index) = caption_clip(project, self.clip)?;
        let clip = &project.tracks[track_index].clips[clip_index];
        let (left, right) = self.halves(project, clip)?;
        let clips = &mut project.tracks[track_index].clips;
        let original = std::mem::replace(&mut clips[clip_index], left);
        clips.insert(clip_index + 1, right);
        self.previous = Some((track_index, clip_index, original));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some((track_index, clip_index, original)) = self.previous.take() {
            let clips = &mut project.tracks[track_index].clips;
            clips.remove(clip_index + 1);
            clips[clip_index] = original;
        }
    }
}

/// Merges two or more consecutive captions of one caption track (`mergeCaptions`, design §3.5).
///
/// The first clip (in track order) extends to the last clip's end; its content becomes the
/// contents joined with `" "`. Words: each clip's words shifted by its start offset and its byte
/// offset in the joined text; when some clips have words and others not, those get words spread
/// over their own range by char count; when none has words, none. Style and visual are the first
/// clip's; the other clips are removed.
///
/// Fails, changing nothing, with [`CommandError::ClipNotFound`], [`CommandError::TrackLocked`]
/// and [`CommandError::InvalidValue`] (fewer than two clips, different tracks, not consecutive,
/// not a caption track, a result longer than [`MAX_TEXT_LEN`] or with more than
/// [`MAX_CAPTION_WORDS`] words).
#[derive(Debug)]
pub struct MergeCaptions {
    clips: Vec<ClipId>,
    merged: Option<ClipId>,
    /// Track index, index of the first merged clip, the clips it replaced.
    previous: Option<(usize, usize, Vec<Clip>)>,
}

impl MergeCaptions {
    pub fn new(clips: Vec<ClipId>) -> Self {
        Self {
            clips,
            merged: None,
            previous: None,
        }
    }

    /// The merged clip (the first in track order), known after `apply`.
    pub fn merged(&self) -> Option<ClipId> {
        self.merged
    }
}

impl Command for MergeCaptions {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::MergeCaptions
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let mut indices: Vec<(usize, usize)> = Vec::new();
        for &id in &self.clips {
            let index = caption_clip(project, id)?;
            if !indices.contains(&index) {
                indices.push(index);
            }
        }
        if indices.len() < 2 || indices.iter().any(|&(t, _)| t != indices[0].0) {
            return Err(CommandError::InvalidValue);
        }
        let track_index = indices[0].0;
        let mut positions: Vec<usize> = indices.iter().map(|&(_, c)| c).collect();
        positions.sort_unstable();
        if positions.windows(2).any(|w| w[1] != w[0] + 1) {
            return Err(CommandError::InvalidValue);
        }
        let (first, last) = (positions[0], positions[positions.len() - 1]);
        let track = &project.tracks[track_index];
        let parts = &track.clips[first..=last];
        let any_words = parts
            .iter()
            .any(|c| matches!(&c.source, ClipSource::Text { words, .. } if !words.is_empty()));

        let base = &parts[0];
        let mut content = String::new();
        let mut words: Vec<CaptionWord> = Vec::new();
        let mut span_parts: Vec<(u32, &[crate::text::TextSpan])> = Vec::new();
        for part in parts {
            let ClipSource::Text {
                content: text,
                words: part_words,
                spans: part_spans,
                ..
            } = &part.source
            else {
                return Err(CommandError::InvalidValue);
            };
            if !content.is_empty() {
                content.push(' ');
            }
            let byte_offset = content.len() as u32;
            content.push_str(text);
            span_parts.push((byte_offset, part_spans));
            let shift = part.start - base.start;
            let part_words = if part_words.is_empty() && any_words {
                spread_words(text, part.duration)
            } else {
                part_words.clone()
            };
            words.extend(part_words.into_iter().map(|w| CaptionWord {
                start: w.start + shift,
                end: w.end + shift,
                byte_start: w.byte_start + byte_offset,
                byte_end: w.byte_end + byte_offset,
            }));
        }
        if content.len() > MAX_TEXT_LEN || words.len() > MAX_CAPTION_WORDS {
            return Err(CommandError::InvalidValue);
        }
        let mut merged = base.clone();
        merged.duration = parts[parts.len() - 1].end() - base.start;
        retime_keyframes(&mut merged, Time::ZERO);
        if !words_valid(&content, &words, merged.duration) {
            words.clear();
        }
        let spans = crate::text::concat_spans(&span_parts);
        if spans.len() > crate::text::MAX_TEXT_SPANS {
            return Err(CommandError::InvalidValue);
        }
        if let ClipSource::Text {
            content: text,
            words: merged_words,
            spans: merged_spans,
            ..
        } = &mut merged.source
        {
            *text = content;
            *merged_words = words;
            *merged_spans = spans;
        }
        self.merged = Some(merged.id);
        let clips = &mut project.tracks[track_index].clips;
        let removed: Vec<Clip> = clips.splice(first..=last, [merged]).collect();
        self.previous = Some((track_index, first, removed));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some((track_index, first, removed)) = self.previous.take() {
            project.tracks[track_index]
                .clips
                .splice(first..=first, removed);
        }
    }
}

#[cfg(test)]
mod tests;
