//! A first cut of selected media to a song (F4.13, design `auto-highlights-edit.md` §6): which part of
//! which video or photo is shown from beat to beat. Pure and deterministic;
//! [`crate::command::build_auto_edit`] puts the plan on the timeline.

use std::collections::VecDeque;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::beats::tempo;
use crate::command::round_to_frame;
use crate::media::{MediaAsset, MediaId, MediaKind};
use crate::model::{Clip, Project};
use crate::moments::{Footage, Sample};
use crate::time::{FLICKS_PER_SECOND, Time};

/// Distance of the cuts of a song without a beat, times the beats of a cut.
const GRID: Time = Time(FLICKS_PER_SECOND / 2);
/// Beats from one cut to the next.
const EVERY: [usize; 5] = [1, 2, 4, 8, 16];

/// How often the edit cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum AutoEditPace {
    /// About every second.
    Fast,
    /// About every 2 s.
    Medium,
    /// About every 4 s.
    Slow,
}

impl AutoEditPace {
    fn seconds(self) -> f64 {
        match self {
            Self::Fast => 1.0,
            Self::Medium => 2.0,
            Self::Slow => 4.0,
        }
    }
}

/// A moment of a medium, named by the picture it was chosen for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MomentRef {
    pub media: MediaId,
    /// Media time of the picture; 0 for a photo.
    pub sample: Time,
}

/// What the user asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AutoEditSettings {
    pub pace: AutoEditPace,
    /// At most this long, 1 s..=60 min; `None`: the whole song.
    pub length: Option<Time>,
    /// The clips are heard quietly under the music instead of not at all.
    pub keep_sound: bool,
    /// Moments the user does not want.
    pub excluded: Vec<MomentRef>,
}

impl AutoEditSettings {
    pub fn is_valid(&self) -> bool {
        let lengths = Time::from_seconds(1)..=Time::from_seconds(60 * 60);
        self.length.is_none_or(|length| lengths.contains(&length))
    }
}

/// One clip of the edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AutoEditSegment {
    pub moment: MomentRef,
    /// Media time of its first frame; 0 for photos.
    pub source_in: Time,
    /// From the start of the edit.
    pub start: Time,
    pub duration: Time,
}

/// Why a medium is not in the edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum UnusedReason {
    /// Offline or damaged.
    Unreadable,
    /// Black, empty or blurred.
    NoGoodPicture,
    /// No scene lasts a beat.
    TooShort,
    /// The edit was full before its turn.
    NoRoom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct UnusedMedia {
    pub media: MediaId,
    pub reason: UnusedReason,
}

/// The edit as it would be made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AutoEditPlan {
    /// One after the other, without gaps.
    pub segments: Vec<AutoEditSegment>,
    pub duration: Time,
    /// `None`: the song has no steady beat, so the cuts are at even distances.
    pub bpm: Option<f32>,
    /// There is not enough good footage for the length.
    pub ends_early: bool,
    pub unused: Vec<UnusedMedia>,
}

/// One of the selected media and what it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub media: MediaId,
    /// `None`: it cannot be read.
    pub footage: Option<Footage>,
}

/// A part of a medium that can be shown.
#[derive(Debug, Clone, Copy)]
struct Moment {
    sample: Time,
    rating: f32,
    source_in: Time,
    /// How long it lasts when that is shorter than some distance of two cuts.
    room: Option<Time>,
}

/// The beats an edit to `beats` of a song uses: the song's own, or an even grid when there are fewer than two.
pub(crate) fn used_beats(beats: &[Time], song: Time) -> Vec<Time> {
    if beats.len() >= 2 {
        return beats.to_vec();
    }
    (0..=song.flicks() / GRID.flicks())
        .map(|i| Time(i * GRID.flicks()))
        .collect()
}

/// Where the main track ends: the edit is put there.
pub(crate) fn end_of_main(project: &Project) -> Time {
    project
        .main()
        .and_then(|main| main.clips.iter().map(Clip::end).max())
        .unwrap_or(Time::ZERO)
}

