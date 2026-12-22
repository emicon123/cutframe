//! Speed, speed curves and reverse of media clips (design `clip-speed-audio.md` §3.4,
//! `compound-group-speed-curves.md` §3.3).
//!
//! All work on a copy of the project and swap the tracks in only when the result is valid, so a
//! failed apply changes nothing.

use super::cut::ensure_unlocked;
use super::{Command, CommandError, HistoryLabel};
use crate::media::MediaKind;
use crate::model::{Clip, ClipId, ClipSource, Project, Track, TrackId};
use crate::speed_curve::{CurvePoint, SpeedCurve, SpeedCurveChoice, curve_points_valid};
use crate::time::{MAX_IPC_FLICKS, Speed, Time, saturate};
use crate::timeline::{
    Follow, IdPool, expand_links, follow_main, main_changed, remap_keyframes, repack_main,
    retime_keyframes, scale_keyframes,
};

/// The video and audio media clips among `clips` and their linked members, in track order then
/// clip order. Fails with [`CommandError::NothingToEdit`] for no clips,
/// [`CommandError::ClipNotFound`], [`CommandError::PropertyNotApplicable`] when none is a video
/// or audio media clip (images, freeze, colour and text clips are skipped) and
/// [`CommandError::TrackLocked`] when one of them is on a locked track.
fn targets(project: &Project, clips: &[ClipId]) -> Result<Vec<ClipId>, CommandError> {
    if clips.is_empty() {
        return Err(CommandError::NothingToEdit);
    }
    let targets: Vec<ClipId> = expand_links(project, clips)?
        .into_iter()
        .filter(|&id| {
            project.clip(id).is_some_and(|(_, clip)| match clip.source {
                ClipSource::Media {
                    media, loop_len, ..
                } => {
                    loop_len.is_none()
                        && project
                            .media_asset(media)
                            .is_some_and(|m| m.kind != MediaKind::Image)
                }
                _ => false,
            })
        })
        .collect();
    if targets.is_empty() {
        return Err(CommandError::PropertyNotApplicable);
    }
    ensure_unlocked(project, &targets)?;
    Ok(targets)
}

fn clip_mut(project: &mut Project, id: ClipId) -> &mut Clip {
    project
        .tracks
        .iter_mut()
        .flat_map(|t| t.clips.iter_mut())
        .find(|c| c.id == id)
        .expect("target exists")
}

/// Whether two clips of `track` overlap.
fn overlaps(track: &Track) -> bool {
    track.clips.windows(2).any(|w| w[0].end() > w[1].start)
}

/// The timing [`retimed`] gives its targets.
#[derive(Debug)]
enum Timing {
    Constant(Speed),
    /// Checked points ([`curve_points_valid`]).
    Curve(Vec<CurvePoint>),
}

impl Timing {
    /// `clip` (video or audio media) with this timing over the same used source range, its start
    /// kept: the new source and duration. `None` when it has the timing already.
    fn of(&self, clip: &Clip) -> Result<Option<(ClipSource, Time)>, CommandError> {
        let mut source = clip.source.clone();
        let ClipSource::Media {
            source_in,
            speed,
            reverse,
            curve,
            ..
        } = &mut source
        else {
            return Ok(None);
        };
        let span = clip.source_span();
        let (duration, used) = match self {
            Self::Constant(new) => {
                if *speed == *new && curve.is_none() {
                    return Ok(None);
                }
                *speed = *new;
                *curve = None;
                let duration = new.timeline_floor(span);
                (duration, new.source_ceil(duration))
            }
            Self::Curve(points) => {
                if curve.is_some() && *curve == SpeedCurve::build(points, clip.duration) {
                    return Ok(None);
                }
                let (new, duration) = fit_curve(points, span).ok_or(CommandError::InvalidValue)?;
                let used = new.advance(duration - Time(1)) + Time(1);
                *speed = Speed::NORMAL;
                *curve = Some(new);
                (duration, used)
            }
        };
        if *reverse {
            // The top of the range, the first frame shown, stays.
            *source_in = *source_in + span - used;
        }
        Ok(Some((source, duration)))
    }
}

