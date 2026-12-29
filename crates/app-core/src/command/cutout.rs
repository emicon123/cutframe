//! Cutout commands (design `local-cutout.md` §3): what a clip's matte shows and the brush marks that
//! correct it. Background removal itself is the effect package [`crate::effects::CUTOUT`], so it is
//! turned on and off with the effect commands; [`SetCutoutSubject`] can add it in the same step.

use super::markers::clip_mut;
use super::{Command, CommandError, HistoryLabel};
use crate::cutout::{CutoutMark, CutoutSubject, MAX_CUTOUT_MARKS};
use crate::effects::{
    EffectInstance, EffectInstanceId, EffectRef, EffectSettings, derive_instance_id,
};
use crate::model::{Clip, ClipId, Project};
use crate::props::Vec2;
use crate::time::Time;
use crate::tracking::ANALYSIS_STEP;

/// Sets what the matte of a clip shows (`setCutoutSubject`, history `SetCutout`). With
/// `remove_background` (the handler's [`EffectRef`] of the `cutout` package) it also adds an
/// instance of it, first in the stack, unless the clip has one.
///
/// Errors: `ClipNotFound`; `TrackLocked`; `PropertyNotApplicable` (a clip that does not draw);
/// `InvalidValue` (a subject the clip cannot have, [`Project::cutout_fits`], or effect version 0);
/// `NothingToEdit`.
#[derive(Debug)]
pub struct SetCutoutSubject {
    clip: ClipId,
    subject: CutoutSubject,
    remove_background: Option<EffectRef>,
    seed: EffectInstanceId,
    previous: Option<(CutoutSubject, Vec<EffectInstance>)>,
}

impl SetCutoutSubject {
    pub fn new(clip: ClipId, subject: CutoutSubject, remove_background: Option<EffectRef>) -> Self {
        Self {
            clip,
            subject,
            remove_background,
            seed: EffectInstanceId::new(),
            previous: None,
        }
    }

    /// The id a new `cutout` instance gets, fixed at construction so redo recreates it.
    pub fn instance_id(&self) -> EffectInstanceId {
        derive_instance_id(self.clip, self.seed)
    }
}

impl Command for SetCutoutSubject {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetCutout
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let clip = cutout_clip(project, self.clip)?;
        let bad_effect = self
            .remove_background
            .as_ref()
            .is_some_and(|e| e.version == 0);
        if bad_effect || !project.cutout_fits(clip, &self.subject) {
            return Err(CommandError::InvalidValue);
        }
        let added = self
            .remove_background
            .as_ref()
            .filter(|e| clip.effects.iter().all(|own| own.effect.id != e.id))
            .map(|e| {
                EffectInstance::new(self.instance_id(), e.clone(), &EffectSettings::default())
            });
        // A background removal that is switched off goes on again, with its settings.
        let off = self.remove_background.as_ref().and_then(|e| {
            let mut own = clip.effects.iter();
            own.position(|own| own.effect.id == e.id && !own.enabled)
        });
        if added.is_none() && off.is_none() && clip.cutout() == Some(&self.subject) {
            return Err(CommandError::NothingToEdit);
        }
        let clip = clip_mut(project, self.clip)?;
        let effects = clip.effects.clone();
        if let Some(instance) = added {
            clip.effects.insert(0, instance);
        } else if let Some(instance) = off.and_then(|i| clip.effects.get_mut(i)) {
            instance.enabled = true;
        }
        let subject = std::mem::replace(subject_mut(clip)?, self.subject.clone());
        self.previous = Some((subject, effects));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let (Some((subject, effects)), Ok(clip)) =
            (self.previous.take(), clip_mut(project, self.clip))
        {
            clip.effects = effects;
            if let Ok(own) = subject_mut(clip) {
                *own = subject;
            }
        }
    }
}

/// Adds one brush stroke to an object cutout (`addCutoutMarks`, history `CutoutMarks`): `points` of
/// the upright source picture (0..1, y down) as the clip shows it at timeline time `at`, stored
/// relative to the object's box at that moment.
///
/// Errors: `ClipNotFound`; `TrackLocked`; `PropertyNotApplicable` (a clip that does not draw);
/// `NothingToEdit` (no points); `InvalidValue` (a people subject, `at` outside the clip or the time
/// the object was tracked, a point further than one box length from the box, more than
/// [`MAX_CUTOUT_MARKS`] marks together).
#[derive(Debug)]
pub struct AddCutoutMarks {
    clip: ClipId,
    at: Time,
    points: Vec<Vec2>,
    keep: bool,
    /// How many marks `apply` added.
    added: usize,
}

