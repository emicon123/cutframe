//! Transitions between adjacent clips (design `effects.md` §4.2, §4.5; task 0550).
//!
//! A transition is stored on the left clip of a cut ([`Clip::transition`]) and centred on the
//! cut: with `a = duration / 2` (floor) and `b = duration - a`, its window is `[c - a, c + b)`
//! where `c` is the left clip's end. Inside the window the left clip continues past its end and
//! the right clip starts before its start (handles, [`Clip::handle_sample_time`]); where the
//! media runs out, the edge frame is held. The timeline never changes length.
//!
//! Invariants ([`Project::validate`](crate::model::Project::validate)): only on video tracks,
//! only where the next clip starts exactly at the left clip's end, a positive duration and, for
//! every clip, the half of its incoming transition after the cut plus the half of its outgoing
//! transition before the cut fit inside it. Commands keep at least [`MIN_TRANSITION_FRAMES`]
//! frames; validation does not check the frame grid, so a frame-rate change never makes a
//! project invalid.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::effects::{EffectRef, ParamValue};
use crate::model::{Clip, Project, Track, TrackKind};
use crate::time::{FrameRate, Time};

/// Commands never make a transition shorter than this many project frames (design §4.5).
pub const MIN_TRANSITION_FRAMES: i64 = 2;

/// The transition from a clip into the next clip of its track (design `effects.md` §4.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Transition {
    /// A package of kind `transition`; whether it is installed is the catalogue's business
    /// (`missing` in the view, bypassed by the renderer: a plain cut).
    pub effect: EffectRef,
    /// The whole window, centred on the cut: [`Transition::before_cut`] before it and
    /// [`Transition::after_cut`] after it.
    pub duration: Time,
    /// Only the values that differ from the manifest default; absent = default. Not animatable:
    /// the progress drives a transition.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, ParamValue>,
}

impl Transition {
    /// `a = floor(duration / 2)`: the part of the window before the cut, inside the left clip.
    pub fn before_cut(&self) -> Time {
        Time(self.duration.flicks().div_euclid(2))
    }

    /// `b = duration - a`: the part of the window after the cut, inside the right clip.
    pub fn after_cut(&self) -> Time {
        self.duration - self.before_cut()
    }

    /// The window `[cut - a, cut + b)` around the cut at `cut` (the left clip's end).
    pub fn window(&self, cut: Time) -> (Time, Time) {
        (cut - self.before_cut(), cut + self.after_cut())
    }
}

/// A transition whose window contains a time, with both sides ([`active_transition`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveTransition<'a> {
    /// The clip the transition is stored on (side A, `src` in the shader).
    pub left: &'a Clip,
    /// The next clip (side B, `src_b`).
    pub right: &'a Clip,
    pub transition: &'a Transition,
    /// The window start, `cut - a`.
    pub start: Time,
    /// `(t - start) / duration`, in `0..1` (design §4.5: `fx.progress`).
    pub progress: f32,
}

/// The transition on video track `track` whose window contains timeline time `t` (the render
/// plan passes the frame start `t_n`), if any. Windows never overlap in a valid project, so at most
/// one is active per track. Each side draws at `t` with [`Clip::handle_sample_time`] and evaluates
/// its properties at [`Clip::handle_local_time`]; animations do not run in the handle (design §4.5).
pub fn active_transition(track: &Track, t: Time) -> Option<ActiveTransition<'_>> {
    if track.kind != TrackKind::Video {
        return None;
    }
    let clips = &track.clips;
    // The clip containing t (or the first one starting after it), and the one before it: the
    // window of a cut lies across the end of its left clip.
    let index = clips.partition_point(|c| c.end() <= t);
    let candidates = [index.checked_sub(1), Some(index)];
    candidates.into_iter().flatten().find_map(|i| {
        let left = clips.get(i)?;
        let right = clips.get(i + 1)?;
        let transition = left.transition.as_ref()?;
        if right.start != left.end() || transition.duration <= Time::ZERO {
            return None;
        }
        let (start, end) = transition.window(left.end());
        if t < start || t >= end {
            return None;
        }
        let progress = (t - start).flicks() as f64 / transition.duration.flicks() as f64;
        Some(ActiveTransition {
            left,
            right,
            transition,
            start,
            progress: (progress as f32).clamp(0.0, 1.0),
        })
    })
}

/// Whether `track.clips[index]` has a cut after it: a video track and a next clip that starts
/// exactly at its end.
pub fn has_cut(track: &Track, index: usize) -> bool {
    track.kind == TrackKind::Video
        && match (track.clips.get(index), track.clips.get(index + 1)) {
            (Some(left), Some(right)) => right.start == left.end(),
            _ => false,
        }
}

