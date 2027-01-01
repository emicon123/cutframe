//! Which frame rate the footage on the timeline has, whether it suits the project's, and a project
//! that takes the rate of its first video (design `project-lifecycle.md` §12).

use std::collections::HashMap;

use crate::command::{Batch, Command, CommandError, SetProjectSettings};
use crate::media::{MediaAsset, MediaId, MediaKind};
use crate::model::{Clip, ClipSource, Project, ProjectSettings, TimelineRef, TrackKind};
use crate::time::{FrameRate, Rational, Speed, Time, TimeRange};

/// The rates the project settings offer, slowest first.
pub const COMMON_RATES: [FrameRate; 7] = [
    FrameRate::NTSC_24,
    FrameRate::FPS_24,
    FrameRate::FPS_25,
    FrameRate::NTSC_30,
    FrameRate::FPS_30,
    FrameRate::FPS_50,
    FrameRate::FPS_60,
];

/// How far, as a part of it, a measured rate may be from a common one: half the distance between 24
/// and 25. The average rate of phone footage is never exact.
const COMMON_TOLERANCE: f64 = 0.02;
/// How far the ratio of two rates may be from a whole number, as a part of it: 30 in 29.97 is 0.001.
const SUITS_TOLERANCE: f64 = 0.002;

/// The nearest common rate within 2 %, else `None`.
pub fn common_rate(rate: Rational) -> Option<FrameRate> {
    let rate = rate.as_f64();
    let off = |common: &FrameRate| (rate / common.as_f64() - 1.0).abs();
    COMMON_RATES
        .into_iter()
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .filter(|common| off(common) <= COMMON_TOLERANCE)
}

/// The common rate of a video; `None` for images, audio, animated stills and video without one (slow
/// motion above 60 fps, 15 fps, a phone average between two rates).
pub fn footage_rate(asset: &MediaAsset) -> Option<FrameRate> {
    if asset.kind != MediaKind::Video || asset.info.animated {
        return None;
    }
    common_rate(asset.info.video.as_ref()?.frame_rate?)
}

/// Every frame is shown equally often (or every n-th one is): the rates are whole multiples, where
/// 29.97 counts as 30 and 23.976 as 24.
pub fn suits(footage: FrameRate, project: FrameRate) -> bool {
    let (a, b) = (footage.as_f64(), project.as_f64());
    let ratio = a.max(b) / a.min(b);
    (ratio - ratio.round()).abs() <= SUITS_TOLERANCE * ratio
}

/// Timeline time per footage rate, in order of first appearance (tracks from the top, clips in time
/// order).
///
/// Counted are clips of video media on visible video tracks, forwards or backwards, at normal speed;
/// inside a compound at normal speed, the part its clip uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FootageRates(Vec<(FrameRate, Time)>);

impl FootageRates {
    /// `root` is the whole project, not an open compound clip.
    pub fn of(root: &Project) -> Self {
        let rates: HashMap<MediaId, FrameRate> = root
            .media
            .iter()
            .filter_map(|asset| Some((asset.id, footage_rate(asset)?)))
            .collect();
        let mut found = Self::default();
        if !rates.is_empty() {
            found.add_timeline(root.timeline(), None, &rates);
        }
        found
    }

    /// Adds the clips of `timeline`, or the parts of them inside `window`.
    fn add_timeline(
        &mut self,
        timeline: TimelineRef<'_>,
        window: Option<TimeRange>,
        rates: &HashMap<MediaId, FrameRate>,
    ) {
        let tracks = timeline.tracks.iter();
        for track in tracks.filter(|t| t.kind == TrackKind::Video && !t.hidden) {
            for clip in &track.clips {
                let used = TimeRange::new(
                    window.map_or(clip.start, |w| w.start.max(clip.start)),
                    window.map_or(clip.end(), |w| w.end.min(clip.end())),
                );
                if used.start < used.end {
                    self.add_clip(clip, used, rates);
                }
            }
        }
    }

