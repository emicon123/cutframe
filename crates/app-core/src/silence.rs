//! Finding the pauses of a talking head (design `speech-tools.md` §4.1, §4.3): which tracks can
//! hold speech, and the quiet spans of a loudness envelope. The engine measures the envelope.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::command::cut_scope;
use crate::model::{ClipId, LinkId, Project, Track, TrackId, TrackKind};
use crate::time::{FLICKS_PER_SECOND, FrameRate, Time, TimeRange};

/// A track that can be searched for speech.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SpeechTrack {
    pub track: TrackId,
    /// The main track is always cut together with this one: it is the main track, or linked to it.
    pub forces_main: bool,
    pub is_default: bool,
}

/// Whether the clips of `track` can be heard.
fn audible(track: &Track) -> bool {
    !track.muted && track.volume > 0.0
}

/// The clips heard for `track`: its own clips and the ones linked to its clips (detached sound),
/// as far as they make sound on a track that can be heard. In track order.
pub fn speech_clips(project: &Project, track: TrackId) -> Vec<ClipId> {
    let links: HashSet<LinkId> = project
        .track(track)
        .into_iter()
        .flat_map(|t| t.clips.iter().filter_map(|c| c.link))
        .collect();
    project
        .tracks
        .iter()
        .filter(|t| audible(t))
        .flat_map(|t| t.clips.iter().map(move |c| (t.id, c)))
        .filter(|(on, c)| *on == track || c.link.is_some_and(|l| links.contains(&l)))
        .filter(|(_, c)| c.audio.is_some())
        .map(|(_, c)| c.id)
        .collect()
}

/// The video and audio tracks with at least one of [`speech_clips`], in track order. The default
/// one is the main track, else the topmost audio track, else the first.
pub fn speech_tracks(project: &Project) -> Vec<SpeechTrack> {
    let listed: Vec<&Track> = project
        .tracks
        .iter()
        .filter(|t| matches!(t.kind, TrackKind::Video | TrackKind::Audio))
        .filter(|t| !speech_clips(project, t.id).is_empty())
        .collect();
    let default = listed
        .iter()
        .find(|t| t.id == project.main_track)
        .or_else(|| listed.iter().find(|t| t.kind == TrackKind::Audio))
        .or(listed.first())
        .map(|t| t.id);
    listed
        .iter()
        .map(|t| SpeechTrack {
            track: t.id,
            forces_main: cut_scope(project, &[t.id])
                .is_ok_and(|scope| scope.contains(&project.main_track)),
            is_default: Some(t.id) == default,
        })
        .collect()
}

/// The length one value of an envelope covers: 10 ms.
pub const ENVELOPE_WINDOW: Time = Time(FLICKS_PER_SECOND / 100);
/// The level of silence in an envelope, in dBFS.
pub const ENVELOPE_FLOOR_DB: f32 = -90.0;

/// A louder run shorter than this many windows (60 ms) between two real pauses is a click, not
/// speech.
const MIN_LOUD: usize = 6;
/// How long the quiet on both sides of a click must be, in windows (100 ms). The burst of a final
/// "k" or "t" follows a shorter closure, so it stays.
const CLICK_QUIET: usize = 10;

/// What counts as a pause.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SilenceSettings {
    /// Louder windows are speech; dBFS, -80..=-10.
    pub threshold_db: f32,
    /// Shorter pauses stay; 100 ms..=10 s.
    pub min_silence: Time,
    /// Kept next to speech on both sides; 0..=1 s.
    pub padding: Time,
}

impl SilenceSettings {
    /// Whether every value is in its range.
    pub fn is_valid(&self) -> bool {
        let second = Time::from_seconds(1);
        (-80.0..=-10.0).contains(&self.threshold_db)
            && (Time(FLICKS_PER_SECOND / 10)..=Time::from_seconds(10)).contains(&self.min_silence)
            && (Time::ZERO..=second).contains(&self.padding)
    }
}