/// The longest duration whose halves fit `a_max` before the cut and `b_max` after it:
/// `floor(d / 2) <= a_max` and `ceil(d / 2) <= b_max`.
fn longest(a_max: Time, b_max: Time) -> Time {
    let a = a_max.flicks().max(0);
    let b = b_max.flicks().max(0);
    Time(
        a.saturating_mul(2)
            .saturating_add(1)
            .min(b.saturating_mul(2)),
    )
}

/// `duration` rounded down to whole frames of `frame` flicks.
fn floor_frames(duration: Time, frame: Time) -> Time {
    let frame = frame.flicks().max(1);
    Time(duration.flicks().div_euclid(frame) * frame)
}

/// `duration` rounded to the nearest whole frame (halves up), at least
/// [`MIN_TRANSITION_FRAMES`] frames: what a requested duration becomes before the clamp.
pub fn snap_duration(duration: Time, rate: FrameRate) -> Time {
    let frame = rate.frame_duration().flicks().max(1);
    let frames = (duration.flicks().saturating_add(frame / 2))
        .div_euclid(frame)
        .max(MIN_TRANSITION_FRAMES);
    Time::from_frames(frames, rate)
}

/// The durations a transition out of `track.clips[index]` may have without changing any other
/// transition (design §4.5): from [`MIN_TRANSITION_FRAMES`] frames up to the longest whole-frame
/// duration whose halves fit what the clips leave: `a <= left.duration - left's incoming b` and
/// `b <= right.duration - right's outgoing a`. `None` when there is no cut there or not even the
/// minimum fits (e.g. a one-frame clip).
pub fn allowed_durations(track: &Track, index: usize, rate: FrameRate) -> Option<(Time, Time)> {
    if !has_cut(track, index) {
        return None;
    }
    let left = &track.clips[index];
    let right = &track.clips[index + 1];
    let incoming = index
        .checked_sub(1)
        .filter(|&i| has_cut(track, i))
        .and_then(|i| track.clips[i].transition.as_ref())
        .map_or(Time::ZERO, Transition::after_cut);
    let outgoing = if has_cut(track, index + 1) {
        right
            .transition
            .as_ref()
            .map_or(Time::ZERO, Transition::before_cut)
    } else {
        Time::ZERO
    };
    let frame = rate.frame_duration();
    let max = floor_frames(
        longest(left.duration - incoming, right.duration - outgoing),
        frame,
    );
    let min = Time::from_frames(MIN_TRANSITION_FRAMES, rate);
    (max >= min).then_some((min, max))
}

/// Keeps every transition of `project` valid after an edit changed track contents (design §4.4,
/// "the way `normalize_links` cleans link groups"). Commands run it through
/// [`crate::timeline::finish_tracks`] right before validating their result.
///
/// - A transition whose cut no longer exists is dropped: the clip is not on a video track, is the
///   last clip of its track, or its next clip does not start exactly at its end. The cut is
///   identified by adjacency only: after a ripple delete the left clip keeps its transition into
///   whatever clip now follows it.
/// - Transitions that no longer fit are shortened, per track from left to right: an earlier
///   transition keeps its length and a later one sharing a clip with it gets what is left. A
///   shortened duration is rounded down to whole frames; when that is less than
///   [`MIN_TRANSITION_FRAMES`] frames the transition is dropped.
/// - A transition that fits is never changed (also not one shorter than the minimum after a
///   frame-rate change), so running it on a valid project changes nothing.
pub fn normalize_transitions(project: &mut Project) {
    normalize_tracks(&mut project.tracks, project.settings.frame_rate);
}

/// [`normalize_transitions`] for tracks that are not in a project yet.
pub(crate) fn normalize_tracks(tracks: &mut [Track], rate: FrameRate) {
    for track in tracks {
        normalize_track(track, rate);
    }
}

fn normalize_track(track: &mut Track, rate: FrameRate) {
    for index in 0..track.clips.len() {
        // Checked first: a write ends the sharing of the clip with the project before the edit.
        if track.clips[index].transition.is_some() && !has_cut(track, index) {
            track.clips[index].transition = None;
        }
    }
    let frame = rate.frame_duration();
    let min = Time::from_frames(MIN_TRANSITION_FRAMES, rate);
    let mut incoming = Time::ZERO;
    for index in 0..track.clips.len() {
        let Some(duration) = track.clips[index].transition.as_ref().map(|t| t.duration) else {
            incoming = Time::ZERO;
            continue;
        };
        // The next clip's own transition is later, so it gives way (it is fitted next).
        let max = longest(
            track.clips[index].duration - incoming,
            track.clips[index + 1].duration,
        );
        let clip = &mut track.clips[index];
        if duration > max || duration <= Time::ZERO {
            let shortened = floor_frames(max, frame);
            match &mut clip.transition {
                Some(t) if shortened >= min => t.duration = shortened,
                _ => clip.transition = None,
            }
        }
        incoming = clip
            .transition
            .as_ref()
            .map_or(Time::ZERO, Transition::after_cut);
    }
}

#[cfg(test)]
mod tests;