impl AddCutoutMarks {
    pub fn new(clip: ClipId, at: Time, points: Vec<Vec2>, keep: bool) -> Self {
        Self {
            clip,
            at,
            points,
            keep,
            added: 0,
        }
    }

    fn marks(&self, project: &Project) -> Result<Vec<CutoutMark>, CommandError> {
        let clip = cutout_clip(project, self.clip)?;
        if self.points.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        let subject = clip.cutout().ok_or(CommandError::PropertyNotApplicable)?;
        let region = subject
            .region()
            .and_then(|id| project.tracked_region(id))
            .ok_or(CommandError::InvalidValue)?;
        // The frame on screen, not `at` itself: that is where the user painted.
        let frame = project.settings.frame_rate.frame_duration();
        let time = clip
            .frame_sample_time(self.at, frame)
            .ok_or(CommandError::InvalidValue)?;
        // Frames are sampled at their centre, so the last tracked one is asked for a little late.
        let slack = Time::from_flicks(ANALYSIS_STEP.flicks() / 2);
        let (first, last) = region.track.span();
        if time < first - slack || time > last + slack {
            return Err(CommandError::InvalidValue);
        }
        let (center, size) = region.track.value_at(time);
        let marks: Vec<CutoutMark> = self
            .points
            .iter()
            .map(|p| CutoutMark {
                at: Vec2 {
                    x: (p.x - center.x) / size.x + 0.5,
                    y: (p.y - center.y) / size.y + 0.5,
                },
                keep: self.keep,
            })
            .collect();
        if marks.len() + subject.marks().len() > MAX_CUTOUT_MARKS
            || !marks.iter().all(CutoutMark::is_valid)
        {
            return Err(CommandError::InvalidValue);
        }
        Ok(marks)
    }
}

impl Command for AddCutoutMarks {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::CutoutMarks
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let new = self.marks(project)?;
        let own = marks_mut(project, self.clip)?;
        self.added = new.len();
        own.extend(new);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Ok(own) = marks_mut(project, self.clip) {
            own.truncate(own.len().saturating_sub(self.added));
        }
        self.added = 0;
    }
}

/// Removes every brush mark of an object cutout (`clearCutoutMarks`, history `CutoutMarks`).
///
/// Errors: `ClipNotFound`; `TrackLocked`; `PropertyNotApplicable` (a clip that does not draw);
/// `NothingToEdit` (no marks, or a people subject).
#[derive(Debug)]
pub struct ClearCutoutMarks {
    clip: ClipId,
    removed: Vec<CutoutMark>,
}

impl ClearCutoutMarks {
    pub fn new(clip: ClipId) -> Self {
        Self {
            clip,
            removed: Vec::new(),
        }
    }
}

impl Command for ClearCutoutMarks {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::CutoutMarks
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        if cutout_clip(project, self.clip)?
            .cutout()
            .is_none_or(|subject| subject.marks().is_empty())
        {
            return Err(CommandError::NothingToEdit);
        }
        self.removed = std::mem::take(marks_mut(project, self.clip)?);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Ok(own) = marks_mut(project, self.clip) {
            *own = std::mem::take(&mut self.removed);
        }
    }
}

/// The clip `id`, if it draws and its track is unlocked.
fn cutout_clip(project: &Project, id: ClipId) -> Result<&Clip, CommandError> {
    let (track, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
    let track = &project.tracks[track];
    if track.locked {
        return Err(CommandError::TrackLocked(track.id));
    }
    if clip.visual.is_none() {
        return Err(CommandError::PropertyNotApplicable);
    }
    Ok(clip)
}

fn subject_mut(clip: &mut Clip) -> Result<&mut CutoutSubject, CommandError> {
    let visual = clip.visual.as_mut();
    visual
        .map(|v| &mut v.cutout)
        .ok_or(CommandError::PropertyNotApplicable)
}

/// The marks of the object cutout of clip `id`; `InvalidValue` for a people subject.
fn marks_mut(project: &mut Project, id: ClipId) -> Result<&mut Vec<CutoutMark>, CommandError> {
    match subject_mut(clip_mut(project, id)?)? {
        CutoutSubject::Object { marks, .. } => Ok(marks),
        CutoutSubject::People => Err(CommandError::InvalidValue),
    }
}

#[cfg(test)]
mod tests;