/// The best cut of `material`, in its order, to `beats` (song time, in order) of `music`. Every cut lies
/// on the project frame nearest its beat.
pub fn plan_auto_edit(
    project: &Project,
    material: &[Material],
    beats: &[Time],
    music: MediaId,
    settings: &AutoEditSettings,
) -> AutoEditPlan {
    let song = project
        .media_asset(music)
        .and_then(|m| m.info.duration)
        .unwrap_or(Time::ZERO);
    let bpm = tempo(beats);
    let beats = used_beats(beats, song);
    let at = end_of_main(project);
    let marks = marks(project, at, &beats, settings.length);
    let last = marks.len() - 1;
    let every = every(&beats, settings.pace);
    let steps = |n: usize| marks.windows(n + 1).map(move |w| w[n] - w[0]);
    let longest = steps(every.min(last)).max().unwrap_or(Time::ZERO);
    let beat = steps(1).min().unwrap_or(Time::ZERO);
    let frame = project.settings.frame_rate.frame_duration();

    let mut unused = Vec::new();
    // Per medium with moments: its moments, best first.
    let mut queues: Vec<(MediaId, VecDeque<Moment>)> = Vec::new();
    for item in material {
        let excluded: Vec<Time> = settings
            .excluded
            .iter()
            .filter(|m| m.media == item.media)
            .map(|m| m.sample)
            .collect();
        let found = match (&item.footage, project.media_asset(item.media)) {
            (Some(footage), Some(asset)) => {
                moments(asset, footage, longest, beat, frame, &excluded)
            }
            _ => Err(UnusedReason::Unreadable),
        };
        match found {
            Ok(moments) => queues.push((item.media, moments.into())),
            Err(reason) => unused.push(UnusedMedia {
                media: item.media,
                reason,
            }),
        }
    }
    let offered: Vec<bool> = queues.iter().map(|(_, q)| !q.is_empty()).collect();

    // (index of the medium, its moment, first and last mark)
    let mut placed: Vec<(usize, Moment, usize, usize)> = Vec::new();
    let mut too_short = vec![false; queues.len()];
    let mut from = 0;
    while from < last {
        let mut turn: Vec<usize> = (0..queues.len())
            .filter(|&i| !queues[i].1.is_empty())
            .collect();
        if turn.is_empty() {
            break;
        }
        let left = (last - from).div_ceil(every);
        if turn.len() > left {
            turn.sort_by(|&a, &b| queues[b].1[0].rating.total_cmp(&queues[a].1[0].rating));
            turn.truncate(left);
            turn.sort_unstable();
        }
        for i in turn {
            let Some(moment) = queues[i].1.pop_front() else {
                continue;
            };
            let mut to = (from + every).min(last);
            if let Some(room) = moment.room {
                while to > from && marks[to] - marks[from] > room {
                    to -= 1;
                }
            }
            if to == from {
                too_short[i] = from < last;
                continue;
            }
            placed.push((i, moment, from, to));
            from = to;
        }
    }

    for (i, (media, _)) in queues.iter().enumerate() {
        let places: Vec<usize> = (0..placed.len()).filter(|&p| placed[p].0 == i).collect();
        if places.is_empty() && offered[i] {
            unused.push(UnusedMedia {
                media: *media,
                reason: if too_short[i] {
                    UnusedReason::TooShort
                } else {
                    UnusedReason::NoRoom
                },
            });
        }
        let mut moments: Vec<Moment> = places.iter().map(|&p| placed[p].1).collect();
        moments.sort_by_key(|m| m.source_in);
        for (place, moment) in places.into_iter().zip(moments) {
            placed[place].1 = moment;
        }
    }
    let order = |media: MediaId| material.iter().position(|m| m.media == media);
    unused.sort_by_key(|u| order(u.media));

    AutoEditPlan {
        segments: placed
            .into_iter()
            .map(|(i, moment, first, end)| AutoEditSegment {
                moment: MomentRef {
                    media: queues[i].0,
                    sample: moment.sample,
                },
                source_in: moment.source_in,
                start: marks[first] - at,
                duration: marks[end] - marks[first],
            })
            .collect(),
        duration: marks[from] - at,
        bpm,
        ends_early: from < last,
        unused,
    }
}

/// The timeline times of the beats within `length` when the first one is at `at`: each on the frame
/// nearest the beat itself, so nothing adds up. Never empty; beats less than a frame apart count once.
fn marks(project: &Project, at: Time, beats: &[Time], length: Option<Time>) -> Vec<Time> {
    let frame = project.settings.frame_rate.frame_duration();
    let mut marks = vec![at];
    let Some(&first) = beats.first() else {
        return marks;
    };
    for &beat in &beats[1..] {
        if length.is_some_and(|length| beat - first > length) {
            break;
        }
        let mark = round_to_frame(at + beat - first, frame);
        if mark - marks[marks.len() - 1] >= frame {
            marks.push(mark);
        }
    }
    marks
}

/// How many beats a cut lasts at `pace`: the number whose length is nearest, by ratio.
fn every(beats: &[Time], pace: AutoEditPace) -> usize {
    let beat = tempo(beats).map_or(GRID.as_seconds_f64(), |bpm| 60.0 / f64::from(bpm));
    let off = |n: usize| (n as f64 * beat / pace.seconds()).ln().abs();
    EVERY
        .into_iter()
        .min_by(|&a, &b| off(a).total_cmp(&off(b)))
        .unwrap_or(1)
}

