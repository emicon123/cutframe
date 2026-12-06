//! In/out/combo animation commands (F2.48-F2.52; design `effects.md` §4.6, task 0580).
//!
//! One command sets a slot to a package and duration (or clears it), the other changes a set
//! slot's duration. Durations are snapped to whole project frames and clamped to at least one
//! frame; a shorter clip does not reject an animation, its windows scale at evaluation instead
//! (§4.6). Both commands record one history entry and are ADR-0006 gestures for a duration drag.

use std::collections::HashSet;

use super::{Command, CommandError, HistoryLabel};
use crate::effects::{AnimationSlot, ClipAnimation, ClipAnimations};
use crate::model::{ClipId, Project};
use crate::time::{FrameRate, Time};

/// Sets or clears one animation slot on every listed clip that draws (`setClipAnimation`).
#[derive(Debug)]
pub struct SetClipAnimation {
    clips: Vec<ClipId>,
    slot: AnimationSlot,
    /// `None` clears the slot; `Some` sets it.
    animation: Option<ClipAnimation>,
    previous: Vec<(ClipId, ClipAnimations)>,
}

impl SetClipAnimation {
    pub fn new(clips: Vec<ClipId>, slot: AnimationSlot, animation: Option<ClipAnimation>) -> Self {
        Self {
            clips,
            slot,
            animation,
            previous: Vec::new(),
        }
    }

    /// The animations each listed clip would get; `PropertyNotApplicable` when none draws.
    fn updates(&self, project: &Project) -> Result<Vec<(ClipId, ClipAnimations)>, CommandError> {
        let rate = project.settings.frame_rate;
        let mut seen = HashSet::new();
        let mut updates = Vec::new();
        let mut applicable = false;
        for &id in &self.clips {
            if !seen.insert(id) {
                continue;
            }
            let (track, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
            if project.tracks[track].locked {
                return Err(CommandError::TrackLocked(project.tracks[track].id));
            }
            // Animations are visual: a clip without `visual` is skipped like a property it lacks.
            if clip.visual.is_none() {
                continue;
            }
            applicable = true;
            let mut animations = clip.animations.clone();
            match &self.animation {
                Some(animation) => {
                    if animation.duration <= Time::ZERO || animation.effect.version == 0 {
                        return Err(CommandError::InvalidValue);
                    }
                    // A combo covers the whole clip, so setting it replaces in/out (and the other
                    // way round), as design §4.6/§6 say; the whole change is one undo step.
                    match self.slot {
                        AnimationSlot::Combo => {
                            animations.r#in = None;
                            animations.out = None;
                        }
                        AnimationSlot::In | AnimationSlot::Out => animations.combo = None,
                    }
                    *animations.slot_mut(self.slot) = Some(ClipAnimation {
                        effect: animation.effect.clone(),
                        duration: snap_duration(animation.duration, rate),
                    });
                }
                None => *animations.slot_mut(self.slot) = None,
            }
            if animations != clip.animations {
                updates.push((id, animations));
            }
        }
        if !applicable {
            return Err(CommandError::PropertyNotApplicable);
        }
        Ok(updates)
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }
}

impl Command for SetClipAnimation {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetClipAnimation
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap_animations(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap_animations(project, std::mem::take(&mut self.previous));
    }
}

/// Changes the duration of one set slot on every listed clip (`setClipAnimationDuration`). The
/// duration is absolute, so a gesture's updates re-apply it rather than adding.
#[derive(Debug)]
pub struct SetClipAnimationDuration {
    clips: Vec<ClipId>,
    slot: AnimationSlot,
    duration: Time,
    previous: Vec<(ClipId, ClipAnimations)>,
}

impl SetClipAnimationDuration {
    pub fn new(clips: Vec<ClipId>, slot: AnimationSlot, duration: Time) -> Self {
        Self {
            clips,
            slot,
            duration,
            previous: Vec::new(),
        }
    }

