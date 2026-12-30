//! Putting the chosen parts of a clip on the timeline (F4.12, design `auto-highlights-edit.md` §5).

use super::clipboard::{ClipboardContent, ClipboardItem, PasteClips};
use super::cut::split_clip;
use super::motion::video_clip;
use super::remove_ranges::fade_cuts;
use super::{CommandError, HistoryLabel};
use crate::auto_edit::end_of_main;
use crate::model::{Clip, ClipId, ClipSource, LinkId, Project, TrackKind};
use crate::time::{Time, TimeRange};

/// The edit that adds highlights, and the ids it gives them.
#[derive(Debug)]
pub struct HighlightCopies {
    pub paste: PasteClips,
    /// The new picture clips, one per range in the order the ranges were given.
    pub clips: Vec<ClipId>,
}

/// Copies of the parts `ranges` (from the clip's start) of `clip` at the end of the main track, in
/// time order, as one history entry (`addHighlights`). The clip itself stays as it is. Each copy
/// takes along its part of the sound linked to the clip, linked to it, and of the captions on visible
/// tracks. The copies are named `name 1`, `name 2` and so on.
///
/// Errors: `ClipNotFound`; `TrackLocked` (the main track); `InvalidValue` (not a video clip; no range,
/// or one that is shorter than a frame, outside the clip or over another one).
pub fn copy_highlights(
    project: &Project,
    clip: ClipId,
    ranges: &[TimeRange],
    name: &str,
) -> Result<HighlightCopies, CommandError> {
    let clip = video_clip(project, clip)?;
    let main = project.main().ok_or(CommandError::MainTrack)?;
    let frame = project.settings.frame_rate.frame_duration();
    let mut order: Vec<usize> = (0..ranges.len()).collect();
    order.sort_by_key(|&i| ranges[i].start);
    let overlap = order
        .windows(2)
        .any(|w| ranges[w[1]].start < ranges[w[0]].end);
    let outside = |r: &TimeRange| {
        // The end first: the length of a hostile range could overflow.
        r.start < Time::ZERO || r.end > clip.duration || r.end < r.start || r.end - r.start < frame
    };
    if ranges.is_empty() || overlap || ranges.iter().any(outside) {
        return Err(CommandError::InvalidValue);
    }
    if main.locked {
        return Err(CommandError::TrackLocked(main.id));
    }

    let companions = |from: Time, to: Time| {
        project.tracks.iter().flat_map(move |track| {
            let sound = track.kind == TrackKind::Audio && clip.link.is_some();
            let captions = track.kind == TrackKind::Caption && !track.hidden;
            track
                .clips
                .iter()
                .filter(move |c| c.id != clip.id && ((sound && c.link == clip.link) || captions))
                .filter_map(move |c| Some((track, part(project, c, from, to)?)))
        })
    };
    let mut items = Vec::new();
    // Per picture clip: its place among the items.
    let mut pictures = vec![0; ranges.len()];
    let mut offset = Time::ZERO;
    for (number, &i) in (1..).zip(&order) {
        let (from, to) = (clip.start + ranges[i].start, clip.start + ranges[i].end);
        let link = Some(LinkId::new());
        let mut picture = part(project, clip, from, to).ok_or(CommandError::InvalidValue)?;
        picture.name = format!("{name} {number}");
        picture.link = link;
        pictures[i] = items.len();
        items.push(ClipboardItem {
            offset,
            clip: picture,
            track: main.id,
            kind: main.kind,
            on_main: true,
        });
        for (track, mut clip) in companions(from, to) {
            // A track holds one clip of a link group at most, and there can be many captions.
            clip.link = link.filter(|_| track.kind == TrackKind::Audio);
            items.push(ClipboardItem {
                offset: offset + (clip.start - from),
                clip,
                track: track.id,
                kind: track.kind,
                on_main: false,
            });
        }
        offset = offset + (to - from);
    }
    let paste = PasteClips::new(ClipboardContent { items }, end_of_main(project))
        .with_label(HistoryLabel::AddHighlights);
    let clips = pictures.iter().map(|&i| paste.clip_ids()[i]).collect();
    Ok(HighlightCopies { paste, clips })
}

/// What `clip` shows in `from..to` (timeline time), still at its place; `None` for less than a frame of
/// it, or a caption none of whose words are left.
fn part(project: &Project, clip: &Clip, from: Time, to: Time) -> Option<Clip> {
    let frame = project.settings.frame_rate.frame_duration();
    if clip.end().min(to) - clip.start.max(from) < frame {
        return None;
    }
    let spoken =
        |c: &Clip| matches!(&c.source, ClipSource::Text { words, .. } if !words.is_empty());
    let timed = project.has_timed_source(clip);
    let (cut_start, cut_end) = (clip.start < from, to < clip.end());
    let mut part = clip.clone();
    if cut_end {
        split_clip(&mut part, to, ClipId::new(), timed);
    }
    if cut_start {
        part = split_clip(&mut part, from, ClipId::new(), timed);
    }
    if spoken(clip) && !spoken(&part) {
        return None;
    }
    fade_cuts(&mut part, cut_start, cut_end);
    (part.transition, part.group) = (None, None);
    Some(part)
}

#[cfg(test)]
mod tests;
