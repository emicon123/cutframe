//! Effect instances on clips (design `effects.md` §4.2, task 0540): what `Clip.effects` stores,
//! how an instance evaluates at a clip-local time, and the catalogue checks that decide whether
//! it renders (ADR-0008 §6: an instance that does not check is `missing`, bypassed and saved back
//! unchanged, never a load error).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    EffectCatalog, EffectIssue, EffectManifest, EffectRef, ParamMap, ParamType, ParamValue,
};
use crate::animation::Interpolate;
use crate::model::{Clip, ClipId, LutId, Project, Rgba8, id_type};
use crate::props::{Animated, Vec2};
use crate::time::Time;
use crate::tracking::TrackedRegionId;

id_type!(
    /// Identifies an effect instance; unique within the project (its own namespace, design §4.2).
    EffectInstanceId
);

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// One filter, adjustment or effect on a clip (design `effects.md` §4.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct EffectInstance {
    pub id: EffectInstanceId,
    pub effect: EffectRef,
    /// The eye toggle; a disabled instance renders as if it were absent. Omitted when `true`.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// `0..=1`, how much of the effect's output replaces its input (filter intensity, F2.28).
    /// Ignored for packages with `"mix": false` (`adjust`).
    pub mix: Animated<f32>,
    /// Only the values that differ from the manifest default; absent = default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, Animated<ParamValue>>,
    /// The imported LUT of an `adjust` instance ([`Project::luts`]); task 0540 §B.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lut: Option<LutId>,
    /// The tracked region (task 0775) a `privacy-blur` was made from, so the UI can name it. Only
    /// a label: the keyframes are baked, and the region may have been deleted since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<TrackedRegionId>,
}

/// Static values for a new instance: user presets, apply-to-all and auto adjust (task 0540 §E).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct EffectSettings {
    /// Parameter values; absent = the manifest default.
    #[serde(default)]
    pub params: ParamMap,
    /// `None` = 1.
    #[serde(default)]
    pub mix: Option<f32>,
    /// `adjust` only; must name an entry of `Project.luts`.
    #[serde(default)]
    pub lut: Option<LutId>,
}

/// An instance's values at one time, for the inspector (`evaluate_clip`, design §6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct EffectValues {
    pub effect: EffectInstanceId,
    /// Clamped to `0..=1`.
    pub mix: f32,
    /// Every parameter of the package (defaults filled in, numbers clamped to the manifest
    /// range); only the stored ones when the package is not installed.
    pub params: ParamMap,
}

impl Interpolate for ParamValue {
    /// Numbers, colours and points interpolate per component; anything else (and a mismatch of
    /// variants) holds `a` until the next keyframe.
    fn lerp(a: &Self, b: &Self, e: f64) -> Self {
        match (a, b) {
            (ParamValue::Number(x), ParamValue::Number(y)) => {
                ParamValue::Number(f32::lerp(x, y, e))
            }
            (ParamValue::Color(x), ParamValue::Color(y)) => ParamValue::Color(Rgba8::lerp(x, y, e)),
            (ParamValue::Point(x), ParamValue::Point(y)) => ParamValue::Point(Vec2::lerp(x, y, e)),
            _ => a.clone(),
        }
    }
}

/// The id a copied instance gets on the clip `clip` (split, paste, duplicate, freeze): derived
/// from both ids, so redoing the copy recreates the same id and later history entries that name
/// it still apply.
pub fn derive_instance_id(clip: ClipId, from: EffectInstanceId) -> EffectInstanceId {
    EffectInstanceId(derive_id(clip.0, from.0))
}

