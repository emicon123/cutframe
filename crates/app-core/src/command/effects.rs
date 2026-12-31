//! Filter, adjustment and LUT commands (F2.28-F2.37; design `effects.md` §4.4 and the task 0540
//! addendum §B-§I).
//!
//! `apply` stays catalogue-free (design §4.4): the IPC handler looks the package up and passes
//! what a command needs (the [`EffectRef`], the ids of the packages an instance replaces, a
//! parameter's default). Every command fails on a locked track with `TrackLocked`, records one
//! history entry, and swaps whole effect stacks so `revert` restores them exactly.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::keyframes::MIX_PARAM;
use super::{Command, CommandError, HistoryLabel, keyframe_time};
use crate::effects::{
    EffectId, EffectInstance, EffectInstanceId, EffectRef, EffectSettings, ParamValue,
    derive_instance_id,
};
use crate::media::MediaPath;
use crate::model::{
    Clip, ClipId, ClipSource, DEFAULT_COLOR_DURATION, LutId, LutItem, Project, Track, TrackId,
    TrackKind,
};
use crate::props::Animated;
use crate::time::Time;

mod face_blur;
mod tracked;

pub use face_blur::{
    AddFaceBlurs, PRIVACY_BLUR, PRIVACY_BLUR_CENTER, PRIVACY_BLUR_HEIGHT, PRIVACY_BLUR_WIDTH,
};
pub use tracked::{AttachParams, AttachTrackedRegion, MASK};

/// One effect instance on one clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct EffectInstanceRef {
    pub clip: ClipId,
    pub effect: EffectInstanceId,
}

impl Clip {
    /// Whether the clip may hold effect instances: it draws, or it is an adjustment clip.
    pub fn holds_effects(&self) -> bool {
        self.visual.is_some() || matches!(self.source, ClipSource::Adjustment {})
    }
}

/// New effect stacks, by clip.
type Stacks = Vec<(ClipId, Vec<EffectInstance>)>;

/// The new stack of every listed clip `edit` changes. `edit` returns `None` for a clip it does
/// not apply to; `PropertyNotApplicable` when it applies to none, `TrackLocked` when one it
/// applies to is on a locked track.
fn stacks(
    project: &Project,
    clips: impl IntoIterator<Item = ClipId>,
    mut edit: impl FnMut(&Clip) -> Result<Option<Vec<EffectInstance>>, CommandError>,
) -> Result<Stacks, CommandError> {
    let mut seen = HashSet::new();
    let mut applicable = false;
    let mut updates = Vec::new();
    for id in clips {
        if !seen.insert(id) {
            continue;
        }
        let (track, clip) = project.clip(id).ok_or(CommandError::ClipNotFound(id))?;
        let Some(effects) = edit(clip)? else {
            continue;
        };
        applicable = true;
        let track = &project.tracks[track];
        if track.locked {
            return Err(CommandError::TrackLocked(track.id));
        }
        if effects != clip.effects {
            updates.push((id, effects));
        }
    }
    if !applicable {
        return Err(CommandError::PropertyNotApplicable);
    }
    Ok(updates)
}

/// Swaps `stacks` into their clips; returns the stacks they replaced (for `revert`).
fn swap(project: &mut Project, stacks: Stacks) -> Stacks {
    stacks
        .into_iter()
        .map(|(id, effects)| {
            let clip = project
                .tracks
                .iter_mut()
                .flat_map(|t| t.clips.iter_mut())
                .find(|c| c.id == id)
                .expect("stacks name clips of this project");
            (id, std::mem::replace(&mut clip.effects, effects))
        })
        .collect()
}

/// `refs` grouped by clip, in first-seen order, instances deduplicated.
fn by_clip(
    refs: &[EffectInstanceRef],
) -> Result<Vec<(ClipId, Vec<EffectInstanceId>)>, CommandError> {
    if refs.is_empty() {
        return Err(CommandError::NothingToEdit);
    }
    let mut groups: Vec<(ClipId, Vec<EffectInstanceId>)> = Vec::new();
    for r in refs {
        match groups.iter_mut().find(|(clip, _)| *clip == r.clip) {
            Some((_, ids)) if !ids.contains(&r.effect) => ids.push(r.effect),
            Some(_) => {}
            None => groups.push((r.clip, vec![r.effect])),
        }
    }
    Ok(groups)
}