    /// Adds the part `used` (timeline time) of `clip`.
    fn add_clip(&mut self, clip: &Clip, used: TimeRange, rates: &HashMap<MediaId, FrameRate>) {
        match &clip.source {
            ClipSource::Media {
                media,
                speed: Speed::NORMAL,
                curve: None,
                ..
            } => {
                if let Some(&rate) = rates.get(media) {
                    self.add(rate, used.end - used.start);
                }
            }
            ClipSource::Compound {
                timeline,
                source_in,
                speed: Speed::NORMAL,
                reverse,
                curve: None,
            } => {
                let inside = if *reverse {
                    TimeRange::new(
                        *source_in + (clip.end() - used.end),
                        *source_in + (clip.end() - used.start),
                    )
                } else {
                    TimeRange::new(
                        *source_in + (used.start - clip.start),
                        *source_in + (used.end - clip.start),
                    )
                };
                self.add_timeline(timeline.view(), Some(inside), rates);
            }
            _ => {}
        }
    }

    fn add(&mut self, rate: FrameRate, time: Time) {
        match self.0.iter_mut().find(|(known, _)| *known == rate) {
            Some((_, sum)) => *sum = *sum + time,
            None => self.0.push((rate, time)),
        }
    }

    /// The rate with the most time; the first one on a tie.
    pub fn longest(&self) -> Option<FrameRate> {
        // `max_by_key` takes the last of equals.
        let longest = self.0.iter().rev().max_by_key(|(_, time)| *time);
        longest.map(|(rate, _)| *rate)
    }

    /// The rates that do not suit `rate`, longest first.
    pub fn unsuited(&self, rate: FrameRate) -> Vec<FrameRate> {
        let mut unsuited: Vec<_> = self.0.iter().filter(|(r, _)| !suits(*r, rate)).collect();
        unsuited.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
        unsuited.into_iter().map(|(rate, _)| *rate).collect()
    }

    /// The longest unsuited rate, if it has more time than all the footage that suits `rate`.
    pub fn mismatch(&self, rate: FrameRate) -> Option<FrameRate> {
        let longest = *self.unsuited(rate).first()?;
        let suited = self.0.iter().filter(|(r, _)| suits(*r, rate));
        let suited = suited.fold(Time::ZERO, |sum, (_, time)| sum + *time);
        let time = self.0.iter().find(|(r, _)| *r == longest)?.1;
        (time > suited).then_some(longest)
    }
}

/// What [`match_first_footage`] made.
#[derive(Debug)]
pub struct FirstFootage<T> {
    /// Ready to execute on the project it was made for.
    pub command: Box<dyn Command>,
    /// What `build` gave with it.
    pub value: T,
    /// The rate the command sets the project to.
    pub matched: Option<FrameRate>,
}

/// The edit `build` makes, with the rate change in front of it when it puts the first footage on an
/// empty timeline and that footage does not suit the project: one history entry with the label of the
/// edit.
///
/// `build` may run twice, the second time on the project with the new rate, so it does all its rounding
/// to frames from the project it is given.
pub fn match_first_footage<T, E: From<CommandError>>(
    root: &Project,
    build: impl Fn(&Project) -> Result<(Box<dyn Command>, T), E>,
) -> Result<FirstFootage<T>, E> {
    let (mut command, value) = build(root)?;
    let unmatched = |command, value| FirstFootage {
        command,
        value,
        matched: None,
    };
    if root.clips().next().is_some() {
        return Ok(unmatched(command, value));
    }
    let mut trial = root.clone();
    command.apply(&mut trial)?;
    let footage = FootageRates::of(&trial).longest();
    command.revert(&mut trial);
    let Some(rate) = footage.filter(|&rate| !suits(rate, root.settings.frame_rate)) else {
        return Ok(unmatched(command, value));
    };
    let settings = ProjectSettings {
        frame_rate: rate,
        ..root.settings
    };
    trial.settings = settings;
    let (command, value) = build(&trial)?;
    let commands = vec![
        Box::new(SetProjectSettings::new(settings)) as Box<dyn Command>,
        command,
    ];
    Ok(FirstFootage {
        command: Box::new(Batch::new(commands[1].label(), commands)),
        value,
        matched: Some(rate),
    })
}

#[cfg(test)]
mod tests;