    /// The animations each listed clip with the slot would get; clips without it are skipped and
    /// `PropertyNotApplicable` is returned when none has it.
    fn updates(&self, project: &Project) -> Result<Vec<(ClipId, ClipAnimations)>, CommandError> {
        let rate = project.settings.frame_rate;
        let duration = snap_duration(self.duration, rate);
        let mut seen = HashSet::new();
        let mut updates = Vec::new();
        let mut applicable = false;
        for &id in &self.clips {
            if !seen.insert(id) {
                continue;
            }
            let (track, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
            if project.tracks[track].locked {
                return Err(CommandError::TrackLocked(project.tracks[track].id));
            }
            let Some(animation) = clip.animations.slot(self.slot) else {
                continue;
            };
            applicable = true;
            if animation.duration == duration {
                continue;
            }
            let mut animations = clip.animations.clone();
            if let Some(animation) = animations.slot_mut(self.slot) {
                animation.duration = duration;
            }
            updates.push((id, animations));
        }
        if !applicable {
            return Err(CommandError::PropertyNotApplicable);
        }
        Ok(updates)
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }
}

impl Command for SetClipAnimationDuration {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetClipAnimationDuration
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap_animations(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap_animations(project, std::mem::take(&mut self.previous));
    }
}

/// `duration` rounded to the nearest whole frame, at least one frame.
fn snap_duration(duration: Time, rate: FrameRate) -> Time {
    let frame = rate.frame_duration().flicks().max(1);
    let frames = (duration.flicks() + frame / 2).div_euclid(frame).max(1);
    Time::from_frames(frames, rate)
}

/// Swaps `updates` into their clips; returns the animations they replaced (for `revert`, which
/// swaps them back).
fn swap_animations(
    project: &mut Project,
    updates: Vec<(ClipId, ClipAnimations)>,
) -> Vec<(ClipId, ClipAnimations)> {
    updates
        .into_iter()
        .map(|(id, animations)| {
            let clip = project
                .tracks
                .iter_mut()
                .flat_map(|track| track.clips.iter_mut())
                .find(|clip| clip.id == id)
                .expect("listed clip exists");
            (id, std::mem::replace(&mut clip.animations, animations))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;
    use crate::effects::{EffectId, EffectRef};
    use crate::model::Rgba8;

    fn effect(id: &str) -> EffectRef {
        EffectRef {
            id: EffectId::from_str(id).unwrap(),
            version: 1,
        }
    }

    fn project_with_card(duration: i64) -> (Project, ClipId) {
        let mut project = Project::new("Test");
        project.magnetic = false;
        let clip = crate::Clip::color("Card", Time::ZERO, Time(duration), Rgba8::BLACK);
        let id = clip.id;
        project.tracks[0].clips = vec![clip];
        (project, id)
    }

    fn animations(project: &Project) -> &ClipAnimations {
        &project.tracks[0].clips[0].animations
    }

    const FRAME: i64 = 23_520_000;

    fn animation(id: &str, duration: i64) -> ClipAnimation {
        ClipAnimation {
            effect: effect(id),
            duration: Time(duration),
        }
    }

    #[test]
    fn sets_and_clears_a_slot_as_one_history_entry() {
        let (mut project, clip) = project_with_card(1_000);
        let mut set = SetClipAnimation::new(
            vec![clip],
            AnimationSlot::In,
            Some(animation("fade-in", FRAME)),
        );
        assert!(set.changes(&project).unwrap());
        set.apply(&mut project).unwrap();
        assert_eq!(
            animations(&project).r#in.as_ref().unwrap().duration,
            Time(FRAME)
        );
        set.revert(&mut project);
        assert!(animations(&project).is_empty());

        let mut clear = SetClipAnimation::new(vec![clip], AnimationSlot::In, None);
        assert!(!clear.changes(&project).unwrap());
        assert_eq!(clear.apply(&mut project), Ok(()));
    }

    #[test]
    fn snaps_durations_to_whole_frames_and_at_least_one() {
        let (mut project, clip) = project_with_card(1_000);
        // 30 fps: one frame is 23_520_000 flicks.
        let mut set = SetClipAnimation::new(
            vec![clip],
            AnimationSlot::Out,
            Some(animation("fade-out", 23_520_000 + 1)),
        );
        set.apply(&mut project).unwrap();
        assert_eq!(
            animations(&project).out.as_ref().unwrap().duration,
            Time(23_520_000)
        );

        let mut tiny = SetClipAnimation::new(
            vec![clip],
            AnimationSlot::Out,
            Some(animation("fade-out", 0)),
        );
        assert_eq!(tiny.apply(&mut project), Err(CommandError::InvalidValue));
        let mut zero = SetClipAnimationDuration::new(vec![clip], AnimationSlot::Out, Time::ZERO);
        zero.apply(&mut project).unwrap();
        assert_eq!(
            animations(&project).out.as_ref().unwrap().duration,
            Time(23_520_000)
        );
    }

    #[test]
    fn setting_a_combo_clears_in_and_out_and_vice_versa() {
        let (mut project, clip) = project_with_card(1_000);
        let mut set_in = SetClipAnimation::new(
            vec![clip],
            AnimationSlot::In,
            Some(animation("fade-in", FRAME)),
        );
        set_in.apply(&mut project).unwrap();
        let mut set_out = SetClipAnimation::new(
            vec![clip],
            AnimationSlot::Out,
            Some(animation("fade-out", FRAME)),
        );
        set_out.apply(&mut project).unwrap();

        let mut set_combo = SetClipAnimation::new(
            vec![clip],
            AnimationSlot::Combo,
            Some(animation("ken-burns", FRAME)),
        );
        set_combo.apply(&mut project).unwrap();
        let combo = animations(&project);
        assert!(
            combo.r#in.is_none() && combo.out.is_none(),
            "combo replaces in/out"
        );
        assert!(combo.combo.is_some());
        set_combo.revert(&mut project);
        let restored = animations(&project);
        assert!(restored.r#in.is_some() && restored.out.is_some() && restored.combo.is_none());

        // Setting in again clears the combo.
        let mut set_in = SetClipAnimation::new(
            vec![clip],
            AnimationSlot::In,
            Some(animation("fade-in", FRAME)),
        );
        set_in.apply(&mut project).unwrap();
        set_combo.apply(&mut project).unwrap();
        set_in.apply(&mut project).unwrap();
        let animations = animations(&project);
        assert!(animations.combo.is_none(), "in replaces the combo");
        assert!(animations.r#in.is_some());
    }

    #[test]
    fn clips_without_visual_are_skipped() {
        let mut project = Project::new("Test");
        let mut clip = crate::Clip::color("Card", Time::ZERO, Time(1_000), Rgba8::BLACK);
        clip.visual = None;
        let id = clip.id;
        project.tracks[0].clips = vec![clip];
        let mut command = SetClipAnimation::new(
            vec![id],
            AnimationSlot::In,
            Some(animation("fade-in", FRAME)),
        );
        assert_eq!(
            command.apply(&mut project),
            Err(CommandError::PropertyNotApplicable)
        );
    }

    #[test]
    fn duration_command_skips_clips_without_the_slot() {
        let (mut project, clip) = project_with_card(1_000);
        let mut missing =
            SetClipAnimationDuration::new(vec![clip], AnimationSlot::Combo, Time(FRAME));
        assert_eq!(
            missing.apply(&mut project),
            Err(CommandError::PropertyNotApplicable)
        );
        let mut set_in = SetClipAnimation::new(
            vec![clip],
            AnimationSlot::In,
            Some(animation("fade-in", FRAME)),
        );
        set_in.apply(&mut project).unwrap();
        let mut duration =
            SetClipAnimationDuration::new(vec![clip], AnimationSlot::In, Time(2 * FRAME));
        duration.apply(&mut project).unwrap();
        assert_eq!(
            animations(&project).r#in.as_ref().unwrap().duration,
            Time(2 * FRAME)
        );
        duration.revert(&mut project);
        assert_eq!(
            animations(&project).r#in.as_ref().unwrap().duration,
            Time(FRAME)
        );
    }
}