/// Runs `edit` on every referenced instance; fails with `EffectNotFound` for a missing one.
fn edit_refs(
    project: &Project,
    refs: &[EffectInstanceRef],
    mut edit: impl FnMut(&Clip, &mut EffectInstance) -> Result<(), CommandError>,
) -> Result<Stacks, CommandError> {
    let groups = by_clip(refs)?;
    let ids: HashMap<ClipId, Vec<EffectInstanceId>> = groups.iter().cloned().collect();
    stacks(project, groups.iter().map(|(clip, _)| *clip), |clip| {
        let mut effects = clip.effects.clone();
        for &id in &ids[&clip.id] {
            let instance = effects
                .iter_mut()
                .find(|e| e.id == id)
                .ok_or(CommandError::EffectNotFound(id))?;
            edit(clip, instance)?;
        }
        Ok(Some(effects))
    })
}

/// Implements `Command` for a command with `updates(&self, &Project) -> Result<Stacks, _>` and a
/// `previous: Stacks` field, plus its `changes` check.
macro_rules! stack_command {
    ($name:ident, $label:expr) => {
        impl $name {
            /// Whether applying to `project` would change anything. Fails as `apply` would.
            pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
                Ok(!self.updates(project)?.is_empty())
            }
        }

        impl Command for $name {
            fn label(&self) -> HistoryLabel {
                $label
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
    };
}

/// Checks static settings before they become an instance: finite numbers, `mix` in `0..=1`, and
/// a LUT that is in the project. Ranges and types against the manifest are the handler's check.
fn check_settings(project: &Project, settings: &EffectSettings) -> Result<(), CommandError> {
    let finite = settings.params.values().all(ParamValue::is_finite);
    let mix_ok = settings.mix.is_none_or(|m| (0.0..=1.0).contains(&m));
    let lut_ok = settings.lut.is_none_or(|id| project.lut(id).is_some());
    if finite && mix_ok && lut_ok {
        Ok(())
    } else {
        Err(CommandError::InvalidValue)
    }
}

/// Adds an instance of one package to every listed clip that may hold effects (`addEffect`).
///
/// A clip that already has an instance of one of the [`AddEffect::replacing`] packages (the
/// handler passes every installed package of the same kind for `filter` and `adjust`, one per
/// clip, addendum §A, and the package itself for `single` ones) gets the new instance in its
/// place; otherwise it is inserted at `index` (clamped; `None` appends, or goes behind the
/// [`AddEffect::after_leading`] packages). Stackable effects replace nothing, so the same effect may
/// sit on a clip twice (F2.41). Instance ids are derived from a seed fixed in [`AddEffect::new`],
/// so redo recreates them and [`AddEffect::instance_id`] names them before `apply`.
#[derive(Debug)]
pub struct AddEffect {
    clips: Vec<ClipId>,
    effect: EffectRef,
    settings: EffectSettings,
    index: Option<usize>,
    leading: Option<Vec<EffectId>>,
    replacing: Vec<EffectId>,
    seed: EffectInstanceId,
    label: HistoryLabel,
    previous: Stacks,
}

impl AddEffect {
    pub fn new(clips: Vec<ClipId>, effect: EffectRef, settings: EffectSettings) -> Self {
        Self {
            clips,
            effect,
            settings,
            index: None,
            leading: None,
            replacing: Vec::new(),
            seed: EffectInstanceId::new(),
            label: HistoryLabel::AddEffect,
            previous: Vec::new(),
        }
    }

    /// Inserts at `index` of the stack instead of appending.
    pub fn at_index(mut self, index: Option<usize>) -> Self {
        self.index = index;
        self
    }

    /// Without an index: inserts behind the instances of these packages that open the stack, instead
    /// of appending (design `local-cutout.md` §6.3). The handler passes
    /// [`crate::effects::EffectCatalog::leading_before`]; `None` appends.
    pub fn after_leading(mut self, ids: Option<Vec<EffectId>>) -> Self {
        self.leading = ids;
        self
    }

    /// Instances of these packages are replaced in place (the effect's own id is always one).
    pub fn replacing(mut self, ids: Vec<EffectId>) -> Self {
        self.replacing = ids;
        self
    }

    /// The id the new instance on `clip` gets.
    pub fn instance_id(&self, clip: ClipId) -> EffectInstanceId {
        derive_instance_id(clip, self.seed)
    }

    fn with_label(mut self, label: HistoryLabel) -> Self {
        self.label = label;
        self
    }

    fn updates(&self, project: &Project) -> Result<Stacks, CommandError> {
        if self.clips.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        if self.effect.version == 0 {
            return Err(CommandError::InvalidValue);
        }
        check_settings(project, &self.settings)?;
        stacks(project, self.clips.iter().copied(), |clip| {
            if !clip.holds_effects() {
                return Ok(None);
            }
            let instance = EffectInstance::new(
                self.instance_id(clip.id),
                self.effect.clone(),
                &self.settings,
            );
            let mut effects = clip.effects.clone();
            let replaced = effects
                .iter()
                .position(|e| self.replacing.contains(&e.effect.id));
            match replaced {
                Some(at) => effects[at] = instance,
                None => {
                    let at = match (self.index, &self.leading) {
                        (Some(index), _) => index.min(effects.len()),
                        (None, None) => effects.len(),
                        (None, Some(ids)) => effects
                            .iter()
                            .take_while(|e| ids.contains(&e.effect.id))
                            .count(),
                    };
                    effects.insert(at, instance);
                }
            }
            Ok(Some(effects))
        })
    }
}

impl Command for AddEffect {
    fn label(&self) -> HistoryLabel {
        self.label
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

/// Removes instances (`removeEffects`).
#[derive(Debug)]
pub struct RemoveEffects {
    refs: Vec<EffectInstanceRef>,
    previous: Stacks,
}

impl RemoveEffects {
    pub fn new(refs: Vec<EffectInstanceRef>) -> Self {
        Self {
            refs,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Stacks, CommandError> {
        let groups = by_clip(&self.refs)?;
        let ids: HashMap<ClipId, Vec<EffectInstanceId>> = groups.iter().cloned().collect();
        stacks(project, groups.iter().map(|(clip, _)| *clip), |clip| {
            let remove = &ids[&clip.id];
            if let Some(&missing) = remove.iter().find(|id| clip.effect(**id).is_none()) {
                return Err(CommandError::EffectNotFound(missing));
            }
            let mut effects = clip.effects.clone();
            effects.retain(|e| !remove.contains(&e.id));
            Ok(Some(effects))
        })
    }
}

stack_command!(RemoveEffects, HistoryLabel::RemoveEffects);

/// Moves one instance to `index` of its clip's stack (`moveEffect`, F2.41); `index` is the
/// position in the stack after the move, clamped to its end. Fails with `EffectNotFound` for an
/// unknown instance; moving to its own place changes nothing.
#[derive(Debug)]
pub struct MoveEffect {
    r: EffectInstanceRef,
    index: usize,
    previous: Stacks,
}

impl MoveEffect {
    pub fn new(r: EffectInstanceRef, index: usize) -> Self {
        Self {
            r,
            index,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Stacks, CommandError> {
        stacks(project, [self.r.clip], |clip| {
            let mut effects = clip.effects.clone();
            let from = effects
                .iter()
                .position(|e| e.id == self.r.effect)
                .ok_or(CommandError::EffectNotFound(self.r.effect))?;
            let instance = effects.remove(from);
            let to = self.index.min(effects.len());
            effects.insert(to, instance);
            Ok(Some(effects))
        })
    }
}

stack_command!(MoveEffect, HistoryLabel::MoveEffect);

/// The eye toggle (`setEffectEnabled`).
#[derive(Debug)]
pub struct SetEffectEnabled {
    refs: Vec<EffectInstanceRef>,
    enabled: bool,
    previous: Stacks,
}

impl SetEffectEnabled {
    pub fn new(refs: Vec<EffectInstanceRef>, enabled: bool) -> Self {
        Self {
            refs,
            enabled,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Stacks, CommandError> {
        edit_refs(project, &self.refs, |_, instance| {
            instance.enabled = self.enabled;
            Ok(())
        })
    }
}

stack_command!(SetEffectEnabled, HistoryLabel::SetEffectEnabled);

/// Sets one parameter of instances (`setEffectParam`, a gesture: the value is absolute).
///
/// `param` [`MIX_PARAM`] sets the intensity (a number in `0..=1`). A parameter with keyframes
/// gets the keyframe at the timeline time `at` (snapped to the frame grid; outside the clip it
/// fails with `KeyframeOutOfRange`); a static one gets the value, stored sparse: the default
/// ([`SetEffectParam::with_default`]) removes the entry. The handler checks the value against
/// the manifest; here only finiteness is checked.
#[derive(Debug)]
pub struct SetEffectParam {
    refs: Vec<EffectInstanceRef>,
    param: String,
    value: ParamValue,
    at: Time,
    default: Option<ParamValue>,
    previous: Stacks,
}

impl SetEffectParam {
    pub fn new(refs: Vec<EffectInstanceRef>, param: String, value: ParamValue, at: Time) -> Self {
        Self {
            refs,
            param,
            value,
            at,
            default: None,
            previous: Vec::new(),
        }
    }

    /// The parameter's manifest default: a static value equal to it is not stored.
    pub fn with_default(mut self, default: ParamValue) -> Self {
        self.default = Some(default);
        self
    }

    fn updates(&self, project: &Project) -> Result<Stacks, CommandError> {
        if !self.value.is_finite() {
            return Err(CommandError::InvalidValue);
        }
        let rate = project.settings.frame_rate;
        edit_refs(project, &self.refs, |clip, instance| {
            let local =
                || keyframe_time(clip, self.at, rate).ok_or(CommandError::KeyframeOutOfRange);
            if self.param == MIX_PARAM {
                let ParamValue::Number(mix) = self.value else {
                    return Err(CommandError::InvalidValue);
                };
                if !(0.0..=1.0).contains(&mix) {
                    return Err(CommandError::InvalidValue);
                }
                if instance.mix.is_animated() {
                    instance.mix.set_at(local()?, mix);
                } else {
                    instance.mix.value = mix;
                }
                return Ok(());
            }
            match instance.params.get_mut(&self.param) {
                Some(animated) if animated.is_animated() => {
                    animated.set_at(local()?, self.value.clone());
                }
                _ if self.default.as_ref() == Some(&self.value) => {
                    instance.params.remove(&self.param);
                }
                _ => {
                    instance
                        .params
                        .insert(self.param.clone(), Animated::constant(self.value.clone()));
                }
            }
            Ok(())
        })
    }
}

stack_command!(SetEffectParam, HistoryLabel::SetEffectParam);

/// Clears every parameter (back to the defaults) and sets `mix` to 1, keyframes included
/// (`resetEffect`). The LUT of an `adjust` instance stays (it is not a parameter, addendum §B).
#[derive(Debug)]
pub struct ResetEffect {
    refs: Vec<EffectInstanceRef>,
    previous: Stacks,
}

impl ResetEffect {
    pub fn new(refs: Vec<EffectInstanceRef>) -> Self {
        Self {
            refs,
            previous: Vec::new(),
        }
    }

    fn updates(&self, project: &Project) -> Result<Stacks, CommandError> {
        edit_refs(project, &self.refs, |_, instance| {
            instance.params.clear();
            instance.mix = Animated::constant(1.0);
            Ok(())
        })
    }
}

stack_command!(ResetEffect, HistoryLabel::ResetEffect);

/// Creates an adjustment clip with one instance (`addAdjustmentClip`): on `track` (an adjustment
/// track; an occupied span fails with `Overlap`) or, when `None`, on a new adjustment track at
/// the top of the overlays. The clip and track ids are fixed in `new`, so redo recreates them.
#[derive(Debug)]
pub struct AddAdjustmentClip {
    track: Option<TrackId>,
    start: Time,
    duration: Time,
    effect: EffectRef,
    settings: EffectSettings,
    clip: ClipId,
    new_track: TrackId,
    seed: EffectInstanceId,
    /// What `apply` did: the index of the new track, or the track that got the clip.
    added: Option<Added>,
}

#[derive(Debug, Clone, Copy)]
enum Added {
    Track(usize),
    Clip(TrackId),
}

impl AddAdjustmentClip {
    /// `duration` `None` is [`DEFAULT_COLOR_DURATION`].
    pub fn new(
        track: Option<TrackId>,
        start: Time,
        duration: Option<Time>,
        effect: EffectRef,
        settings: EffectSettings,
    ) -> Self {
        Self {
            track,
            start,
            duration: duration.unwrap_or(DEFAULT_COLOR_DURATION),
            effect,
            settings,
            clip: ClipId::new(),
            new_track: TrackId::new(),
            seed: EffectInstanceId::new(),
            added: None,
        }
    }

    /// The id of the clip `apply` creates.
    pub fn clip_id(&self) -> ClipId {
        self.clip
    }

    fn build(&self, project: &Project) -> Result<Clip, CommandError> {
        if self.start < Time::ZERO || self.duration <= Time::ZERO || self.effect.version == 0 {
            return Err(CommandError::InvalidValue);
        }
        check_settings(project, &self.settings)?;
        let mut clip = Clip::adjustment("Adjustment", self.start, self.duration);
        clip.id = self.clip;
        clip.effects.push(EffectInstance::new(
            derive_instance_id(self.clip, self.seed),
            self.effect.clone(),
            &self.settings,
        ));
        Ok(clip)
    }
}

impl Command for AddAdjustmentClip {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::AddAdjustmentClip
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let clip = self.build(project)?;
        match self.track {
            Some(id) => {
                let index = project
                    .track_index(id)
                    .ok_or(CommandError::TrackNotFound(id))?;
                let track = &mut project.tracks[index];
                if track.locked {
                    return Err(CommandError::TrackLocked(id));
                }
                if track.kind != TrackKind::Adjustment {
                    return Err(CommandError::TrackKindMismatch);
                }
                crate::timeline::place_clip(track, clip)?;
                self.added = Some(Added::Clip(id));
            }
            None => {
                let mut track = Track::new(
                    TrackKind::Adjustment,
                    project.next_track_name(TrackKind::Adjustment),
                );
                track.id = self.new_track;
                track.clips.push(clip);
                let index = crate::timeline::section_index(project, TrackKind::Adjustment, Some(0));
                project.tracks.insert(index, track);
                self.added = Some(Added::Track(index));
            }
        }
        if let Err(err) = project.validate() {
            self.revert(project);
            return Err(CommandError::InvalidResult(err));
        }
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        match self.added.take() {
            Some(Added::Track(index)) => {
                project.tracks.remove(index);
            }
            Some(Added::Clip(track)) => {
                if let Some(index) = project.track_index(track) {
                    project.tracks[index].clips.retain(|c| c.id != self.clip);
                }
            }
            None => {}
        }
    }
}

/// Copies one instance's static values to every other clip on a video track
/// (`applyEffectToAll`, addendum §D): main and overlay video tracks, hidden ones included,
/// locked ones skipped; text, caption, audio and adjustment tracks are not targets. Each target
/// gets an [`AddEffect`] with the source's settings at `at` (no keyframes); existing instances
/// of the [`ApplyEffectToAll::replacing`] packages are replaced.
#[derive(Debug)]
pub struct ApplyEffectToAll {
    source: EffectInstanceRef,
    at: Time,
    replacing: Vec<EffectId>,
    leading: Option<Vec<EffectId>>,
    seed: EffectInstanceId,
    applied: Option<AddEffect>,
}

impl ApplyEffectToAll {
    pub fn new(source: EffectInstanceRef, at: Time) -> Self {
        Self {
            source,
            at,
            replacing: Vec::new(),
            leading: None,
            seed: EffectInstanceId::new(),
            applied: None,
        }
    }

    pub fn replacing(mut self, ids: Vec<EffectId>) -> Self {
        self.replacing = ids;
        self
    }

    /// As [`AddEffect::after_leading`].
    pub fn after_leading(mut self, ids: Option<Vec<EffectId>>) -> Self {
        self.leading = ids;
        self
    }

    fn command(&self, project: &Project) -> Result<AddEffect, CommandError> {
        let (_, clip) = project
            .clip(self.source.clip)
            .ok_or(CommandError::ClipNotFound(self.source.clip))?;
        let instance = clip
            .effect(self.source.effect)
            .ok_or(CommandError::EffectNotFound(self.source.effect))?;
        let local = (self.at - clip.start).clamp(Time::ZERO, clip.duration);
        let targets: Vec<ClipId> = project
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video && !t.locked)
            .flat_map(|t| &t.clips)
            .filter(|c| c.id != clip.id && c.visual.is_some())
            .map(|c| c.id)
            .collect();
        if targets.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        let mut command = AddEffect::new(
            targets,
            instance.effect.clone(),
            instance.settings_at(local),
        )
        .replacing(self.replacing.clone())
        .after_leading(self.leading.clone())
        .with_label(HistoryLabel::ApplyEffectToAll);
        command.seed = self.seed;
        Ok(command)
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        self.command(project)?.changes(project)
    }
}

impl AddEffect {
    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }
}

impl Command for ApplyEffectToAll {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::ApplyEffectToAll
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let mut command = self.command(project)?;
        command.apply(project)?;
        self.applied = Some(command);
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(mut command) = self.applied.take() {
            command.revert(project);
        }
    }
}

/// Adds an entry to `Project.luts` (inside the `importLut` batch). The handler reuses an entry
/// with the same absolute path instead of adding one.
#[derive(Debug)]
pub struct AddLut {
    item: LutItem,
    added: bool,
}

impl AddLut {
    /// The item's id is fixed here, so redo recreates it.
    pub fn new(name: String, path: MediaPath) -> Self {
        Self {
            item: LutItem {
                id: LutId::new(),
                name,
                path,
            },
            added: false,
        }
    }

    pub fn lut_id(&self) -> LutId {
        self.item.id
    }
}

impl Command for AddLut {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::ImportLut
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        if self.item.name.trim().is_empty() {
            return Err(CommandError::EmptyName);
        }
        if project.lut(self.item.id).is_some() {
            return Err(CommandError::InvalidValue);
        }
        project.luts.push(self.item.clone());
        self.added = true;
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if std::mem::take(&mut self.added) {
            project.luts.retain(|l| l.id != self.item.id);
        }
    }
}

/// Sets or clears the LUT of each listed clip's `adjust` instance (`setEffectLut`), adding an
/// instance of `adjust` (the handler's [`EffectRef`]) where a clip that may hold effects has
/// none and a LUT is set. The LUT must be in `Project.luts`.
#[derive(Debug)]
pub struct SetEffectLut {
    clips: Vec<ClipId>,
    lut: Option<LutId>,
    adjust: EffectRef,
    seed: EffectInstanceId,
    label: HistoryLabel,
    previous: Stacks,
}

impl SetEffectLut {
    pub fn new(clips: Vec<ClipId>, lut: Option<LutId>, adjust: EffectRef) -> Self {
        Self {
            clips,
            lut,
            adjust,
            seed: EffectInstanceId::new(),
            label: HistoryLabel::SetEffectLut,
            previous: Vec::new(),
        }
    }

    /// The same edit recorded under another label (the `importLut` batch child).
    pub fn labelled(mut self, label: HistoryLabel) -> Self {
        self.label = label;
        self
    }

    fn updates(&self, project: &Project) -> Result<Stacks, CommandError> {
        if self.clips.is_empty() {
            return Err(CommandError::NothingToEdit);
        }
        if self.lut.is_some_and(|id| project.lut(id).is_none()) {
            return Err(CommandError::InvalidValue);
        }
        stacks(project, self.clips.iter().copied(), |clip| {
            if !clip.holds_effects() {
                return Ok(None);
            }
            let mut effects = clip.effects.clone();
            match effects.iter_mut().find(|e| e.effect.id == self.adjust.id) {
                Some(instance) => instance.lut = self.lut,
                None if self.lut.is_some() => effects.push(EffectInstance::new(
                    derive_instance_id(clip.id, self.seed),
                    self.adjust.clone(),
                    &EffectSettings {
                        lut: self.lut,
                        ..EffectSettings::default()
                    },
                )),
                None => {}
            }
            Ok(Some(effects))
        })
    }

    /// Whether applying to `project` would change anything. Fails as `apply` would.
    pub fn changes(&self, project: &Project) -> Result<bool, CommandError> {
        Ok(!self.updates(project)?.is_empty())
    }
}

impl Command for SetEffectLut {
    fn label(&self) -> HistoryLabel {
        self.label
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

/// Points a project LUT at another file (`relinkLut`); its name and id stay.
#[derive(Debug)]
pub struct SetLutPath {
    id: LutId,
    path: MediaPath,
    previous: Option<MediaPath>,
}

impl SetLutPath {
    pub fn new(id: LutId, path: MediaPath) -> Self {
        Self {
            id,
            path,
            previous: None,
        }
    }
}

impl Command for SetLutPath {
    fn label(&self) -> HistoryLabel {
        HistoryLabel::RelinkLut
    }

    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError> {
        let item = project
            .luts
            .iter_mut()
            .find(|l| l.id == self.id)
            .ok_or(CommandError::LutNotFound(self.id))?;
        self.previous = Some(std::mem::replace(&mut item.path, self.path.clone()));
        Ok(())
    }

    fn revert(&mut self, project: &mut Project) {
        if let Some(path) = self.previous.take()
            && let Some(item) = project.luts.iter_mut().find(|l| l.id == self.id)
        {
            item.path = path;
        }
    }
}

#[cfg(test)]
mod tests;
