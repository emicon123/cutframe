//! Transition commands (F2.21-F2.27; design `effects.md` §4.4, §4.5, task 0550).
//!
//! `apply` stays catalogue-free (design §4.4): the IPC handler looks the package up and passes the
//! [`EffectRef`], its default duration and parameter defaults. Every command fails on a locked
//! track with `TrackLocked`, records one history entry, and swaps whole transitions so `revert`
//! restores them exactly. Durations are rounded to whole project frames, at least
//! [`MIN_TRANSITION_FRAMES`](crate::transition::MIN_TRANSITION_FRAMES), and clamped so no other transition has to change
//! ([`allowed_durations`]).

use std::collections::{BTreeMap, HashSet};

use super::{Command, CommandError, HistoryLabel};
use crate::effects::{EffectId, EffectRef, ParamValue};
use crate::model::{ClipId, Project};
use crate::time::Time;
use crate::transition::{Transition, allowed_durations, snap_duration};

/// New transitions, by clip.
type Updates = Vec<(ClipId, Option<Transition>)>;

/// Swaps `updates` into their clips; returns what they replaced (for `revert`).
fn swap(project: &mut Project, updates: Updates) -> Updates {
    updates
        .into_iter()
        .map(|(id, transition)| {
            let clip = project
                .tracks
                .iter_mut()
                .flat_map(|t| t.clips.iter_mut())
                .find(|c| c.id == id)
                .expect("updates name clips of this project");
            (id, std::mem::replace(&mut clip.transition, transition))
        })
        .collect()
}

/// `(track index, clip index)` of every listed clip, deduplicated, in timeline order (track,
/// then clip), so neighbouring transitions set by one command clamp deterministically.
fn positions(project: &Project, clips: &[ClipId]) -> Result<Vec<(usize, usize)>, CommandError> {
    if clips.is_empty() {
        return Err(CommandError::NothingToEdit);
    }
    let mut seen = HashSet::new();
    let mut positions = Vec::new();
    for &id in clips {
        if !seen.insert(id) {
            continue;
        }
        let (track, _) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
        let index = project.tracks[track]
            .clips
            .iter()
            .position(|c| c.id == id)
            .expect("the clip is on its track");
        positions.push((track, index));
    }
    positions.sort_unstable();
    Ok(positions)
}

fn locked(project: &Project, track: usize) -> Result<(), CommandError> {
    let track = &project.tracks[track];
    if track.locked {
        Err(CommandError::TrackLocked(track.id))
    } else {
        Ok(())
    }
}

fn finite(value: &ParamValue) -> bool {
    match value {
        ParamValue::Number(n) => n.is_finite(),
        ParamValue::Point(p) => p.x.is_finite() && p.y.is_finite(),
        _ => true,
    }
}

/// The package [`SetTransition`] puts on cuts, with what the handler read from its manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionChoice {
    /// The package at its installed version.
    pub effect: EffectRef,
    /// The manifest's `defaultDurationMs` as time; rounded to frames and clamped on apply.
    pub default_duration: Time,
    /// The parameters every transition set gets, sparse (the handler checked them against the
    /// manifest and dropped default values). `None` keeps the replaced transition's parameters
    /// when it is the same package and starts from the defaults otherwise; `Some` replaces them,
    /// so "apply to all cuts" copies the source's parameters in the same history entry.
    pub params: Option<BTreeMap<String, ParamValue>>,
}

/// Sets, replaces or removes the transition on the cut after each listed clip (`setTransition`;
/// F2.21, F2.25 "apply to all cuts" passes every left clip of a track).
///
/// - **Set** (`choice` is `Some`): a clip on a video track whose next clip starts exactly at its
///   end gets the package. The duration is `duration` if given, else the replaced transition's,
///   else the package default; rounded to whole frames (at least two) and clamped to what the
///   two clips leave next to their other transitions. The parameters are `choice.params` if
///   given; otherwise replacing with the same package keeps its parameters and another package
///   starts from its defaults. Clips without such a cut, or where
///   not even two frames fit, are skipped.
/// - **Remove** (`choice` is `None`): clips with a transition lose it; others are skipped.
///
/// Fails, changing nothing, with `NothingToEdit` (no clips), `ClipNotFound`, `InvalidValue` (a
/// version below 1, a duration that is not positive or a parameter that is not finite), `TrackLocked` (a clip it applies to is on
/// a locked track) and `PropertyNotApplicable` when it applies to none of the clips.
#[derive(Debug)]
pub struct SetTransition {
    clips: Vec<ClipId>,
    choice: Option<TransitionChoice>,
    duration: Option<Time>,
    previous: Updates,
}

impl SetTransition {
    pub fn new(
        clips: Vec<ClipId>,
        choice: Option<TransitionChoice>,
        duration: Option<Time>,
    ) -> Self {
        Self {
            clips,
            choice,
            duration,
            previous: Vec::new(),
        }
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }

    fn updates(&self, project: &Project) -> Result<Updates, CommandError> {
        let positions = positions(project, &self.clips)?;
        if let Some(choice) = &self.choice {
            let bad_duration = [Some(choice.default_duration), self.duration]
                .into_iter()
                .flatten()
                .any(|d| d <= Time::ZERO);
            let bad_params = choice
                .params
                .as_ref()
                .is_some_and(|params| !params.values().all(finite));
            if choice.effect.version == 0 || bad_duration || bad_params {
                return Err(CommandError::InvalidValue);
            }
        }
        let rate = project.settings.frame_rate;
        // Later clips clamp against the transitions set before them, so work on a copy.
        let mut next = project.clone();
        let mut applicable = false;
        let mut updates = Vec::new();
        for (track, index) in positions {
            let clip = &next.tracks[track].clips[index];
            let transition = match &self.choice {
                None => {
                    if clip.transition.is_none() {
                        continue;
                    }
                    None
                }
                Some(choice) => {
                    let Some((min, max)) = allowed_durations(&next.tracks[track], index, rate)
                    else {
                        continue;
                    };
                    let old = clip.transition.as_ref();
                    let wanted = self
                        .duration
                        .or(old.map(|t| t.duration))
                        .unwrap_or(choice.default_duration);
                    let params = match &choice.params {
                        Some(params) => params.clone(),
                        None => old
                            .filter(|t| t.effect.id == choice.effect.id)
                            .map(|t| t.params.clone())
                            .unwrap_or_default(),
                    };
                    Some(Transition {
                        effect: choice.effect.clone(),
                        duration: snap_duration(wanted, rate).clamp(min, max),
                        params,
                    })
                }
            };
            applicable = true;
            locked(&next, track)?;
            let clip = &mut next.tracks[track].clips[index];
            if clip.transition != transition {
                clip.transition = transition.clone();
                updates.push((clip.id, transition));
            }
        }
        if !applicable {
            return Err(CommandError::PropertyNotApplicable);
        }
        Ok(updates)
    }
}

impl Command for SetTransition {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetTransition
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap(project, std::mem::take(&mut self.previous));
    }
}

/// Changes the duration of the transition after `clip` (`setTransitionDuration`, F2.24): an
/// ADR-0006 gesture for dragging its edges, so the duration is absolute. Rounded to whole frames
/// and clamped to [`MIN_TRANSITION_FRAMES`](crate::transition::MIN_TRANSITION_FRAMES)..=the longest duration that fits without changing
/// another transition ([`allowed_durations`]).
///
/// Fails with `ClipNotFound`, `InvalidValue` (a duration that is not positive),
/// `PropertyNotApplicable` (the clip has no transition), `TrackLocked`, and `InvalidValue` when
/// not even the minimum fits any more (only after a frame-rate change).
#[derive(Debug)]
pub struct SetTransitionDuration {
    clip: ClipId,
    duration: Time,
    previous: Updates,
}

impl SetTransitionDuration {
    pub fn new(clip: ClipId, duration: Time) -> Self {
        Self {
            clip,
            duration,
            previous: Vec::new(),
        }
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }

    fn updates(&self, project: &Project) -> Result<Updates, CommandError> {
        if self.duration <= Time::ZERO {
            return Err(CommandError::InvalidValue);
        }
        let [(track, index)] = positions(project, &[self.clip])?[..] else {
            unreachable!("one clip gives one position");
        };
        let clip = &project.tracks[track].clips[index];
        let Some(old) = &clip.transition else {
            return Err(CommandError::PropertyNotApplicable);
        };
        locked(project, track)?;
        let rate = project.settings.frame_rate;
        let (min, max) = allowed_durations(&project.tracks[track], index, rate)
            .ok_or(CommandError::InvalidValue)?;
        let duration = snap_duration(self.duration, rate).clamp(min, max);
        if duration == old.duration {
            return Ok(Vec::new());
        }
        Ok(vec![(
            clip.id,
            Some(Transition {
                duration,
                ..old.clone()
            }),
        )])
    }
}

impl Command for SetTransitionDuration {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetTransitionDuration
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap(project, std::mem::take(&mut self.previous));
    }
}

/// Sets one parameter of the transitions after the listed clips (`setTransitionParam`, F2.27):
/// an ADR-0006 gesture for sliders, with the absolute value. Stored sparse: a value equal to the
/// package default ([`SetTransitionParam::with_defaults`]) removes the entry. Clips without a
/// transition are skipped. The handler checks the value against each manifest; here only
/// finiteness is checked.
///
/// Fails with `NothingToEdit`, `ClipNotFound`, `InvalidValue` (a non-finite value),
/// `TrackLocked` and `PropertyNotApplicable` (no listed clip has a transition).
#[derive(Debug)]
pub struct SetTransitionParam {
    clips: Vec<ClipId>,
    param: String,
    value: ParamValue,
    /// The parameter's default per package.
    defaults: BTreeMap<EffectId, ParamValue>,
    previous: Updates,
}

impl SetTransitionParam {
    pub fn new(clips: Vec<ClipId>, param: String, value: ParamValue) -> Self {
        Self {
            clips,
            param,
            value,
            defaults: BTreeMap::new(),
            previous: Vec::new(),
        }
    }

    /// The parameter's manifest default per package: a value equal to it is not stored.
    pub fn with_defaults(mut self, defaults: BTreeMap<EffectId, ParamValue>) -> Self {
        self.defaults = defaults;
        self
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }

    fn updates(&self, project: &Project) -> Result<Updates, CommandError> {
        if !finite(&self.value) {
            return Err(CommandError::InvalidValue);
        }
        let mut applicable = false;
        let mut updates = Vec::new();
        for (track, index) in positions(project, &self.clips)? {
            let clip = &project.tracks[track].clips[index];
            let Some(old) = &clip.transition else {
                continue;
            };
            applicable = true;
            locked(project, track)?;
            let mut transition = old.clone();
            if self.defaults.get(&old.effect.id) == Some(&self.value) {
                transition.params.remove(&self.param);
            } else {
                transition
                    .params
                    .insert(self.param.clone(), self.value.clone());
            }
            if &transition != old {
                updates.push((clip.id, Some(transition)));
            }
        }
        if !applicable {
            return Err(CommandError::PropertyNotApplicable);
        }
        Ok(updates)
    }
}

impl Command for SetTransitionParam {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::SetTransitionParam
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let updates = self.updates(project)?;
        self.previous = swap(project, updates);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        swap(project, std::mem::take(&mut self.previous));
    }
}

#[cfg(test)]
mod tests;