/// The moments of a medium, best first, for cuts up to `longest` apart. Empty when the user excluded them
/// all.
fn moments(
    asset: &MediaAsset,
    footage: &Footage,
    longest: Time,
    beat: Time,
    frame: Time,
    excluded: &[Time],
) -> Result<Vec<Moment>, UnusedReason> {
    if asset.kind == MediaKind::Image || asset.info.animated {
        // Shown for as long as needed.
        let sample = footage.samples.first().ok_or(UnusedReason::Unreadable)?;
        let photo = Moment {
            sample: sample.time,
            rating: sample.rating.unwrap_or(0.0),
            source_in: Time::ZERO,
            room: None,
        };
        let wanted = !excluded.contains(&sample.time);
        return Ok(wanted.then_some(photo).into_iter().collect());
    }
    let scenes: Vec<Range<Time>> = footage.scenes().collect();
    let good = |range: &Range<Time>| {
        let samples = footage.samples_in(range);
        !samples.is_empty() && samples.iter().all(|s| s.rating.is_some())
    };
    // The part around a sample, inside its scene.
    let window = |sample: &Sample| {
        let i = scenes.partition_point(|s| s.end <= sample.time);
        let scene = scenes.get(i).filter(|s| s.end - s.start >= longest)?;
        let start = sample.time - Time(longest.flicks() / 2);
        let start = start.clamp(scene.start, scene.end - longest);
        let window = start..start + longest;
        good(&window).then_some(window)
    };
    let mut windows: Vec<(f32, Time, Range<Time>)> = footage
        .samples
        .iter()
        .filter_map(|s| Some((s.rating?, s.time, window(s)?)))
        .collect();
    windows.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    if !windows.is_empty() {
        // Samples as far apart as the cuts all count, though rounding to frames makes a cut a little longer.
        let overlap =
            |a: &Range<Time>, b: &Range<Time>| a.start + frame < b.end && b.start + frame < a.end;
        // Excluded parts stay taken, so another moment is not the same shot.
        windows.sort_by_key(|(_, sample, _)| !excluded.contains(sample));
        let mut taken: Vec<(f32, Time, Range<Time>)> = Vec::new();
        for window in windows {
            if excluded.contains(&window.1) || !taken.iter().any(|t| overlap(&t.2, &window.2)) {
                taken.push(window);
            }
        }
        // Then each starts where the one before it ends, at the earliest, so nothing is shown twice. Of
        // two that do not fit their scene like that, the better one stays.
        taken.sort_by_key(|(_, _, window)| window.start);
        let mut apart: Vec<(f32, Time, Range<Time>)> = Vec::new();
        for (rating, sample, window) in taken {
            loop {
                let start = apart
                    .last()
                    .map_or(window.start, |l| l.2.end.max(window.start));
                let moved = start..start + longest;
                let inside = scenes
                    .iter()
                    .any(|s| s.start <= window.start && moved.end <= s.end);
                if start == window.start || (inside && moved.contains(&sample) && good(&moved)) {
                    apart.push((rating, sample, moved));
                    break;
                }
                if apart.last().is_some_and(|l| l.0 >= rating) {
                    break;
                }
                apart.pop();
            }
        }
        apart.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let moments = apart
            .into_iter()
            .filter(|(_, sample, _)| !excluded.contains(sample))
            .map(|(rating, sample, window)| Moment {
                sample,
                rating,
                source_in: window.start,
                room: None,
            })
            .collect();
        return Ok(moments);
    }

    // Only short scenes: the longest good one.
    let length = |r: &Range<Time>| r.end - r.start;
    let scene = scenes
        .iter()
        .rev()
        .filter(|s| good(s))
        .max_by_key(|s| length(s));
    let Some(scene) = scene else {
        let long = scenes.iter().any(|s| length(s) >= longest);
        let rated = footage.samples.iter().any(|s| s.rating.is_some());
        return Err(if long || !rated {
            UnusedReason::NoGoodPicture
        } else {
            UnusedReason::TooShort
        });
    };
    if length(scene) < beat {
        return Err(UnusedReason::TooShort);
    }
    let best = footage
        .samples_in(scene)
        .iter()
        .rev()
        .filter_map(|s| Some((s.rating?, s.time)))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    Ok(best
        .filter(|(_, sample)| !excluded.contains(sample))
        .map(|(rating, sample)| Moment {
            sample,
            rating,
            source_in: scene.start,
            room: Some(length(scene)),
        })
        .into_iter()
        .collect())
}

#[cfg(test)]
mod tests;