/// The curve through `points` over the longest clip (to within a few flicks) whose used source
/// stays within `span`, and that clip's duration (design `compound-group-speed-curves.md` §3.3).
/// `None` when the clip would be too short for the points.
fn fit_curve(points: &[CurvePoint], span: Time) -> Option<(SpeedCurve, Time)> {
    let last = i128::from(points.last()?.speed.percent());
    // Twice the area under the points: mean speed x 2 x FULL.
    let area: i128 = points
        .windows(2)
        .map(|w| {
            i128::from(w[0].speed.percent() + w[1].speed.percent()) * i128::from(w[1].x - w[0].x)
        })
        .sum();
    let guess = i128::from(span.flicks()) * 200 * i128::from(CurvePoint::FULL) / area;
    let mut duration = Time(saturate(guess).min(MAX_IPC_FLICKS));
    loop {
        if duration <= Time::ZERO {
            return None;
        }
        let curve = SpeedCurve::build(points, duration)?;
        let excess = curve.advance(duration - Time(1)) + Time(1) - span;
        if excess <= Time::ZERO {
            return Some((curve, duration));
        }
        let cut = (i128::from(excess.flicks()) * 100 + last - 1) / last;
        duration = duration - Time(saturate(cut).max(1));
    }
}

/// Whether giving `clips` the timing would change anything. Fails with the target errors.
fn changes(project: &Project, clips: &[ClipId], timing: &Timing) -> Result<bool, CommandError> {
    for id in targets(project, clips)? {
        if let Some((_, clip)) = project.clip(id)
            && timing.of(clip)?.is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `project` with `timing` on `clips` and their linked members: the shared body of
/// [`SetClipSpeed`] and [`SetSpeedCurve`], which document the rules.
fn retimed(
    project: &Project,
    clips: &[ClipId],
    timing: &Timing,
    track_ids: &mut IdPool<TrackId>,
) -> Result<Project, CommandError> {
    let targets = targets(project, clips)?;
    let frame = project.settings.frame_rate.frame_duration();
    let mut next = project.clone();
    for &id in &targets {
        let clip = clip_mut(&mut next, id);
        let Some((source, duration)) = timing.of(clip)? else {
            continue;
        };
        if duration <= Time::ZERO || (duration < frame && duration < clip.duration) {
            return Err(CommandError::InvalidValue);
        }
        let old = clip.clone();
        clip.source = source;
        clip.duration = duration;
        if old.curve().is_some() || clip.curve().is_some() {
            remap_keyframes(clip, &old);
        } else {
            scale_keyframes(clip, old.duration);
        }
        retime_keyframes(clip, Time::ZERO);
    }
    let main = next.main_index().ok_or(CommandError::MainTrack)?;
    if !next.magnetic && overlaps(&next.tracks[main]) {
        return Err(CommandError::Overlap);
    }
    repack_main(&mut next);
    if main_changed(project, &next) {
        // Targets follow too: the sound of a later main clip moves with it, and a sped-up
        // overlay stays over its moment of the main track.
        follow_main(
            project,
            &mut next,
            Follow {
                moved: &[],
                delete_inside: false,
                track_ids,
            },
        )?;
    }
    if next.tracks.iter().any(overlaps) {
        return Err(CommandError::Overlap);
    }
    crate::timeline::finish_tracks(&mut next)?;
    Ok(next)
}

/// Sets a constant speed for clips and their linked members (`setClipSpeed`, an ADR-0006 gesture
/// for the slider; design `clip-speed-audio.md` §3.4). It removes a speed curve.
///
/// Targets the video and audio media clips among them. Per target the start (unless the main
/// track moves it) and the used source range stay and the duration becomes
/// `floor(span x 100 / speed)`; a reversed clip keeps the top
/// of its range, so its first frame stays. Fades shrink to fit. On the magnetic main track the
/// later clips ripple, and the clips on other tracks follow the main track (§3.7), so B-roll stays
/// over the same content moment of a sped-up clip.
///
/// Fails, changing nothing, with the errors of the target rules (no target:
/// [`CommandError::PropertyNotApplicable`]), [`CommandError::InvalidValue`] when a target would
/// get shorter than one project frame, [`CommandError::Overlap`] when a target off the magnetic
/// main track would overlap a clip on its track, and [`CommandError::InvalidResult`]. A speed
/// every target already has changes nothing ([`SetClipSpeed::changes`]).
#[derive(Debug)]
pub struct SetClipSpeed {
    clips: Vec<ClipId>,
    timing: Timing,
    track_ids: IdPool<TrackId>,
    previous: Option<Vec<Track>>,
}

impl SetClipSpeed {
    pub fn new(clips: Vec<ClipId>, speed: Speed) -> Self {
        Self {
            clips,
            timing: Timing::Constant(speed),
            track_ids: IdPool::default(),
            previous: None,
        }
    }

    /// Whether applying to `project` would change anything. Fails with the target errors.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        changes(project, &self.clips, &self.timing)
    }
}

impl Command for SetClipSpeed {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetClipSpeed
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.track_ids.rewind();
        let next = retimed(project, &self.clips, &self.timing, &mut self.track_ids)?;
        self.previous = Some(std::mem::replace(&mut project.tracks, next.tracks));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(tracks) = self.previous.take() {
            project.tracks = tracks;
        }
    }
}