/// The pauses of `envelope` (levels in dBFS per [`ENVELOPE_WINDOW`] from time 0) as sorted ranges
/// of whole frames (design §4.3). `covered` are the sorted, merged spans of the speech clips: time
/// outside them is never a pause.
pub fn detect_silences(
    envelope: &[f32],
    covered: &[TimeRange],
    settings: &SilenceSettings,
    frame_rate: FrameRate,
) -> Vec<TimeRange> {
    let frame = frame_rate.frame_duration().flicks();
    let padding = settings.padding;
    let mut silences = Vec::new();
    let mut spans = covered;
    for quiet in quiet_runs(envelope, settings.threshold_db) {
        while let [first, rest @ ..] = spans
            && first.end <= quiet.start
        {
            spans = rest;
        }
        for span in spans.iter().take_while(|s| s.start < quiet.end) {
            let mut start = quiet.start.max(span.start);
            let mut end = quiet.end.min(span.end);
            if end - start < settings.min_silence {
                continue;
            }
            // Speech borders the pause where the quiet does not reach the edge of the span.
            if quiet.start > span.start {
                start = start + padding;
            }
            if quiet.end < span.end {
                end = end - padding;
            }
            let start = Time(-(-start.flicks()).div_euclid(frame) * frame);
            let end = Time(end.flicks().div_euclid(frame) * frame);
            if start < end {
                silences.push(TimeRange::new(start, end));
            }
        }
    }
    silences
}

/// The spans without a window above `threshold`, clicks counted as quiet. The last one is open: it
/// goes on after the envelope.
fn quiet_runs(envelope: &[f32], threshold: f32) -> Vec<TimeRange> {
    // Alternating runs as (loud, length).
    let mut runs: Vec<(bool, usize)> = Vec::new();
    for &level in envelope {
        let loud = level > threshold;
        match runs.last_mut() {
            Some((last, length)) if *last == loud => *length += 1,
            _ => runs.push((loud, 1)),
        }
    }
    let long_quiet = |i: Option<usize>| {
        let run = i.and_then(|i| runs.get(i));
        run.is_some_and(|&(_, length)| length >= CLICK_QUIET)
    };
    let window = |i: usize| Time(ENVELOPE_WINDOW.flicks() * i as i64);
    let mut quiet: Vec<TimeRange> = Vec::new();
    let mut at = 0;
    for (i, &(loud, length)) in runs.iter().enumerate() {
        let click =
            loud && length < MIN_LOUD && long_quiet(i.checked_sub(1)) && long_quiet(Some(i + 1));
        let end = at + length;
        if !loud || click {
            match quiet.last_mut() {
                Some(last) if last.end == window(at) => last.end = window(end),
                _ => quiet.push(TimeRange::new(window(at), window(end))),
            }
        }
        at = end;
    }
    let end = window(at);
    match quiet.last_mut() {
        Some(last) if last.end == end => last.end = Time(i64::MAX),
        _ => quiet.push(TimeRange::new(end, Time(i64::MAX))),
    }
    quiet
}

/// A threshold between the noise and the speech of `envelope` in the `covered` spans, in whole dB
/// (design §4.3).
pub fn suggest_threshold(envelope: &[f32], covered: &[TimeRange]) -> f32 {
    let window = ENVELOPE_WINDOW.flicks();
    let mut levels: Vec<f32> = Vec::new();
    for span in covered {
        let index = |t: Time| usize::try_from(t.flicks() / window).unwrap_or(0);
        let from = index(span.start).min(envelope.len());
        let to = index(span.end + Time(window - 1)).clamp(from, envelope.len());
        let heard = envelope[from..to].iter().copied();
        levels.extend(heard.filter(|level| *level > ENVELOPE_FLOOR_DB));
    }
    if levels.is_empty() {
        return -45.0;
    }
    levels.sort_unstable_by(f32::total_cmp);
    let percentile = |p: usize| levels[(levels.len() - 1) * p / 100];
    let (noise, speech) = (percentile(10), percentile(90));
    let threshold = if speech - noise >= 10.0 {
        noise + 0.35 * (speech - noise)
    } else {
        speech - 20.0
    };
    threshold.clamp(-60.0, -25.0).round()
}

#[cfg(test)]
mod tests;
