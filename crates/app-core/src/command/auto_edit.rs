//! Putting an auto edit on the timeline (F4.13, design `auto-highlights-edit.md` §6).

use super::clipboard::{ClipboardContent, ClipboardItem, PasteClips};
use super::clips::media_clip;
use super::remove_ranges::fade_cuts;
use super::{CommandError, HistoryLabel};
use crate::auto_edit::{AutoEditPlan, end_of_main, used_beats};
use crate::beats::BEAT_MARKER_COLOR;
use crate::media::MediaId;
use crate::model::{ClipSource, Marker, Project, TrackId, TrackKind};
use crate::props::Animated;
use crate::time::Time;

/// The volume of the clips under the music, when they are heard.
const QUIET: f32 = 0.2;
/// How long the music fades out when the song goes on after the edit.
const FADE_OUT: Time = Time::from_seconds(1);

/// The edit that puts `plan` at the end of the main track and `music` under it on a new audio track, from its
/// first beat on and with `beats` as beat markers, as one history entry (`autoEdit`). `plan` was made for
/// `project` and the same `beats`.
///
/// Errors: `NothingToEdit` (no segments); `TrackLocked` (the main track); `MediaNotFound`.
pub fn build_auto_edit(
    project: &Project,
    plan: &AutoEditPlan,
    music: MediaId,
    beats: &[Time],
    keep_sound: bool,
) -> Result<PasteClips, CommandError> {
    if plan.segments.is_empty() {
        return Err(CommandError::NothingToEdit);
    }
    let main = project.main().ok_or(CommandError::MainTrack)?;
    if main.locked {
        return Err(CommandError::TrackLocked(main.id));
    }
    let mut items = Vec::with_capacity(plan.segments.len() + 1);
    for segment in &plan.segments {
        let mut clip = media_clip(project, segment.moment.media, segment.duration)?;
        clip.duration = segment.duration;
        if let ClipSource::Media { source_in, .. } = &mut clip.source {
            *source_in = segment.source_in;
        }
        if let Some(audio) = &mut clip.audio {
            audio.volume = Animated::constant(if keep_sound { QUIET } else { 0.0 });
        }
        fade_cuts(&mut clip, true, true);
        items.push(ClipboardItem {
            clip,
            track: main.id,
            kind: main.kind,
            on_main: true,
            offset: segment.start,
        });
    }

    let mut song = media_clip(project, music, plan.duration)?;
    let whole = song.duration;
    let has_beat = plan.bpm.is_some();
    let first = used_beats(beats, whole)
        .first()
        .copied()
        .unwrap_or(Time::ZERO);
    let duration = plan.duration.min(whole - first);
    song.duration = duration;
    if let ClipSource::Media { source_in, .. } = &mut song.source {
        *source_in = first;
    }
    if let Some(audio) = &mut song.audio
        && first + duration < whole
    {
        audio.fade_out = FADE_OUT.min(duration);
    }
    if has_beat {
        song.markers = beats
            .iter()
            .map(|&beat| beat - first)
            .take_while(|&time| time <= duration)
            .map(|time| Marker::new(time, "", BEAT_MARKER_COLOR))
            .collect();
    }
    items.push(ClipboardItem {
        clip: song,
        // No track of the project, so it gets a new one.
        track: TrackId::new(),
        kind: TrackKind::Audio,
        on_main: false,
        offset: Time::ZERO,
    });
    Ok(
        PasteClips::new(ClipboardContent { items }, end_of_main(project))
            .with_label(HistoryLabel::AutoEdit),
    )
}

#[cfg(test)]
mod tests;