/// Gives clips and their linked members a speed curve (`setSpeedCurve`, an ADR-0006 gesture; design
/// `compound-group-speed-curves.md` §3.3), with the targets, the rules and the errors of
/// [`SetClipSpeed`]. The curve spans the whole clip: its start and used source range stay and the
/// duration becomes the range divided by the curve's mean speed (short of it by a few flicks at
/// most, so the range never grows). Keyframes and markers stay on their content.
///
/// Points that are not a curve ([`curve_points_valid`]) fail with [`CommandError::InvalidValue`].
/// A curve every target already has changes nothing ([`SetSpeedCurve::changes`]).
#[derive(Debug)]
pub struct SetSpeedCurve {
    clips: Vec<ClipId>,
    timing: Timing,
    track_ids: IdPool<TrackId>,
    previous: Option<Vec<Track>>,
}

impl SetSpeedCurve {
    pub fn new(clips: Vec<ClipId>, choice: &SpeedCurveChoice) -> Result<Self, CommandError> {
        let points = choice.points();
        if !curve_points_valid(&points) {
            return Err(CommandError::InvalidValue);
        }
        Ok(Self {
            clips,
            timing: Timing::Curve(points),
            track_ids: IdPool::default(),
            previous: None,
        })
    }

    /// Whether applying to `project` would change anything. Fails with the target errors.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        changes(project, &self.clips, &self.timing)
    }
}

impl Command for SetSpeedCurve {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetSpeedCurve
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        self.track_ids.rewind();
        let next = retimed(project, &self.clips, &self.timing, &mut self.track_ids)?;
        self.previous = Some(std::mem::replace(&mut project.tracks, next.tracks));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(tracks) = self.previous.take() {
            project.tracks = tracks;
        }
    }
}

/// Turns reverse playback of clips and their linked members on or off (`setClipReverse`).
///
/// Targets the video and audio media clips among them, with the rules and errors of
/// [`SetClipSpeed`]. Start, duration and the used source range stay; nothing ripples or follows.
/// A value every target already has changes nothing ([`SetClipReverse::changes`]).
#[derive(Debug)]
pub struct SetClipReverse {
    clips: Vec<ClipId>,
    reverse: bool,
    previous: Option<Vec<Track>>,
}

impl SetClipReverse {
    pub fn new(clips: Vec<ClipId>, reverse: bool) -> Self {
        Self {
            clips,
            reverse,
            previous: None,
        }
    }

    /// Whether applying to `project` would change anything. Fails with the target errors.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        let targets = targets(project, &self.clips)?;
        Ok(targets.iter().any(|&id| {
            project
                .clip(id)
                .is_some_and(|(_, c)| c.reversed() != self.reverse)
        }))
    }
}

impl Command for SetClipReverse {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetClipReverse
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let targets = targets(project, &self.clips)?;
        let mut next = project.clone();
        for id in targets {
            if let ClipSource::Media { reverse, .. } = &mut clip_mut(&mut next, id).source {
                *reverse = self.reverse;
            }
        }
        crate::timeline::finish_tracks(&mut next)?;
        self.previous = Some(std::mem::replace(&mut project.tracks, next.tracks));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(tracks) = self.previous.take() {
            project.tracks = tracks;
        }
    }
}

#[cfg(test)]
mod tests;
