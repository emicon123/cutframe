//! Edits made from the analysis of a clip's video (design `motion-analysis.md` §3): splitting it at
//! scene cuts, stabilising it and reframing it.

use super::cut::ensure_unlocked;
use super::markers::clip_mut;
use super::{Batch, Command, CommandError, HistoryLabel, SplitClips};
use crate::model::{Clip, ClipId, Project};
use crate::motion::{MotionPath, Stabilize, StabilizeLevel, steady_range, zoom_for};
use crate::placement::source_size;
use crate::props::{Animated, FitMode, Vec2, VisualProps};
use crate::time::Time;
use crate::tracking::reframe::Reframe;

/// The edit that splits `clip` where its video cuts to another scene, as one history entry, and how
/// many cuts it makes. `cuts` are the media times of the first frame of each new scene. Every split is
/// at the first project frame that shows the other side of the cut; one that would leave a piece
/// shorter than a frame is not made.
///
/// Errors: `ClipNotFound`; `InvalidValue` (not a video clip); `NothingToEdit` (no cut inside).
pub fn split_at_scene_cuts(
    project: &Project,
    clip: ClipId,
    cuts: &[Time],
) -> Result<(Batch, u32), CommandError> {
    let clip = video_clip(project, clip)?;
    let mut times: Vec<Time> = cuts
        .iter()
        .filter_map(|&cut| frame_after_cut(project, clip, cut))
        .collect();
    times.sort_unstable();
    times.dedup();
    if times.is_empty() {
        return Err(CommandError::NothingToEdit);
    }
    let count = u32::try_from(times.len()).unwrap_or(u32::MAX);
    // Last first: the clip to split next is always the left half, which keeps its id.
    let splits = times
        .into_iter()
        .rev()
        .map(|at| Box::new(SplitClips::new(vec![clip.id], at)) as Box<dyn Command>)
        .collect();
    Ok((Batch::new(HistoryLabel::SplitAtSceneCuts, splits), count))
}

/// `id` if it shows a video that can be analysed: not a loop, a freeze frame or a compound.
pub(super) fn video_clip(project: &Project, id: ClipId) -> Result<&Clip, CommandError> {
    let (_, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
    match steady_range(project, clip) {
        Some(_) if clip.source_end().is_some() => Ok(clip),
        _ => Err(CommandError::InvalidValue),
    }
}

/// The start of the first project frame of `clip` that shows the video on the other side of `cut`.
pub(crate) fn frame_after_cut(project: &Project, clip: &Clip, cut: Time) -> Option<Time> {
    let rate = project.settings.frame_rate;
    let frame = rate.frame_duration();
    let at = |k: i64| Time::from_frames(k, rate);
    // Whole frames of the timeline with at least one frame of the clip on both sides.
    let low = (clip.start + frame + (frame - Time(1))).to_frames(rate);
    let high = (clip.end() - frame).to_frames(rate);
    let passed = |k: i64| {
        clip.frame_sample_time(at(k), frame)
            .is_some_and(|shown| (shown >= cut) != clip.reversed())
    };
    // The cut must lie inside: not passed before `low`, passed at `high`.
    let first = clip.frame_sample_time(clip.start, frame)?;
    if low > high || (first >= cut) != clip.reversed() || !passed(high) {
        return None;
    }
    let (mut from, mut to) = (low, high);
    while from < to {
        let mid = from + (to - from) / 2;
        if passed(mid) {
            to = mid;
        } else {
            from = mid + 1;
        }
    }
    Some(at(from))
}

/// Stabilises a clip (`stabilizeClip`). `path` is a new analysis to store: stored paths of the same
/// media inside it go. The zoom is computed for what the clip shows now.
///
/// Errors: `ClipNotFound`; `TrackLocked`; `InvalidValue` (not a video or a freeze frame, a path of
/// other media, an invalid path); `NothingToEdit`.
#[derive(Debug)]
pub struct StabilizeClip {
    clip: ClipId,
    level: StabilizeLevel,
    path: Option<MotionPath>,
    previous: Option<(Option<Stabilize>, Vec<MotionPath>)>,
}

impl StabilizeClip {
    pub fn new(clip: ClipId, level: StabilizeLevel, path: Option<MotionPath>) -> Self {
        Self {
            clip,
            level,
            path,
            previous: None,
        }
    }
}

impl Command for StabilizeClip {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::StabilizeClip
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let before = stabilize_of(project, self.clip)?;
        ensure_unlocked(project, [&self.clip])?;
        let (_, clip) = project
            .clip(self.clip)
            .ok_or(CommandError::ClipNotFound(self.clip))?;
        let (media, range) = steady_range(project, clip).ok_or(CommandError::InvalidValue)?;
        let paths = project.motion_paths.clone();
        if let Some(path) = &self.path {
            if path.media != media || !path.check() {
                return Err(CommandError::InvalidValue);
            }
            project
                .motion_paths
                .retain(|p| p.media != media || !path.covers(&(p.start..p.end)));
            project.motion_paths.push(path.clone());
        }
        let zoom = project
            .clip(self.clip)
            .and_then(|(_, clip)| {
                let (width, height) = source_size(project, clip)?;
                let aspect = f64::from(width.max(1)) / f64::from(height.max(1));
                let path = project.motion_path(clip)?;
                Some(zoom_for(path, &range, self.level, aspect))
            })
            .unwrap_or(1.0);
        let after = Some(Stabilize {
            level: self.level,
            zoom,
        });
        if after == before && project.motion_paths == paths {
            return Err(CommandError::NothingToEdit);
        }
        visual_mut(project, self.clip)?.stabilize = after;
        self.previous = Some((before, paths));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some((stabilize, paths)) = self.previous.take() {
            project.motion_paths = paths;
            if let Ok(visual) = visual_mut(project, self.clip) {
                visual.stabilize = stabilize;
            }
        }
    }
}