/// The id of a copy of the thing `from` that belongs to the clip `clip`: always the same for the
/// same two ids, different for others.
pub(crate) fn derive_id(clip: uuid::Uuid, from: uuid::Uuid) -> uuid::Uuid {
    // Two rounds of a 64-bit finaliser (splitmix64) over both halves of both ids.
    fn mix(mut z: u64) -> u64 {
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    let (a, b) = (clip.as_u128(), from.as_u128());
    let lo = mix((a as u64) ^ mix((b >> 64) as u64 ^ 0x9e37_79b9_7f4a_7c15));
    let hi = mix(((a >> 64) as u64) ^ mix(b as u64 ^ 0xd1b5_4a32_d192_ed03));
    // Keep the UUID v7 version and variant bits, so the ids look like the others.
    let raw = (u128::from(hi) << 64) | u128::from(lo);
    let raw = (raw & !(0xf_u128 << 76) & !(0x3_u128 << 62)) | (0x7_u128 << 76) | (0x2_u128 << 62);
    uuid::Uuid::from_u128(raw)
}

impl EffectInstance {
    /// A new instance of `effect` with `settings` (static values, `mix` 1 when absent).
    pub fn new(id: EffectInstanceId, effect: EffectRef, settings: &EffectSettings) -> Self {
        Self {
            id,
            effect,
            enabled: true,
            mix: Animated::constant(settings.mix.unwrap_or(1.0)),
            params: settings
                .params
                .iter()
                .map(|(name, value)| (name.clone(), Animated::constant(value.clone())))
                .collect(),
            lut: settings.lut,
            region: None,
        }
    }

    /// `mix` at `local`, clamped to `0..=1` (overshooting curves leave it).
    pub fn mix_at(&self, local: Time) -> f32 {
        let mix = self.mix.at(local);
        if mix.is_finite() {
            mix.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// Every parameter of `manifest` at `local`: the stored value evaluated (clamped into the
    /// manifest range, ints rounded) or the default.
    pub fn params_at(&self, manifest: &EffectManifest, local: Time) -> ParamMap {
        manifest
            .params
            .iter()
            .map(|spec| {
                let value = self
                    .params
                    .get(&spec.id)
                    .map(|animated| clamp_value(&spec.kind, animated.at(local)))
                    .unwrap_or_else(|| spec.default_value());
                (spec.id.clone(), value)
            })
            .collect()
    }

    /// The stored static values at `local` (keyframes evaluated, sparse), `mix` and the LUT: what
    /// "apply to all" and presets copy.
    pub fn settings_at(&self, local: Time) -> EffectSettings {
        EffectSettings {
            params: self
                .params
                .iter()
                .map(|(name, animated)| (name.clone(), animated.at(local)))
                .collect(),
            mix: Some(self.mix_at(local)),
            lut: self.lut,
        }
    }

    /// The inspector values at `local` (`manifest`: the installed package, if any).
    pub fn values_at(&self, manifest: Option<&EffectManifest>, local: Time) -> EffectValues {
        let params = match manifest {
            Some(manifest) => self.params_at(manifest, local),
            None => self
                .params
                .iter()
                .map(|(name, animated)| (name.clone(), animated.at(local)))
                .collect(),
        };
        EffectValues {
            effect: self.id,
            mix: self.mix_at(local),
            params,
        }
    }
}

/// `value` clamped into a parameter type's range: floats to `min..=max` (non-finite = the
/// default), ints rounded then clamped; other types as they are.
pub(crate) fn clamp_value(kind: &ParamType, value: ParamValue) -> ParamValue {
    match (kind, value) {
        (
            ParamType::Float {
                default, min, max, ..
            },
            ParamValue::Number(n),
        ) => ParamValue::Number(if n.is_finite() {
            n.clamp(*min, *max)
        } else {
            *default
        }),
        (ParamType::Int { default, min, max }, ParamValue::Number(n)) => {
            ParamValue::Number(if n.is_finite() {
                n.round().clamp(*min as f32, *max as f32)
            } else {
                *default as f32
            })
        }
        (_, value) => value,
    }
}

impl Clip {
    /// Gives every effect instance of this clip the id derived from the clip's id
    /// ([`derive_instance_id`]), and everything inside a compound likewise: call after a copy got
    /// its new clip id.
    pub fn renew_effect_ids(&mut self) {
        let clip = self.id;
        for instance in &mut self.effects {
            instance.id = derive_instance_id(clip, instance.id);
        }
        self.renew_nested_ids();
    }

    /// The instance `id` of this clip.
    pub fn effect(&self, id: EffectInstanceId) -> Option<&EffectInstance> {
        self.effects.iter().find(|e| e.id == id)
    }
}

impl EffectCatalog {
    /// The installed manifest of `instance` when it renders as stored: a known id, a version not
    /// newer than the installed package, and every stored value (keyframes included) of a known
    /// parameter that fits its type and range (design §3.3).
    pub fn check_instance(
        &self,
        instance: &EffectInstance,
    ) -> Result<&EffectManifest, EffectIssue> {
        let effect = &instance.effect;
        let manifest = self.get(&effect.id).ok_or_else(|| EffectIssue::Unknown {
            id: effect.id.clone(),
        })?;
        if effect.version > manifest.version {
            return Err(EffectIssue::NewerVersion {
                id: effect.id.clone(),
                stored: effect.version,
                installed: manifest.version,
            });
        }
        for (name, animated) in &instance.params {
            let spec = manifest
                .param(name)
                .ok_or_else(|| EffectIssue::UnknownParam {
                    id: effect.id.clone(),
                    param: name.clone(),
                })?;
            let values =
                std::iter::once(&animated.value).chain(animated.keyframes.iter().map(|k| &k.value));
            for value in values {
                spec.kind
                    .fits(value)
                    .map_err(|message| EffectIssue::InvalidValue {
                        id: effect.id.clone(),
                        param: name.clone(),
                        message,
                    })?;
            }
            if !animated.keyframes.is_empty() && !spec.kind.animatable() {
                return Err(EffectIssue::InvalidValue {
                    id: effect.id.clone(),
                    param: name.clone(),
                    message: "the parameter is not animatable".to_owned(),
                });
            }
        }
        Ok(manifest)
    }

    /// Runs the migration steps of every instance and transition in `project` stored at an older
    /// version than the installed package (design §3.3, ADR-0008 §5) and stores the installed
    /// version. Returns whether anything changed (the shell's backup-on-first-save rule). Unknown
    /// packages and newer versions are left alone (they stay `missing` and round-trip unchanged).
    pub fn migrate(&self, project: &mut Project) -> bool {
        let mut changed = false;
        let instances = project
            .tracks
            .iter_mut()
            .flat_map(|track| track.clips.iter_mut())
            .flat_map(|clip| clip.effects.iter_mut());
        for instance in instances {
            let Some(manifest) = self.get(&instance.effect.id) else {
                continue;
            };
            if instance.effect.version >= manifest.version {
                continue;
            }
            manifest.migrate_map(instance.effect.version, &mut instance.params, |value| {
                Animated::constant(value.clone())
            });
            instance.effect.version = manifest.version;
            changed = true;
        }
        // Transitions (task 0550) store static values only.
        let transitions = project
            .tracks
            .iter_mut()
            .flat_map(|track| track.clips.iter_mut())
            .filter_map(|clip| clip.transition.as_mut());
        for transition in transitions {
            let Some(manifest) = self.get(&transition.effect.id) else {
                continue;
            };
            if transition.effect.version >= manifest.version {
                continue;
            }
            manifest.migrate_params(transition.effect.version, &mut transition.params);
            transition.effect.version = manifest.version;
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::PackageSource;
    use crate::props::{Easing, Keyframe};

    const BLUR_V3: &str = r#"{
        "id": "blur",
        "version": 3,
        "kind": "effect",
        "category": "blur",
        "name": { "en": "Blur" },
        "params": [
            { "id": "radius", "type": "float", "default": 0.02, "min": 0.0, "max": 0.2,
              "name": { "en": "Radius" } },
            { "id": "mode", "type": "choice", "default": "soft",
              "options": [ { "id": "soft", "name": { "en": "Soft" } } ],
              "name": { "en": "Mode" } }
        ],
        "migrations": [
            { "from": 1, "rename": { "amount": "radius" }, "remove": ["quality"] },
            { "from": 2, "setIfAbsent": { "mode": "soft" } }
        ]
    }"#;

    fn catalog() -> EffectCatalog {
        let (catalog, errors) = EffectCatalog::from_packages(vec![PackageSource {
            id: "blur".into(),
            manifest: BLUR_V3.into(),
            shader: Some(
                "fn fx_main(uv: vec2<f32>) -> vec4<f32> { return vec4<f32>(1.0); }".into(),
            ),
            preview: None,
        }]);
        assert!(errors.is_empty(), "{errors:?}");
        catalog
    }

    fn instance(version: u32, params: &[(&str, Animated<ParamValue>)]) -> EffectInstance {
        EffectInstance {
            id: EffectInstanceId::new(),
            effect: EffectRef {
                id: "blur".parse().unwrap(),
                version,
            },
            enabled: true,
            mix: Animated::constant(1.0),
            params: params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.clone()))
                .collect(),
            lut: None,
            region: None,
        }
    }

    fn keyed(a: f32, b: f32) -> Animated<ParamValue> {
        Animated {
            value: ParamValue::Number(a),
            keyframes: vec![
                Keyframe {
                    time: Time::ZERO,
                    value: ParamValue::Number(a),
                    easing: Easing::Linear,
                },
                Keyframe {
                    time: Time(705_600_000),
                    value: ParamValue::Number(b),
                    easing: Easing::Linear,
                },
            ],
        }
    }

    /// A project saved with version 1 of a package loads with the catalogue's steps applied to
    /// every instance, keyframes kept on renamed parameters (task 0540 §J).
    #[test]
    fn the_catalogue_migrates_old_instances_in_a_project() {
        let catalog = catalog();
        let mut project = Project::new("p");
        let mut clip = Clip::color("c", Time::ZERO, Time(705_600_000), Rgba8::BLACK);
        clip.effects.push(instance(
            1,
            &[
                ("amount", keyed(0.05, 0.1)),
                ("quality", Animated::constant(ParamValue::Number(2.0))),
            ],
        ));
        clip.effects.push(instance(3, &[]));
        let index = project.main_index().unwrap();
        project.tracks[index].clips.push(clip);

        assert!(catalog.migrate(&mut project));
        let effects = &project.tracks[index].clips[0].effects;
        assert_eq!(effects[0].effect.version, 3);
        assert_eq!(effects[0].params.len(), 2);
        assert_eq!(effects[0].params["radius"], keyed(0.05, 0.1));
        assert_eq!(
            effects[0].params["mode"],
            Animated::constant(ParamValue::Choice("soft".into()))
        );
        assert!(catalog.check_instance(&effects[0]).is_ok());
        assert!(effects[1].params.is_empty(), "current instances untouched");
        assert!(!catalog.migrate(&mut project), "nothing left to do");
    }

    /// Transitions migrate like instances (static values only).
    #[test]
    fn the_catalogue_migrates_old_transitions() {
        let catalog = catalog();
        let mut project = Project::new("p");
        let index = project.main_index().unwrap();
        let second = Time(705_600_000);
        let mut left = Clip::color("a", Time::ZERO, second, Rgba8::BLACK);
        let right = Clip::color("b", second, second, Rgba8::BLACK);
        left.transition = Some(crate::transition::Transition {
            effect: EffectRef {
                id: "blur".parse().unwrap(),
                version: 1,
            },
            duration: Time(352_800_000),
            params: [("amount".to_owned(), ParamValue::Number(0.05))].into(),
        });
        project.tracks[index].clips = vec![left, right];

        assert!(catalog.migrate(&mut project));
        let transition = project.tracks[index].clips[0].transition.as_ref().unwrap();
        assert_eq!(transition.effect.version, 3);
        assert_eq!(transition.params["radius"], ParamValue::Number(0.05));
        assert_eq!(transition.params["mode"], ParamValue::Choice("soft".into()));
        assert!(!catalog.migrate(&mut project));
    }

    #[test]
    fn check_instance_rejects_bad_values_keyframes_and_newer_versions() {
        let catalog = catalog();
        assert!(catalog.check_instance(&instance(3, &[])).is_ok());
        assert!(matches!(
            catalog.check_instance(&instance(4, &[])),
            Err(EffectIssue::NewerVersion { .. })
        ));
        let wide = instance(3, &[("radius", keyed(0.05, 0.5))]);
        assert!(matches!(
            catalog.check_instance(&wide),
            Err(EffectIssue::InvalidValue { .. })
        ));
        let mut choice = Animated::constant(ParamValue::Choice("soft".into()));
        choice.keyframes = vec![Keyframe {
            time: Time::ZERO,
            value: ParamValue::Choice("soft".into()),
            easing: Easing::Linear,
        }];
        let keyed_choice = instance(3, &[("mode", choice)]);
        assert!(catalog.check_instance(&keyed_choice).is_err());
        let unknown = instance(3, &[("nope", Animated::constant(ParamValue::Number(0.0)))]);
        assert!(matches!(
            catalog.check_instance(&unknown),
            Err(EffectIssue::UnknownParam { .. })
        ));
    }

    #[test]
    fn values_fill_defaults_and_clamp() {
        let catalog = catalog();
        let manifest = catalog.get(&"blur".parse().unwrap()).unwrap();
        let mut stored = instance(3, &[("radius", keyed(0.1, 0.3))]);
        stored.mix = Animated::constant(1.5);
        let values = stored.values_at(Some(manifest), Time(705_600_000));
        assert_eq!(values.mix, 1.0);
        assert_eq!(values.params["radius"], ParamValue::Number(0.2), "clamped");
        assert_eq!(values.params["mode"], ParamValue::Choice("soft".into()));
        let missing = stored.values_at(None, Time::ZERO);
        assert_eq!(missing.params.len(), 1);
        let settings = stored.settings_at(Time::ZERO);
        assert_eq!(settings.params["radius"], ParamValue::Number(0.1));
        assert_eq!(settings.mix, Some(1.0));
    }

    #[test]
    fn derived_ids_are_deterministic_distinct_and_v7() {
        let (clip, other) = (ClipId::new(), ClipId::new());
        let from = EffectInstanceId::new();
        let id = derive_instance_id(clip, from);
        assert_eq!(id, derive_instance_id(clip, from));
        assert_ne!(id, derive_instance_id(other, from));
        assert_ne!(id, from);
        assert_eq!(id.0.get_version_num(), 7);
        assert_eq!(id.0.get_variant(), uuid::Variant::RFC4122);
    }

    #[test]
    fn number_params_interpolate_and_others_hold() {
        let a = ParamValue::Number(0.0);
        let b = ParamValue::Number(1.0);
        assert_eq!(ParamValue::lerp(&a, &b, 0.25), ParamValue::Number(0.25));
        let soft = ParamValue::Choice("soft".into());
        assert_eq!(
            ParamValue::lerp(&soft, &ParamValue::Choice("hard".into()), 0.9),
            soft
        );
    }
}