/// Turns the stabilisation of a clip off. The stored motion stays, so turning it on again needs no
/// analysis. Errors: `ClipNotFound`, `TrackLocked`, `NothingToEdit`.
#[derive(Debug)]
pub struct RemoveStabilization {
    clip: ClipId,
    previous: Option<Stabilize>,
}

impl RemoveStabilization {
    pub fn new(clip: ClipId) -> Self {
        Self {
            clip,
            previous: None,
        }
    }
}

impl Command for RemoveStabilization {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RemoveStabilization
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let before = stabilize_of(project, self.clip)?.ok_or(CommandError::NothingToEdit)?;
        ensure_unlocked(project, [&self.clip])?;
        visual_mut(project, self.clip)?.stabilize = None;
        self.previous = Some(before);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some(previous), Ok(visual)) = (self.previous.take(), visual_mut(project, self.clip))
        {
            visual.stabilize = Some(previous);
        }
    }
}

fn stabilize_of(project: &Project, id: ClipId) -> Result<Option<Stabilize>, CommandError> {
    let (_, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
    Ok(clip.visual.as_ref().and_then(|v| v.stabilize))
}

fn visual_mut(project: &mut Project, id: ClipId) -> Result<&mut VisualProps, CommandError> {
    clip_mut(project, id)?
        .visual
        .as_mut()
        .ok_or(CommandError::InvalidValue)
}

/// Fills the canvas with clips and moves them so that their subject stays in view (`autoReframe`):
/// `fill`, one scale and new position keys per clip. A clip that is mirrored by its scale stays so.
/// Errors: `ClipNotFound`, `TrackLocked`, `InvalidValue` (no picture), `NothingToEdit`.
#[derive(Debug)]
pub struct AutoReframe {
    clips: Vec<(ClipId, Reframe)>,
    previous: Vec<(ClipId, VisualProps)>,
}

impl AutoReframe {
    pub fn new(clips: Vec<(ClipId, Reframe)>) -> Self {
        Self {
            clips,
            previous: Vec::new(),
        }
    }
}

impl Command for AutoReframe {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::AutoReframe
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let mut updates = Vec::with_capacity(self.clips.len());
        for (id, reframe) in &self.clips {
            let (_, clip) = project.clip(*id).ok_or(CommandError::ClipNotFound(*id))?;
            let visual = clip.visual.as_ref().ok_or(CommandError::InvalidValue)?;
            let sign = visual.scale.at(Time::ZERO);
            let next = VisualProps {
                fit: FitMode::Fill,
                scale: Animated::constant(Vec2 {
                    x: reframe.scale.copysign(sign.x),
                    y: reframe.scale.copysign(sign.y),
                }),
                position: reframe.position.clone(),
                ..visual.clone()
            };
            if next != *visual {
                updates.push((*id, next));
            }
        }
        if updates.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        ensure_unlocked(project, updates.iter().map(|(id, _)| id))?;
        self.previous = updates;
        self.swap(project);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        self.swap(project);
        self.previous.clear();
    }
}

impl AutoReframe {
    /// Exchanges the clips' visual props with those in `previous`.
    fn swap(&mut self, project: &mut Project) {
        for (id, visual) in &mut self.previous {
            if let Ok(current) = visual_mut(project, *id) {
                std::mem::swap(current, visual);
            }
        }
    }
}

#[cfg(test)]
mod tests;
