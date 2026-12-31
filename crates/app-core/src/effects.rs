//! Effect packages (ADR-0008, design `effects.md` §3): the manifest parser and the immutable
//! catalogue the library and, from task 0540 on, the render plan read.
//!
//! Pure, like the rest of this crate: a manifest is parsed from a `&str`, parameter values are
//! validated and migrated here, and nothing reads a file. `src-tauri` resolves the bundled
//! `effects/` folder into [`PackageSource`]s once at start-up (ADR-0008 §2) and the engine
//! compiles the shaders on first use (design §5.3).
//!
//! Instances on clips (`Clip.effects`, task 0540) live in [`instance`]: the stored
//! [`EffectInstance`], its evaluation at a clip-local time, and the catalogue-side checks
//! ([`EffectCatalog::check_instance`], [`EffectCatalog::migrate`]) that turn an unknown id, a
//! newer version or values that do not fit into an instance the view flags `missing` (ADR-0008
//! §6).

pub mod curve;
mod instance;

pub use curve::CurveDomain;
pub(crate) use instance::derive_id;
pub use instance::{
    EffectInstance, EffectInstanceId, EffectSettings, EffectValues, derive_instance_id,
};

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::animation::{Interpolate, VisualValues, clamp_scale};
use crate::model::Rgba8;
use crate::props::{Easing, Vec2};
use crate::time::Time;

/// Longest effect id, in bytes. Ids are `^[a-z0-9]+(-[a-z0-9]+)*$` and never renamed or reused
/// (ADR-0008 §1).
pub const MAX_EFFECT_ID_LEN: usize = 64;
/// Most parameters one package may declare. The engine's uniform slot is the other limit.
pub const MAX_PARAMS: usize = 64;
/// Most passes one package may declare (design §3.2).
pub const MAX_PASSES: usize = 4;
/// Most options of a `choice` parameter.
pub const MAX_CHOICE_OPTIONS: usize = 32;
/// Largest `pad`: how far past the input an effect may draw, as a fraction of the input height on
/// each side.
pub const MAX_PAD: f32 = 0.5;
/// Most earlier mattes a package may ask for (design `local-cutout.md` §6.2).
pub const MAX_MATTE_HISTORY: u32 = 6;
/// The package that removes the background of a clip (`effects/cutout`).
pub const CUTOUT: &str = "cutout";
/// The green-screen package (`effects/chroma-key`).
pub const CHROMA_KEY: &str = "chroma-key";
/// The package that changes the shape of faces (`effects/face-reshape`).
pub const FACE_RESHAPE: &str = "face-reshape";
/// Frames of a package's `preview.png` strip, side by side at 160 x 90 each (design §9.2).
pub const PREVIEW_FRAMES: u32 = 8;

/// Kebab-case id of a package, ≤ [`MAX_EFFECT_ID_LEN`] bytes. Serialized as a string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(try_from = "String", into = "String")]
pub struct EffectId(String);

impl EffectId {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `^[a-z0-9]+(-[a-z0-9]+)*$`, at most [`MAX_EFFECT_ID_LEN`] bytes (ADR-0008 §1).
    pub fn is_valid(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= MAX_EFFECT_ID_LEN
            && id.split('-').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
    }
}

impl fmt::Display for EffectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("\"{0}\" is not a kebab-case effect id")]
pub struct EffectIdError(String);

impl FromStr for EffectId {
    type Err = EffectIdError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::is_valid(s)
            .then(|| Self(s.to_owned()))
            .ok_or_else(|| EffectIdError(s.to_owned()))
    }
}

impl TryFrom<String> for EffectId {
    type Error = EffectIdError;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        Self::is_valid(&id)
            .then_some(Self(id.clone()))
            .ok_or(EffectIdError(id))
    }
}

impl From<EffectId> for String {
    fn from(id: EffectId) -> Self {
        id.0
    }
}

/// What a project stores to name an effect: the id and the version the values were written
/// against (ADR-0002 §6).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct EffectRef {
    pub id: EffectId,
    pub version: u32,
}

/// What a package is for. The library has a tab per kind and validation treats them differently
/// (design §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum EffectKind {
    /// A look, one per clip.
    Filter,
    /// The adjustment set, one per clip.
    Adjust,
    /// A stackable effect.
    Effect,
    /// A transition between two clips.
    Transition,
    /// An in / out / combo motion applied to a clip.
    Animation,
}

impl EffectKind {
    /// The manifest and error keyword (`"filter"`, ...).
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Filter => "filter",
            Self::Adjust => "adjust",
            Self::Effect => "effect",
            Self::Transition => "transition",
            Self::Animation => "animation",
        }
    }

    /// The category keys a package of this kind may use (design §9.1). Adding a key is a change of
    /// this list and a UI translation, not of any package.
    pub fn categories(self) -> &'static [&'static str] {
        match self {
            Self::Filter => &[
                "natural",
                "warm",
                "cool",
                "vintage",
                "film",
                "blackWhite",
                "vivid",
                "other",
            ],
            Self::Adjust => &["adjust"],
            Self::Effect => &[
                "basic", "blur", "distort", "glitch", "retro", "light", "frame", "retouch", "other",
            ],
            Self::Transition => &[
                "basic", "slide", "zoom", "blur", "glitch", "light", "shape", "other",
            ],
            Self::Animation => &["fade", "zoom", "slide", "spin", "bounce", "text", "other"],
        }
    }

    /// A `filter`, `adjust`, `effect` or `transition` needs `shader.wgsl`; an animation may have
    /// one (design §3.2).
    pub fn needs_shader(self) -> bool {
        !matches!(self, Self::Animation)
    }
}

/// A parameter value. Untagged; the manifest decides which variant is valid. The order matters
/// for deserialization: a choice id is kebab-case and never parses as a colour (design §3.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(untagged)]
pub enum ParamValue {
    Bool(bool),
    Number(f32),
    Color(Rgba8),
    Point(Vec2),
    Choice(String),
    /// The control points of a curve; none = the neutral curve (`curves-hsl.md` §3).
    Curve(Vec<Vec2>),
}

impl ParamValue {
    /// Whether every number in the value is finite: the check of a value without its manifest.
    pub fn is_finite(&self) -> bool {
        let point = |p: &Vec2| p.x.is_finite() && p.y.is_finite();
        match self {
            Self::Number(n) => n.is_finite(),
            Self::Point(p) => point(p),
            Self::Curve(points) => points.iter().all(point),
            Self::Bool(_) | Self::Color(_) | Self::Choice(_) => true,
        }
    }
}

impl Default for ParamValue {
    /// `0`: only there so `Animated<ParamValue>` deserializes like the other animated values.
    fn default() -> Self {
        ParamValue::Number(0.0)
    }
}

/// A locale map: `en` is required, other locales are optional (ADR-0008 §7).
pub type LocalizedText = BTreeMap<String, String>;

/// The values a project stores for one instance, by parameter name. Absent = the manifest default.
pub type ParamMap = BTreeMap<String, ParamValue>;

/// Display hint for a `float` parameter (design §3.2). The engine converts nothing: `percent`
/// values arrive as the stored number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ParamUnit {
    None,
    /// A fraction of the input height.
    Fraction,
    Percent,
    Degrees,
    Seconds,
}

/// Display hint for a `float` parameter's widget (design §3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ParamUi {
    Slider,
    Angle,
}

/// One option of a `choice` parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChoiceOption {
    /// Kebab-case, unique within the parameter.
    pub id: String,
    pub name: LocalizedText,
}

/// The type of a parameter, with its default and its limits. Nothing else is converted: a
/// `degrees` value is stored in degrees, a `percent` value as the number the UI shows.
#[derive(Debug, Clone, PartialEq)]
pub enum ParamType {
    Float {
        default: f32,
        min: f32,
        max: f32,
        step: Option<f32>,
    },
    Int {
        default: i32,
        min: i32,
        max: i32,
    },
    Bool {
        default: bool,
    },
    Choice {
        default: String,
        options: Vec<ChoiceOption>,
    },
    Color {
        default: Rgba8,
    },
    Point {
        default: Vec2,
    },
    /// The default is always the neutral curve.
    Curve {
        domain: CurveDomain,
    },
}

impl ParamType {
    /// The manifest keyword and the `type` of the view (`"float"`, ...).
    pub fn keyword(&self) -> &'static str {
        match self {
            Self::Float { .. } => "float",
            Self::Int { .. } => "int",
            Self::Bool { .. } => "bool",
            Self::Choice { .. } => "choice",
            Self::Color { .. } => "color",
            Self::Point { .. } => "point",
            Self::Curve { .. } => "curve",
        }
    }

    /// The value an instance stores when the user did not change it.
    pub fn default_value(&self) -> ParamValue {
        match self {
            Self::Float { default, .. } => ParamValue::Number(*default),
            Self::Int { default, .. } => ParamValue::Number(*default as f32),
            Self::Bool { default } => ParamValue::Bool(*default),
            Self::Choice { default, .. } => ParamValue::Choice(default.clone()),
            Self::Color { default } => ParamValue::Color(*default),
            Self::Point { default } => ParamValue::Point(*default),
            Self::Curve { .. } => ParamValue::Curve(Vec::new()),
        }
    }

    /// Whether keyframes may animate the parameter (design §3.2: everything but `bool`,
    /// `choice` and `curve`).
    pub fn animatable(&self) -> bool {
        !matches!(
            self,
            Self::Bool { .. } | Self::Choice { .. } | Self::Curve { .. }
        )
    }

    /// `Ok` when `value` is of this type and inside its range; `Err` explains what was expected.
    pub fn fits(&self, value: &ParamValue) -> Result<(), String> {
        match (self, value) {
            (Self::Float { min, max, .. }, ParamValue::Number(n)) => {
                finite_in_range(*n, *min, *max)
                    .ok_or_else(|| format!("expected a number between {min} and {max}, got {n}"))
            }
            (Self::Int { min, max, .. }, ParamValue::Number(n)) => {
                let whole = n.is_finite() && n.fract() == 0.0;
                (whole && *n >= *min as f32 && *n <= *max as f32)
                    .then_some(())
                    .ok_or_else(|| {
                        format!("expected a whole number between {min} and {max}, got {n}")
                    })
            }
            (Self::Bool { .. }, ParamValue::Bool(_)) => Ok(()),
            (Self::Choice { options, .. }, ParamValue::Choice(id)) => options
                .iter()
                .any(|option| option.id == *id)
                .then_some(())
                .ok_or_else(|| format!("\"{id}\" is not an option")),
            (Self::Color { .. }, ParamValue::Color(_)) => Ok(()),
            (Self::Point { .. }, ParamValue::Point(point)) => (point.x.is_finite()
                && point.y.is_finite())
            .then_some(())
            .ok_or_else(|| "expected a point".to_owned()),
            (Self::Curve { domain }, ParamValue::Curve(points)) => curve::check(*domain, points),
            (_, value) => Err(format!(
                "expected a {} value, got {value:?}",
                self.keyword()
            )),
        }
    }
}

/// `Some(())` when `n` is finite and inside `min..=max`.
fn finite_in_range(n: f32, min: f32, max: f32) -> Option<()> {
    (n.is_finite() && n >= min && n <= max).then_some(())
}

/// One parameter of a package: the value type plus the UI metadata that does not depend on it.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamSpec {
    /// CamelCase ASCII, unique. `mix` and names starting with `fx` are reserved (design §3.2).
    pub id: String,
    pub name: LocalizedText,
    /// Display hint for a `float` parameter.
    pub unit: Option<ParamUnit>,
    pub ui: Option<ParamUi>,
    pub kind: ParamType,
}

impl ParamSpec {
    pub fn default_value(&self) -> ParamValue {
        self.kind.default_value()
    }
}

/// Scale of one pass relative to the input (design §3.2). The last pass is the output and is
/// always [`PassScale::Full`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassScale {
    Full,
    Half,
    Quarter,
}

impl PassScale {
    /// The `scale` in the manifest.
    pub fn factor(self) -> f32 {
        match self {
            Self::Full => 1.0,
            Self::Half => 0.5,
            Self::Quarter => 0.25,
        }
    }
}

/// One pass of a package: the name of its entry function and the scale it runs at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassSpec {
    /// A WGSL function name from `shader.wgsl`; `fx_main` is required.
    pub entry: String,
    pub scale: PassScale,
}

/// One declarative migration step (design §3.2). Steps apply in order: `rename`, then `remove`,
/// then `set_if_absent`.
#[derive(Debug, Clone, PartialEq)]
pub struct MigrationStep {
    /// The version the step upgrades from: every `from` in `1..version` has exactly one step.
    pub from: u32,
    pub rename: BTreeMap<String, String>,
    pub remove: Vec<String>,
    pub set_if_absent: ParamMap,
}

/// The clip slot an animation package may fill (design §4.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum AnimationSlot {
    In,
    Out,
    Combo,
}

/// What a reveal animation reveals one at a time (design `text-advanced.md` §3.4, F2.20).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum RevealUnit {
    /// Every char that is neither whitespace nor a combining mark.
    Char,
    /// Every maximal run of non-whitespace chars.
    Word,
}

/// One key of a motion curve over the animation's progress `p` (design §4.6).
#[derive(Debug, Clone, PartialEq)]
pub struct MotionKey<T> {
    /// Progress, `0..=1`, strictly increasing inside a curve.
    pub p: f32,
    pub value: T,
    pub easing: Easing,
}

/// The modifiers an animation package applies on top of the clip's own properties (design §4.6):
/// `position` is added (canvas widths / heights), `scale` multiplied per axis, `rotation` added in
/// degrees and `opacity` multiplied. Empty curves leave a property alone.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Motion {
    pub opacity: Vec<MotionKey<f32>>,
    pub scale: Vec<MotionKey<Vec2>>,
    pub position: Vec<MotionKey<Vec2>>,
    pub rotation: Vec<MotionKey<f32>>,
}

/// The `animation` block of an animation package.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationSpec {
    /// At least one of `in`, `out`, `combo`.
    pub slots: Vec<AnimationSlot>,
    pub default_duration_ms: u32,
    /// Repeat every duration; `combo` only.
    pub looping: bool,
    pub motion: Motion,
    /// A per-char or per-word reveal of a text clip (F2.20); `in` / `out` slots only. A package
    /// with a reveal applies to titles and captions only (`textOnly` in the library).
    pub reveal: Option<RevealSpec>,
}

/// The `animation.reveal` block of a package (design `text-advanced.md` §3.4, F2.20).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RevealSpec {
    pub unit: RevealUnit,
    /// Units over which one unit fades in; 0 = cut (typewriter). [`REVEAL_SOFT_RANGE`].
    pub soft: f32,
}

/// [`RevealSpec::soft`], in units.
pub const REVEAL_SOFT_RANGE: std::ops::RangeInclusive<f32> = 0.0..=8.0;

/// A text reveal at one instant (design `text-advanced.md` §3.4): units with index < `position`
/// are visible; with `soft > 0` unit `i` has alpha `clamp((position - i) / soft, 0, 1)`.
/// `position` is quantised (whole units for a cut, 1/8 unit for a soft reveal) so a raster
/// cache keyed on it is reused between frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RevealValue {
    pub unit: RevealUnit,
    pub position: f32,
    pub soft: f32,
}

impl RevealValue {
    /// The alpha of unit `index`: 0 (hidden) ..= 1 (shown).
    pub fn alpha(&self, index: usize) -> f32 {
        let ahead = self.position - index as f32;
        if self.soft <= 0.0 {
            if ahead > 0.0 { 1.0 } else { 0.0 }
        } else {
            (ahead / self.soft).clamp(0.0, 1.0)
        }
    }
}

/// The evaluated motion modifiers of one animation at progress `p` (design `effects.md` §4.6),
/// before they are composed with the clip's own properties. The identity leaves the clip alone.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct MotionValues {
    /// Multiplied into the clip's opacity.
    pub opacity: f32,
    /// Multiplied per axis into the clip's scale.
    pub scale: Vec2,
    /// Added to the clip's position, in canvas widths and heights.
    pub position: Vec2,
    /// Added to the clip's rotation, in degrees.
    pub rotation: f32,
}

impl Default for MotionValues {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            scale: Vec2::ONE,
            position: Vec2::ZERO,
            rotation: 0.0,
        }
    }
}

impl MotionValues {
    /// Composes the modifiers with `values` (design §4.6): position adds, scale multiplies per
    /// axis, rotation adds, opacity multiplies. The result is clamped like
    /// [`VisualProps::values_at`](crate::props::VisualProps::values_at), so a motion curve cannot
    /// leave the ranges the renderer expects.
    pub fn apply(&self, values: &mut VisualValues) {
        values.position.x += self.position.x;
        values.position.y += self.position.y;
        values.scale.x = clamp_scale(values.scale.x * self.scale.x);
        values.scale.y = clamp_scale(values.scale.y * self.scale.y);
        values.rotation += self.rotation;
        values.opacity = (values.opacity * self.opacity).clamp(0.0, 1.0);
    }
}

/// One curve evaluated at progress `p`: the first key's value before it, the last key's after it,
/// the eased interpolation between two keys. `None` for an empty curve (the property is left
/// alone).
fn sample_curve<T: Interpolate>(keys: &[MotionKey<T>], p: f32) -> Option<T> {
    let first = keys.first()?;
    if p <= first.p {
        return Some(first.value.clone());
    }
    let last = keys.last().expect("a non-empty curve");
    if p >= last.p {
        return Some(last.value.clone());
    }
    let index = keys
        .windows(2)
        .position(|pair| p < pair[1].p)
        .expect("p is between the first and the last key");
    let (a, b) = (&keys[index], &keys[index + 1]);
    let s = f64::from((p - a.p) / (b.p - a.p));
    Some(T::lerp(&a.value, &b.value, a.easing.ease(s)))
}

impl Motion {
    /// The modifiers at progress `p` in `0..=1`; a property without a curve keeps its identity.
    pub fn values_at(&self, p: f32) -> MotionValues {
        let p = p.clamp(0.0, 1.0);
        MotionValues {
            opacity: sample_curve(&self.opacity, p).unwrap_or(1.0),
            scale: sample_curve(&self.scale, p).unwrap_or(Vec2::ONE),
            position: sample_curve(&self.position, p).unwrap_or(Vec2::ZERO),
            rotation: sample_curve(&self.rotation, p).unwrap_or(0.0),
        }
    }
}

/// One animation set on a clip: the package and how long the slot runs (design §4.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ClipAnimation {
    pub effect: EffectRef,
    pub duration: Time,
}

/// The in, out and combo animation of a clip (design `effects.md` §4.6). Absent slots are not
/// serialized; an animation set is empty when all three are absent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ClipAnimations {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#in: Option<ClipAnimation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<ClipAnimation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub combo: Option<ClipAnimation>,
}

impl ClipAnimations {
    /// Whether the clip has no animation at all (the field is then not serialized).
    pub fn is_empty(&self) -> bool {
        self.r#in.is_none() && self.out.is_none() && self.combo.is_none()
    }

    /// The animation of `slot`, if set.
    pub fn slot(&self, slot: AnimationSlot) -> Option<&ClipAnimation> {
        match slot {
            AnimationSlot::In => self.r#in.as_ref(),
            AnimationSlot::Out => self.out.as_ref(),
            AnimationSlot::Combo => self.combo.as_ref(),
        }
    }

    /// The animation of `slot` mutably (a missing value is created empty on set).
    pub fn slot_mut(&mut self, slot: AnimationSlot) -> &mut Option<ClipAnimation> {
        match slot {
            AnimationSlot::In => &mut self.r#in,
            AnimationSlot::Out => &mut self.out,
            AnimationSlot::Combo => &mut self.combo,
        }
    }

    /// The composed motion modifiers at clip-local time `local` (design §4.6):
    ///
    /// - `in` runs over `[0, d_in)`, `out` over `[D - d_out, D)`, `combo` over the whole clip.
    /// - When `d_in + d_out > D`, both windows scale by `D / (d_in + d_out)`, so a trimmed clip
    ///   keeps both animations without overlapping incorrectly.
    /// - A looping `combo` repeats every `d`; a non-looping one spans the clip whatever its stored
    ///   duration.
    /// - An unknown effect, a package of another kind or one without the slot is skipped (the
    ///   renderer draws the clip as if the slot were absent).
    pub fn values_at(
        &self,
        clip_duration: Time,
        local: Time,
        catalog: &EffectCatalog,
    ) -> MotionValues {
        let mut values = MotionValues::default();
        let duration = clip_duration.flicks();
        if duration <= 0 {
            return values;
        }
        let local = local.flicks();
        // Resolve the slots first: an unknown package or one without the slot is skipped, and a
        // skipped slot does not take room in the windows below.
        let resolve = |animation: Option<&ClipAnimation>, slot| {
            animation.and_then(|animation| {
                animation_motion(animation, slot, catalog)
                    .map(|(motion, looping)| (animation.duration.flicks().max(0), motion, looping))
            })
        };
        let in_slot = resolve(self.r#in.as_ref(), AnimationSlot::In);
        let out_slot = resolve(self.out.as_ref(), AnimationSlot::Out);
        let combo_slot = resolve(self.combo.as_ref(), AnimationSlot::Combo);

        let (in_d, out_d) = in_out_windows(
            in_slot.map_or(0, |(duration, _, _)| duration),
            out_slot.map_or(0, |(duration, _, _)| duration),
            duration,
        );

        if let (Some((_, motion, _)), true) = (in_slot, in_d > 0)
            && local >= 0
            && local < in_d
        {
            let p = local as f32 / in_d as f32;
            compose(&mut values, &motion.values_at(p));
        }
        if let (Some((_, motion, _)), true) = (out_slot, out_d > 0) {
            let start = duration - out_d;
            if local >= start {
                let p = (local - start) as f32 / out_d as f32;
                compose(&mut values, &motion.values_at(p));
            }
        }
        if let Some((d, motion, looping)) = combo_slot {
            let p = if looping && d > 0 {
                (local.rem_euclid(d)) as f32 / d as f32
            } else {
                local as f32 / duration as f32
            };
            compose(&mut values, &motion.values_at(p));
        }
        values
    }
}

impl ClipAnimations {
    /// The text reveal at clip-local time `local` (design `text-advanced.md` §3.4): the reveal of
    /// the `in` or `out` slot whose window contains `local`, with the windows and their scaling
    /// of [`ClipAnimations::values_at`]. With `N = units(unit)` units and linear window progress
    /// `p` (easing does not apply), `in` reveals `position = p × (N + soft)` and `out` hides in
    /// backspace order, `position = (1 − p) × (N + soft)`. `None` outside the windows, for
    /// slots without a reveal package and for text without units.
    pub fn reveal_at(
        &self,
        clip_duration: Time,
        local: Time,
        catalog: &EffectCatalog,
        units: impl Fn(RevealUnit) -> usize,
    ) -> Option<RevealValue> {
        let duration = clip_duration.flicks();
        if duration <= 0 {
            return None;
        }
        let local = local.flicks();
        // The same slot resolution as `values_at`: a skipped slot takes no room in the windows.
        let resolve = |animation: Option<&ClipAnimation>, slot| {
            animation.and_then(|animation| {
                animation_motion(animation, slot, catalog)?;
                let reveal = catalog
                    .get(&animation.effect.id)
                    .and_then(|m| m.animation.as_ref())
                    .and_then(|spec| spec.reveal);
                Some((animation.duration.flicks().max(0), reveal))
            })
        };
        let in_slot = resolve(self.r#in.as_ref(), AnimationSlot::In);
        let out_slot = resolve(self.out.as_ref(), AnimationSlot::Out);
        let (in_d, out_d) = in_out_windows(
            in_slot.map_or(0, |(d, _)| d),
            out_slot.map_or(0, |(d, _)| d),
            duration,
        );
        let (spec, remaining) = if let Some((_, Some(spec))) = in_slot
            && in_d > 0
            && (0..in_d).contains(&local)
        {
            (spec, local as f64 / in_d as f64)
        } else if let Some((_, Some(spec))) = out_slot
            && out_d > 0
            && local >= duration - out_d
            && local < duration
        {
            (
                spec,
                1.0 - (local - (duration - out_d)) as f64 / out_d as f64,
            )
        } else {
            return None;
        };
        let count = units(spec.unit);
        if count == 0 {
            return None;
        }
        let soft = f64::from(spec.soft);
        let raw = remaining.clamp(0.0, 1.0) * (count as f64 + soft);
        let position = if spec.soft <= 0.0 {
            raw.floor()
        } else {
            (raw * 8.0).round() / 8.0
        };
        Some(RevealValue {
            unit: spec.unit,
            position: position as f32,
            soft: spec.soft,
        })
    }
}

/// The `in` and `out` window lengths: scaled proportionally when they would not fit into the
/// clip together (a lonely window longer than the clip scales to the whole clip).
fn in_out_windows(in_d: i64, out_d: i64, duration: i64) -> (i64, i64) {
    if in_d.saturating_add(out_d) > duration {
        let scale = duration as f64 / (in_d as f64 + out_d as f64);
        (
            (in_d as f64 * scale).round() as i64,
            (out_d as f64 * scale).round() as i64,
        )
    } else {
        (in_d, out_d)
    }
}

/// The manifest of an animation's package when it exists, is an animation and fills `slot`.
fn animation_motion<'a>(
    animation: &ClipAnimation,
    slot: AnimationSlot,
    catalog: &'a EffectCatalog,
) -> Option<(&'a Motion, bool)> {
    let manifest = catalog.get(&animation.effect.id)?;
    if manifest.kind != EffectKind::Animation {
        return None;
    }
    let spec = manifest.animation.as_ref()?;
    if !spec.slots.contains(&slot) {
        return None;
    }
    Some((&spec.motion, spec.looping))
}

/// Composes `motion` into `values`: add position and rotation, multiply scale per axis and
/// opacity. `MotionValues::apply` clamps; the intermediate composition must too, so a motion
/// cannot push a value past the range the next motion multiplies.
fn compose(values: &mut MotionValues, motion: &MotionValues) {
    values.position.x += motion.position.x;
    values.position.y += motion.position.y;
    values.scale.x *= motion.scale.x;
    values.scale.y *= motion.scale.y;
    values.rotation += motion.rotation;
    values.opacity *= motion.opacity;
}

/// The `transition` block of a transition package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransitionSpec {
    /// The duration `SetTransition` uses, snapped to frames and clamped (design §4.5).
    pub default_duration_ms: u32,
}

/// The `matte` block of an effect package (design `local-cutout.md` §6.2): the package reads the
/// matte of its clip ([`crate::cutout`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatteSpec {
    /// How many earlier mattes it reads as well, `0..=`[`MAX_MATTE_HISTORY`].
    pub history: u32,
}

/// A parsed `effect.json`. Every rule of design §3.2 holds when this exists.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectManifest {
    pub id: EffectId,
    /// Positive; raised whenever a stored value changes meaning (ADR-0008 §5).
    pub version: u32,
    pub kind: EffectKind,
    /// A fixed key of [`EffectKind::categories`].
    pub category: String,
    pub name: LocalizedText,
    pub description: Option<LocalizedText>,
    /// Search-only tags, by locale.
    pub tags: BTreeMap<String, Vec<String>>,
    /// `true`: loaded but not listed in the library (internal helpers, and packages with their
    /// own inspector section such as `mask` and `chroma-key`).
    pub hidden: bool,
    /// `true`: at most one instance per clip; adding another replaces it (`effect` kind only,
    /// design `compositing.md`).
    pub single: bool,
    /// How far past the input the effect may draw, a fraction of the input height on each side.
    pub pad: f32,
    /// The engine blends the output with the input by the instance's `mix`; transitions ignore it.
    pub mix: bool,
    /// The instance may name an imported LUT (`EffectInstance.lut`); `adjust` packages only
    /// (task 0540 §A). The engine binds the LUT texture for every package anyway.
    pub lut: bool,
    /// The package needs the clip's matte; `effect` packages only.
    pub matte: Option<MatteSpec>,
    /// The package needs the points of the clip's faces ([`crate::faces`]); `effect` packages only.
    pub faces: bool,
    /// The `float` parameters that do all the work: while every one of them is exactly 0 the engine
    /// skips the package, so the picture stays as it is to the last bit. Empty = never skipped.
    pub idle: Vec<String>,
    /// One to [`MAX_PASSES`] passes; at least one of them is `fx_main`.
    pub passes: Vec<PassSpec>,
    pub params: Vec<ParamSpec>,
    pub migrations: Vec<MigrationStep>,
    pub transition: Option<TransitionSpec>,
    pub animation: Option<AnimationSpec>,
}

impl EffectManifest {
    /// Parses and validates a manifest. `Err` names the offending field (`params[1].min`), which
    /// is all the log line needs to say what the package author has to fix.
    pub fn parse(text: &str) -> Result<Self, PackageError> {
        let value: Value = serde_json::from_str(text)
            .map_err(|err| PackageError::manifest("manifest", err.to_string()))?;
        let object = object_of(&value, "manifest")?;
        no_unknown_keys(
            object,
            "manifest",
            &[
                "id",
                "version",
                "kind",
                "category",
                "name",
                "description",
                "tags",
                "hidden",
                "single",
                "pad",
                "mix",
                "lut",
                "matte",
                "faces",
                "idle",
                "passes",
                "params",
                "migrations",
                "transition",
                "animation",
            ],
        )?;

        let id = EffectId::from_str(string(required(object, "manifest", "id")?, "id")?)
            .map_err(|err| PackageError::manifest("id", err.to_string()))?;
        let version = match object.get("version") {
            None => 1,
            Some(value) => u32_of(value, "version")?,
        };
        if version == 0 {
            return Err(PackageError::manifest("version", "must be at least 1"));
        }
        let kind = effect_kind(required(object, "manifest", "kind")?, "kind")?;
        let category = string(required(object, "manifest", "category")?, "category")?.to_owned();
        if !kind.categories().contains(&category.as_str()) {
            return Err(PackageError::manifest(
                "category",
                format!(
                    "\"{category}\" is not one of the {} categories: {}",
                    kind.keyword(),
                    kind.categories().join(", ")
                ),
            ));
        }
        let name = localized(required(object, "manifest", "name")?, "name")?;
        let description = object
            .get("description")
            .map(|value| localized(value, "description"))
            .transpose()?;
        let tags = match object.get("tags") {
            None => BTreeMap::new(),
            Some(value) => localized_tags(value, "tags")?,
        };
        let hidden = match object.get("hidden") {
            None => false,
            Some(value) => boolean(value, "hidden")?,
        };
        let single = match object.get("single") {
            None => false,
            Some(value) => boolean(value, "single")?,
        };
        if single && kind != EffectKind::Effect {
            return Err(PackageError::manifest(
                "single",
                "only an effect package may be single",
            ));
        }
        let pad = match object.get("pad") {
            None => 0.0,
            Some(value) => {
                let pad = finite(value, "pad")?;
                if !(0.0..=MAX_PAD).contains(&pad) {
                    return Err(PackageError::manifest(
                        "pad",
                        format!("must be between 0 and {MAX_PAD}, got {pad}"),
                    ));
                }
                pad
            }
        };
        let mix = match object.get("mix") {
            None => true,
            Some(value) => boolean(value, "mix")?,
        };
        let lut = match object.get("lut") {
            None => false,
            Some(value) => boolean(value, "lut")?,
        };
        if lut && kind != EffectKind::Adjust {
            return Err(PackageError::manifest(
                "lut",
                "only an adjust package may take a LUT",
            ));
        }
        let matte = parse_matte(object.get("matte"), kind)?;
        let faces = match object.get("faces") {
            None => false,
            Some(value) => boolean(value, "faces")?,
        };
        if faces && kind != EffectKind::Effect {
            return Err(PackageError::manifest(
                "faces",
                "only an effect package may read the faces",
            ));
        }
        let passes = match object.get("passes") {
            None => vec![PassSpec {
                entry: "fx_main".to_owned(),
                scale: PassScale::Full,
            }],
            Some(value) => parse_passes(value)?,
        };
        let params = match object.get("params") {
            None => Vec::new(),
            Some(value) => parse_params(value)?,
        };
        let idle = match object.get("idle") {
            None => Vec::new(),
            Some(value) => parse_idle(value, &params)?,
        };
        let migrations = match object.get("migrations") {
            None => parse_migrations(&Value::Array(Vec::new()), version)?,
            Some(value) => parse_migrations(value, version)?,
        };
        let transition = parse_transition(object.get("transition"), kind)?;
        let animation = parse_animation(object.get("animation"), kind)?;

        Ok(Self {
            id,
            version,
            kind,
            category,
            name,
            description,
            tags,
            hidden,
            single,
            pad,
            mix,
            lut,
            matte,
            faces,
            idle,
            passes,
            params,
            migrations,
            transition,
            animation,
        })
    }

    pub fn param(&self, id: &str) -> Option<&ParamSpec> {
        self.params.iter().find(|param| param.id == id)
    }

    /// Whether `values` leave the picture as it is ([`EffectManifest::idle`]).
    pub fn is_idle(&self, values: &ParamMap) -> bool {
        !self.idle.is_empty()
            && self.idle.iter().all(|id| {
                let default = || self.param(id).map(ParamSpec::default_value);
                values.get(id).cloned().or_else(default) == Some(ParamValue::Number(0.0))
            })
    }

    /// A `filter`, `adjust`, `effect` or `transition` without `shader.wgsl` does not load.
    pub fn needs_shader(&self) -> bool {
        self.kind.needs_shader()
    }

    /// The default duration of `SetTransition` / `SetClipAnimation` (design §4.5, §4.6).
    pub fn default_duration_ms(&self) -> Option<u32> {
        self.transition
            .map(|transition| transition.default_duration_ms)
            .or_else(|| {
                self.animation
                    .as_ref()
                    .map(|animation| animation.default_duration_ms)
            })
    }

    /// The slots an animation package fills; empty for the other kinds.
    pub fn slots(&self) -> &[AnimationSlot] {
        self.animation
            .as_ref()
            .map_or(&[], |animation| &animation.slots)
    }

    /// Whether a `combo` animation repeats every duration (design §4.6); `false` otherwise.
    /// Whether this is a text reveal animation (an `animation.reveal` block, F2.20): it applies
    /// to titles and captions only.
    pub fn text_only(&self) -> bool {
        self.animation.as_ref().is_some_and(|a| a.reveal.is_some())
    }

    pub fn looping(&self) -> bool {
        self.animation
            .as_ref()
            .is_some_and(|animation| animation.looping)
    }

    /// Runs the migration steps for every `from` in `from..self.version` over `params` (design
    /// §3.2: `rename`, then `remove`, then `setIfAbsent`). Returns whether the map changed; the
    /// caller also stores `self.version` in the instance.
    ///
    /// Values are not re-typed here: the caller checks the result with [`EffectCatalog::check`],
    /// and an instance that no longer fits becomes `missing` (ADR-0008 §6), never a load error.
    pub fn migrate_params(&self, from: u32, params: &mut ParamMap) -> bool {
        self.migrate_map(from, params, Clone::clone)
    }

    /// [`Self::migrate_params`] over any map of stored values (an instance stores
    /// `Animated<ParamValue>`): `set_if_absent` values become stored values through `make`.
    pub fn migrate_map<V>(
        &self,
        from: u32,
        params: &mut BTreeMap<String, V>,
        make: impl Fn(&ParamValue) -> V,
    ) -> bool {
        if from >= self.version {
            return false;
        }
        let mut changed = false;
        for step in self.migrations.iter().filter(|step| step.from >= from) {
            for (old, new) in &step.rename {
                if let Some(value) = params.remove(old) {
                    params.insert(new.clone(), value);
                    changed = true;
                }
            }
            for name in &step.remove {
                changed |= params.remove(name).is_some();
            }
            for (name, value) in &step.set_if_absent {
                if !params.contains_key(name) {
                    params.insert(name.clone(), make(value));
                    changed = true;
                }
            }
        }
        changed
    }
}

/// One package as read from disk: the folder name (which must be the manifest's id), the manifest
/// text and the optional shader and preview. What `src-tauri` hands to
/// [`EffectCatalog::from_packages`]; no I/O happens here (ADR-0008 §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSource {
    pub id: String,
    pub manifest: String,
    pub shader: Option<String>,
    pub preview: Option<Vec<u8>>,
}

impl PackageSource {
    /// A source with a manifest and no shader or preview.
    pub fn new(id: impl Into<String>, manifest: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            manifest: manifest.into(),
            shader: None,
            preview: None,
        }
    }
}

/// A loaded package: the parsed manifest plus the files the catalog relays (the engine compiles
/// the shader; the `media://effect` route serves the preview).
#[derive(Debug, Clone)]
pub struct Package {
    pub manifest: EffectManifest,
    shader: Option<Arc<str>>,
    preview: Option<Arc<[u8]>>,
}

impl Package {
    /// The package's `shader.wgsl`, if it has one.
    pub fn shader(&self) -> Option<&str> {
        self.shader.as_deref()
    }

    /// The package's `preview.png` strip, if it has one (design §9.2).
    pub fn preview(&self) -> Option<&[u8]> {
        self.preview.as_deref()
    }
}

/// Every installed package, by id. Immutable once built: `src-tauri` reads the bundled `effects/`
/// folder once at start-up (ADR-0008 §2).
#[derive(Debug, Clone, Default)]
pub struct EffectCatalog {
    packages: BTreeMap<EffectId, Package>,
}

impl EffectCatalog {
    /// Parses every source into a package. A source that fails is left out and reported, so one
    /// broken package never keeps the library (or the app) from starting.
    pub fn from_packages(sources: Vec<PackageSource>) -> (Self, Vec<PackageError>) {
        let mut catalog = Self::default();
        let mut errors = Vec::new();
        for source in sources {
            let folder = source.id.clone();
            if let Err(error) = catalog.load(source) {
                errors.push(error.in_package(&folder));
            }
        }
        (catalog, errors)
    }

    fn load(&mut self, source: PackageSource) -> Result<(), PackageError> {
        let manifest = EffectManifest::parse(&source.manifest)?;
        if manifest.id.as_str() != source.id {
            return Err(PackageError::manifest(
                "id",
                format!(
                    "the manifest id \"{}\" does not match the folder \"{}\"",
                    manifest.id, source.id
                ),
            ));
        }
        let shader = source
            .shader
            .filter(|text| !text.trim().is_empty())
            .map(Arc::from);
        if manifest.needs_shader() && shader.is_none() {
            return Err(PackageError::manifest(
                "shader",
                format!("a {} package needs shader.wgsl", manifest.kind.keyword()),
            ));
        }
        if self.packages.contains_key(&manifest.id) {
            return Err(PackageError::manifest(
                "id",
                format!("duplicate package \"{}\"", manifest.id),
            ));
        }
        self.packages.insert(
            manifest.id.clone(),
            Package {
                manifest,
                shader,
                preview: source.preview.map(Arc::from),
            },
        );
        Ok(())
    }

    /// The manifest of an installed package.
    pub fn get(&self, id: &EffectId) -> Option<&EffectManifest> {
        self.packages.get(id).map(|package| &package.manifest)
    }

    /// The installed package with its shader and preview.
    pub fn package(&self, id: &EffectId) -> Option<&Package> {
        self.packages.get(id)
    }

    /// Every package, sorted by id.
    pub fn packages(&self) -> impl Iterator<Item = &Package> {
        self.packages.values()
    }

    /// The packages at the front of an effect stack that a new instance of `id` goes behind when the
    /// user names no place ([`crate::command::AddEffect::after_leading`]). `None`: it goes to the end.
    ///
    /// Packages that read the matte or the faces need the picture where it was filmed, so they go before
    /// everything that may move it:
    /// - nothing is before [`CUTOUT`], which would cut off what the others draw behind the person;
    /// - a package that reads the matte goes behind `chroma-key` and the others that read it (design
    ///   `local-cutout.md` §6.3);
    /// - one that reads the faces goes behind the same and its own kind, but [`FACE_RESHAPE`] stays the
    ///   last of them: it moves the parts of the face (design `face-retouch.md` §5.4).
    pub fn leading_before(&self, id: &EffectId) -> Option<Vec<EffectId>> {
        let manifest = self.get(id)?;
        if manifest.matte.is_none() && !manifest.faces {
            return None;
        }
        if id.as_str() == CUTOUT {
            return Some(Vec::new());
        }
        let reshapes = id.as_str() == FACE_RESHAPE;
        let leads = |m: &&EffectManifest| {
            m.matte.is_some()
                || m.id.as_str() == CHROMA_KEY
                || (manifest.faces && m.faces && (reshapes || m.id.as_str() != FACE_RESHAPE))
        };
        let manifests = self.packages.values().map(|p| &p.manifest);
        Some(manifests.filter(leads).map(|m| m.id.clone()).collect())
    }

    pub fn len(&self) -> usize {
        self.packages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packages.is_empty()
    }

    /// `Ok` when `instance` can be rendered as stored: a known id, a version that is not newer than
    /// the installed package, and values that fit the manifest (design §3.3).
    ///
    /// An instance stored at an older version is checked against the current manifest, so a value
    /// that still fits passes and one that no longer fits is reported. `Err` never fails a load:
    /// the instance is `missing` and bypassed, and saved back as it was (ADR-0008 §6).
    pub fn check(&self, effect: &EffectRef, params: &ParamMap) -> Result<(), EffectIssue> {
        let Some(manifest) = self.get(&effect.id) else {
            return Err(EffectIssue::Unknown {
                id: effect.id.clone(),
            });
        };
        if effect.version > manifest.version {
            return Err(EffectIssue::NewerVersion {
                id: effect.id.clone(),
                stored: effect.version,
                installed: manifest.version,
            });
        }
        for (name, value) in params {
            let Some(spec) = manifest.param(name) else {
                return Err(EffectIssue::UnknownParam {
                    id: effect.id.clone(),
                    param: name.clone(),
                });
            };
            spec.kind
                .fits(value)
                .map_err(|message| EffectIssue::InvalidValue {
                    id: effect.id.clone(),
                    param: name.clone(),
                    message,
                })?;
        }
        Ok(())
    }
}

/// Why a package was not loaded. `field` names the place in the manifest (`params[1].min`,
/// `category`) and `prefix` names the package folder once the catalog has one, so the log line
/// needs no second argument.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{prefix}{field}: {message}")]
pub struct PackageError {
    /// `package "<id>": ` once loaded from a folder, empty for a bare [`EffectManifest::parse`].
    prefix: String,
    pub field: String,
    pub message: String,
}

impl PackageError {
    fn manifest(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            prefix: String::new(),
            field: field.into(),
            message: message.into(),
        }
    }

    fn in_package(self, package: &str) -> Self {
        Self {
            prefix: format!("package \"{package}\": "),
            ..self
        }
    }
}

/// Why an instance is `missing` (design §3.3, ADR-0008 §6). Not an error of the load: the instance
/// stays in the model, is bypassed and saved back unchanged.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EffectIssue {
    #[error("effect \"{id}\" is not installed")]
    Unknown { id: EffectId },
    #[error("effect \"{id}\" is installed at version {installed}, the project stores {stored}")]
    NewerVersion {
        id: EffectId,
        stored: u32,
        installed: u32,
    },
    #[error("effect \"{id}\" has no parameter \"{param}\"")]
    UnknownParam { id: EffectId, param: String },
    #[error("effect \"{id}\": parameter \"{param}\": {message}")]
    InvalidValue {
        id: EffectId,
        param: String,
        message: String,
    },
}

// ---- parsing helpers ---------------------------------------------------------------------------

fn object_of<'a>(value: &'a Value, field: &str) -> Result<&'a Map<String, Value>, PackageError> {
    value
        .as_object()
        .ok_or_else(|| PackageError::manifest(field, "expected an object"))
}

fn required<'a>(
    object: &'a Map<String, Value>,
    field: &str,
    key: &str,
) -> Result<&'a Value, PackageError> {
    object
        .get(key)
        .ok_or_else(|| PackageError::manifest(format!("{field}.{key}"), "is required"))
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str, PackageError> {
    value
        .as_str()
        .ok_or_else(|| PackageError::manifest(field, "expected a string"))
}

fn boolean(value: &Value, field: &str) -> Result<bool, PackageError> {
    value
        .as_bool()
        .ok_or_else(|| PackageError::manifest(field, "expected true or false"))
}

fn finite(value: &Value, field: &str) -> Result<f32, PackageError> {
    let number = value
        .as_f64()
        .ok_or_else(|| PackageError::manifest(field, "expected a number"))?;
    let number = number as f32;
    number
        .is_finite()
        .then_some(number)
        .ok_or_else(|| PackageError::manifest(field, "expected a finite number"))
}

fn u32_of(value: &Value, field: &str) -> Result<u32, PackageError> {
    let number = value
        .as_u64()
        .ok_or_else(|| PackageError::manifest(field, "expected a whole number"))?;
    u32::try_from(number).map_err(|_| PackageError::manifest(field, "is too large"))
}

fn i32_of(value: &Value, field: &str) -> Result<i32, PackageError> {
    let number = value
        .as_f64()
        .ok_or_else(|| PackageError::manifest(field, "expected a whole number"))?;
    if number.fract() != 0.0 {
        return Err(PackageError::manifest(field, "expected a whole number"));
    }
    if number < f64::from(i32::MIN) || number > f64::from(i32::MAX) {
        return Err(PackageError::manifest(field, "is outside the 32-bit range"));
    }
    Ok(number as i32)
}

fn no_unknown_keys(
    object: &Map<String, Value>,
    field: &str,
    allowed: &[&str],
) -> Result<(), PackageError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(PackageError::manifest(
                format!("{field}.{key}"),
                format!("unknown field; expected one of {}", allowed.join(", ")),
            ));
        }
    }
    Ok(())
}

/// A locale map with `en` required; other locales are optional (ADR-0008 §7).
fn localized(value: &Value, field: &str) -> Result<LocalizedText, PackageError> {
    let object = object_of(value, field)?;
    let mut text = LocalizedText::new();
    for (locale, value) in object {
        let entry = string(value, &format!("{field}.{locale}"))?;
        if locale.is_empty() {
            return Err(PackageError::manifest(field, "a locale key is empty"));
        }
        if entry.trim().is_empty() {
            return Err(PackageError::manifest(
                format!("{field}.{locale}"),
                "is empty",
            ));
        }
        text.insert(locale.clone(), entry.to_owned());
    }
    if !text.contains_key("en") {
        return Err(PackageError::manifest(field, "the `en` locale is required"));
    }
    Ok(text)
}

fn parse_idle(value: &Value, params: &[ParamSpec]) -> Result<Vec<String>, PackageError> {
    let list = value
        .as_array()
        .ok_or_else(|| PackageError::manifest("idle", "expected a list of parameter ids"))?;
    list.iter()
        .enumerate()
        .map(|(index, id)| {
            let field = format!("idle[{index}]");
            let id = string(id, &field)?;
            let float = |p: &ParamSpec| p.id == id && matches!(p.kind, ParamType::Float { .. });
            if !params.iter().any(float) {
                let message = format!("\"{id}\" is not a float parameter of the package");
                return Err(PackageError::manifest(&field, message));
            }
            Ok(id.to_owned())
        })
        .collect()
}

fn localized_tags(
    value: &Value,
    field: &str,
) -> Result<BTreeMap<String, Vec<String>>, PackageError> {
    let object = object_of(value, field)?;
    let mut tags = BTreeMap::new();
    for (locale, list) in object {
        let at = format!("{field}.{locale}");
        let list = list
            .as_array()
            .ok_or_else(|| PackageError::manifest(&at, "expected a list of strings"))?;
        let mut entries = Vec::with_capacity(list.len());
        for (index, tag) in list.iter().enumerate() {
            let tag = string(tag, &format!("{at}[{index}]"))?;
            if tag.trim().is_empty() {
                return Err(PackageError::manifest(format!("{at}[{index}]"), "is empty"));
            }
            entries.push(tag.to_owned());
        }
        tags.insert(locale.clone(), entries);
    }
    if !tags.contains_key("en") {
        return Err(PackageError::manifest(field, "the `en` locale is required"));
    }
    Ok(tags)
}

fn effect_kind(value: &Value, field: &str) -> Result<EffectKind, PackageError> {
    match string(value, field)? {
        "filter" => Ok(EffectKind::Filter),
        "adjust" => Ok(EffectKind::Adjust),
        "effect" => Ok(EffectKind::Effect),
        "transition" => Ok(EffectKind::Transition),
        "animation" => Ok(EffectKind::Animation),
        other => Err(PackageError::manifest(
            field,
            format!("\"{other}\" is not one of filter, adjust, effect, transition, animation"),
        )),
    }
}

fn param_unit(value: &Value, field: &str) -> Result<ParamUnit, PackageError> {
    match string(value, field)? {
        "none" => Ok(ParamUnit::None),
        "fraction" => Ok(ParamUnit::Fraction),
        "percent" => Ok(ParamUnit::Percent),
        "degrees" => Ok(ParamUnit::Degrees),
        "seconds" => Ok(ParamUnit::Seconds),
        other => Err(PackageError::manifest(
            field,
            format!("\"{other}\" is not one of none, fraction, percent, degrees, seconds"),
        )),
    }
}

fn param_ui(value: &Value, field: &str) -> Result<ParamUi, PackageError> {
    match string(value, field)? {
        "slider" => Ok(ParamUi::Slider),
        "angle" => Ok(ParamUi::Angle),
        other => Err(PackageError::manifest(
            field,
            format!("\"{other}\" is not one of slider, angle"),
        )),
    }
}

/// Whether `text` is a WGSL function name (and so a pass entry).
fn is_wgsl_identifier(text: &str) -> bool {
    let mut bytes = text.bytes();
    let starts = bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_');
    starts && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Parameter ids are camelCase ASCII, unique, at most [`MAX_PARAMS`]; `mix` and names starting with
/// `fx` are reserved (design §3.2).
fn validate_param_id(id: &str, field: &str) -> Result<(), PackageError> {
    let valid = id.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && id.bytes().all(|b| b.is_ascii_alphanumeric());
    if !valid {
        return Err(PackageError::manifest(
            field,
            "parameter ids are camelCase ASCII",
        ));
    }
    if id == "mix" {
        return Err(PackageError::manifest(
            field,
            "`mix` is reserved for the instance's intensity",
        ));
    }
    if id.starts_with("fx") {
        return Err(PackageError::manifest(
            field,
            "names starting with `fx` are reserved for the generated prelude",
        ));
    }
    Ok(())
}

fn parse_params(value: &Value) -> Result<Vec<ParamSpec>, PackageError> {
    let list = value
        .as_array()
        .ok_or_else(|| PackageError::manifest("params", "expected a list"))?;
    if list.len() > MAX_PARAMS {
        return Err(PackageError::manifest(
            "params",
            format!(
                "a package has at most {MAX_PARAMS} parameters, got {}",
                list.len()
            ),
        ));
    }
    let mut params: Vec<ParamSpec> = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        let param = parse_param(index, value)?;
        if params.iter().any(|other| other.id == param.id) {
            return Err(PackageError::manifest(
                format!("params[{index}].id"),
                format!("\"{}\" is declared twice", param.id),
            ));
        }
        params.push(param);
    }
    Ok(params)
}

fn parse_param(index: usize, value: &Value) -> Result<ParamSpec, PackageError> {
    let field = format!("params[{index}]");
    let object = object_of(value, &field)?;
    no_unknown_keys(
        object,
        &field,
        &[
            "id", "type", "default", "min", "max", "step", "unit", "ui", "options", "domain",
            "name",
        ],
    )?;
    let id = string(required(object, &field, "id")?, &format!("{field}.id"))?.to_owned();
    validate_param_id(&id, &format!("{field}.id"))?;
    let name = localized(required(object, &field, "name")?, &format!("{field}.name"))?;
    let keyword = string(required(object, &field, "type")?, &format!("{field}.type"))?;
    let default = match keyword {
        // A curve starts neutral; there is nothing to choose.
        "curve" => &Value::Null,
        _ => required(object, &field, "default")?,
    };
    let unit = object
        .get("unit")
        .map(|value| param_unit(value, &format!("{field}.unit")))
        .transpose()?;
    let ui = object
        .get("ui")
        .map(|value| param_ui(value, &format!("{field}.ui")))
        .transpose()?;

    let kind = match keyword {
        "float" => {
            let min = finite(required(object, &field, "min")?, &format!("{field}.min"))?;
            let max = finite(required(object, &field, "max")?, &format!("{field}.max"))?;
            if min > max {
                return Err(PackageError::manifest(
                    format!("{field}.min"),
                    format!("is greater than the maximum {max}"),
                ));
            }
            let default = finite(default, &format!("{field}.default"))?;
            finite_in_range(default, min, max).ok_or_else(|| {
                PackageError::manifest(
                    format!("{field}.default"),
                    format!("is outside the range {min}..={max}"),
                )
            })?;
            let step = match object.get("step") {
                None => None,
                Some(value) => {
                    let step = finite(value, &format!("{field}.step"))?;
                    if step <= 0.0 {
                        return Err(PackageError::manifest(
                            format!("{field}.step"),
                            "must be greater than 0",
                        ));
                    }
                    Some(step)
                }
            };
            ParamType::Float {
                default,
                min,
                max,
                step,
            }
        }
        "int" => {
            let min = i32_of(required(object, &field, "min")?, &format!("{field}.min"))?;
            let max = i32_of(required(object, &field, "max")?, &format!("{field}.max"))?;
            if min > max {
                return Err(PackageError::manifest(
                    format!("{field}.min"),
                    format!("is greater than the maximum {max}"),
                ));
            }
            let default = i32_of(default, &format!("{field}.default"))?;
            if default < min || default > max {
                return Err(PackageError::manifest(
                    format!("{field}.default"),
                    format!("is outside the range {min}..={max}"),
                ));
            }
            ParamType::Int { default, min, max }
        }
        "bool" => ParamType::Bool {
            default: boolean(default, &format!("{field}.default"))?,
        },
        "choice" => {
            let list = required(object, &field, "options")?
                .as_array()
                .ok_or_else(|| {
                    PackageError::manifest(format!("{field}.options"), "expected a list")
                })?;
            if list.is_empty() || list.len() > MAX_CHOICE_OPTIONS {
                return Err(PackageError::manifest(
                    format!("{field}.options"),
                    format!("a choice has 1 to {MAX_CHOICE_OPTIONS} options"),
                ));
            }
            let mut options: Vec<ChoiceOption> = Vec::with_capacity(list.len());
            for (index, option) in list.iter().enumerate() {
                let at = format!("{field}.options[{index}]");
                let object = object_of(option, &at)?;
                no_unknown_keys(object, &at, &["id", "name"])?;
                let id = string(required(object, &at, "id")?, &format!("{at}.id"))?.to_owned();
                if !EffectId::is_valid(&id) {
                    return Err(PackageError::manifest(
                        format!("{at}.id"),
                        "option ids are kebab-case ASCII",
                    ));
                }
                if options.iter().any(|other| other.id == id) {
                    return Err(PackageError::manifest(
                        format!("{at}.id"),
                        format!("\"{id}\" is declared twice"),
                    ));
                }
                let name = localized(required(object, &at, "name")?, &format!("{at}.name"))?;
                options.push(ChoiceOption { id, name });
            }
            let default = string(default, &format!("{field}.default"))?.to_owned();
            if !options.iter().any(|option| option.id == default) {
                return Err(PackageError::manifest(
                    format!("{field}.default"),
                    format!("\"{default}\" is not one of the options"),
                ));
            }
            ParamType::Choice { default, options }
        }
        "color" => ParamType::Color {
            default: string(default, &format!("{field}.default"))?
                .parse()
                .map_err(|_| {
                    PackageError::manifest(
                        format!("{field}.default"),
                        "expected a #rrggbbaa colour",
                    )
                })?,
        },
        "point" => {
            let at = format!("{field}.default");
            let point = object_of(default, &at)?;
            no_unknown_keys(point, &at, &["x", "y"])?;
            ParamType::Point {
                default: Vec2 {
                    x: finite(required(point, &at, "x")?, &format!("{at}.x"))?,
                    y: finite(required(point, &at, "y")?, &format!("{at}.y"))?,
                },
            }
        }
        "curve" => {
            if object.contains_key("default") {
                return Err(PackageError::manifest(
                    format!("{field}.default"),
                    "a curve always starts neutral",
                ));
            }
            let at = format!("{field}.domain");
            ParamType::Curve {
                domain: match string(required(object, &field, "domain")?, &at)? {
                    "tone" => CurveDomain::Tone,
                    "hue" => CurveDomain::Hue,
                    "luma" => CurveDomain::Luma,
                    other => {
                        return Err(PackageError::manifest(
                            at,
                            format!("\"{other}\" is not one of tone, hue, luma"),
                        ));
                    }
                },
            }
        }
        other => {
            return Err(PackageError::manifest(
                format!("{field}.type"),
                format!("\"{other}\" is not one of float, int, bool, choice, color, point, curve"),
            ));
        }
    };

    if object.contains_key("domain") && !matches!(kind, ParamType::Curve { .. }) {
        return Err(PackageError::manifest(
            format!("{field}.domain"),
            "is only for curve parameters",
        ));
    }
    if !matches!(kind, ParamType::Float { .. }) {
        for (name, present) in [("unit", unit.is_some()), ("ui", ui.is_some())] {
            if present {
                return Err(PackageError::manifest(
                    format!("{field}.{name}"),
                    "is only for float parameters",
                ));
            }
        }
    }

    Ok(ParamSpec {
        id,
        name,
        unit,
        ui,
        kind,
    })
}

fn parse_passes(value: &Value) -> Result<Vec<PassSpec>, PackageError> {
    let list = value
        .as_array()
        .ok_or_else(|| PackageError::manifest("passes", "expected a list"))?;
    if list.is_empty() || list.len() > MAX_PASSES {
        return Err(PackageError::manifest(
            "passes",
            format!("a package has 1 to {MAX_PASSES} passes, got {}", list.len()),
        ));
    }
    let mut passes: Vec<PassSpec> = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        let field = format!("passes[{index}]");
        let object = object_of(value, &field)?;
        no_unknown_keys(object, &field, &["entry", "scale"])?;
        let entry = string(
            required(object, &field, "entry")?,
            &format!("{field}.entry"),
        )?
        .to_owned();
        if !is_wgsl_identifier(&entry) {
            return Err(PackageError::manifest(
                format!("{field}.entry"),
                "expected a WGSL function name",
            ));
        }
        if passes.iter().any(|pass| pass.entry == entry) {
            return Err(PackageError::manifest(
                format!("{field}.entry"),
                format!("\"{entry}\" is listed twice"),
            ));
        }
        let scale = match object.get("scale") {
            None => PassScale::Full,
            Some(value) => {
                let at = format!("{field}.scale");
                match finite(value, &at)? {
                    1.0 => PassScale::Full,
                    0.5 => PassScale::Half,
                    0.25 => PassScale::Quarter,
                    scale => {
                        return Err(PackageError::manifest(
                            at,
                            format!("{scale} is not one of 1, 0.5, 0.25"),
                        ));
                    }
                }
            }
        };
        passes.push(PassSpec { entry, scale });
    }
    if passes
        .last()
        .is_some_and(|pass| pass.scale != PassScale::Full)
    {
        return Err(PackageError::manifest(
            format!("passes[{}].scale", passes.len() - 1),
            "the last pass is the output and must be at scale 1",
        ));
    }
    if !passes.iter().any(|pass| pass.entry == "fx_main") {
        return Err(PackageError::manifest(
            "passes",
            "must list `fx_main`, the entry the wrapper calls",
        ));
    }
    Ok(passes)
}

fn parse_migrations(value: &Value, version: u32) -> Result<Vec<MigrationStep>, PackageError> {
    let list = value
        .as_array()
        .ok_or_else(|| PackageError::manifest("migrations", "expected a list"))?;
    let mut steps: Vec<MigrationStep> = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        let field = format!("migrations[{index}]");
        let object = object_of(value, &field)?;
        no_unknown_keys(object, &field, &["from", "rename", "remove", "setIfAbsent"])?;
        let from = u32_of(required(object, &field, "from")?, &format!("{field}.from"))?;
        if from == 0 {
            return Err(PackageError::manifest(
                format!("{field}.from"),
                "must be at least 1",
            ));
        }
        let mut rename = BTreeMap::new();
        if let Some(value) = object.get("rename") {
            let at = format!("{field}.rename");
            let object = object_of(value, &at)?;
            for (old, new) in object {
                let new = string(new, &format!("{at}.{old}"))?.to_owned();
                rename.insert(old.clone(), new);
            }
        }
        let mut remove = Vec::new();
        if let Some(value) = object.get("remove") {
            let at = format!("{field}.remove");
            let list = value
                .as_array()
                .ok_or_else(|| PackageError::manifest(&at, "expected a list"))?;
            for (index, name) in list.iter().enumerate() {
                remove.push(string(name, &format!("{at}[{index}]"))?.to_owned());
            }
        }
        let mut set_if_absent = ParamMap::new();
        if let Some(value) = object.get("setIfAbsent") {
            let at = format!("{field}.setIfAbsent");
            let object = object_of(value, &at)?;
            for (name, value) in object {
                let value: ParamValue = serde_json::from_value(value.clone()).map_err(|err| {
                    PackageError::manifest(format!("{at}.{name}"), err.to_string())
                })?;
                set_if_absent.insert(name.clone(), value);
            }
        }
        steps.push(MigrationStep {
            from,
            rename,
            remove,
            set_if_absent,
        });
    }
    steps.sort_by_key(|step| step.from);
    let mut covered: Vec<u32> = steps.iter().map(|step| step.from).collect();
    let count = covered.len();
    covered.dedup();
    if covered.len() != count {
        return Err(PackageError::manifest(
            "migrations",
            "a version has more than one step",
        ));
    }
    let expected: Vec<u32> = (1..version).collect();
    if covered != expected {
        return Err(PackageError::manifest(
            "migrations",
            format!(
                "version {version} needs exactly one step for every version in 1..{version}, got {covered:?}"
            ),
        ));
    }
    Ok(steps)
}

/// The `matte` block (design `local-cutout.md` §6.2); `history` defaults to 0.
fn parse_matte(value: Option<&Value>, kind: EffectKind) -> Result<Option<MatteSpec>, PackageError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if kind != EffectKind::Effect {
        return Err(PackageError::manifest(
            "matte",
            format!("is only for effect packages, not {}", kind.keyword()),
        ));
    }
    let object = object_of(value, "matte")?;
    no_unknown_keys(object, "matte", &["history"])?;
    let history = match object.get("history") {
        None => 0,
        Some(value) => u32_of(value, "matte.history")?,
    };
    if history > MAX_MATTE_HISTORY {
        return Err(PackageError::manifest(
            "matte.history",
            format!("must be between 0 and {MAX_MATTE_HISTORY}, got {history}"),
        ));
    }
    Ok(Some(MatteSpec { history }))
}

fn parse_transition(
    value: Option<&Value>,
    kind: EffectKind,
) -> Result<Option<TransitionSpec>, PackageError> {
    let Some(value) = value else {
        return if kind == EffectKind::Transition {
            Err(PackageError::manifest(
                "transition",
                "a transition package needs a `transition` block",
            ))
        } else {
            Ok(None)
        };
    };
    if kind != EffectKind::Transition {
        return Err(PackageError::manifest(
            "transition",
            format!("is only for transition packages, not {}", kind.keyword()),
        ));
    }
    let object = object_of(value, "transition")?;
    no_unknown_keys(object, "transition", &["defaultDurationMs"])?;
    let default_duration_ms = u32_of(
        required(object, "transition", "defaultDurationMs")?,
        "transition.defaultDurationMs",
    )?;
    if default_duration_ms == 0 {
        return Err(PackageError::manifest(
            "transition.defaultDurationMs",
            "must be at least 1",
        ));
    }
    Ok(Some(TransitionSpec {
        default_duration_ms,
    }))
}

fn parse_animation(
    value: Option<&Value>,
    kind: EffectKind,
) -> Result<Option<AnimationSpec>, PackageError> {
    let Some(value) = value else {
        return if kind == EffectKind::Animation {
            Err(PackageError::manifest(
                "animation",
                "an animation package needs an `animation` block",
            ))
        } else {
            Ok(None)
        };
    };
    if kind != EffectKind::Animation {
        return Err(PackageError::manifest(
            "animation",
            format!("is only for animation packages, not {}", kind.keyword()),
        ));
    }
    let object = object_of(value, "animation")?;
    no_unknown_keys(
        object,
        "animation",
        &["slots", "defaultDurationMs", "loop", "motion", "reveal"],
    )?;
    let list = required(object, "animation", "slots")?
        .as_array()
        .ok_or_else(|| PackageError::manifest("animation.slots", "expected a list"))?;
    let mut slots: Vec<AnimationSlot> = Vec::with_capacity(list.len());
    for (index, value) in list.iter().enumerate() {
        let slot = match string(value, &format!("animation.slots[{index}]"))? {
            "in" => AnimationSlot::In,
            "out" => AnimationSlot::Out,
            "combo" => AnimationSlot::Combo,
            other => {
                return Err(PackageError::manifest(
                    format!("animation.slots[{index}]"),
                    format!("\"{other}\" is not one of in, out, combo"),
                ));
            }
        };
        if slots.contains(&slot) {
            return Err(PackageError::manifest(
                format!("animation.slots[{index}]"),
                "is listed twice",
            ));
        }
        slots.push(slot);
    }
    if slots.is_empty() {
        return Err(PackageError::manifest(
            "animation.slots",
            "an animation fills at least one of in, out, combo",
        ));
    }
    let default_duration_ms = u32_of(
        required(object, "animation", "defaultDurationMs")?,
        "animation.defaultDurationMs",
    )?;
    if default_duration_ms == 0 {
        return Err(PackageError::manifest(
            "animation.defaultDurationMs",
            "must be at least 1",
        ));
    }
    let looping = match object.get("loop") {
        None => false,
        Some(value) => boolean(value, "animation.loop")?,
    };
    if looping && !slots.contains(&AnimationSlot::Combo) {
        return Err(PackageError::manifest(
            "animation.loop",
            "only a combo animation can repeat",
        ));
    }
    let motion = match object.get("motion") {
        None => Motion::default(),
        Some(value) => parse_motion(value)?,
    };
    let reveal = match object.get("reveal") {
        None => None,
        Some(value) => Some(parse_reveal(value, &slots)?),
    };
    Ok(Some(AnimationSpec {
        slots,
        default_duration_ms,
        looping,
        motion,
        reveal,
    }))
}

/// `animation.reveal`: `{ "unit": "char" | "word", "soft": 0..=8 }` (`soft` optional, 0) on a
/// package whose slots are `in` / `out` only.
fn parse_reveal(value: &Value, slots: &[AnimationSlot]) -> Result<RevealSpec, PackageError> {
    let object = object_of(value, "animation.reveal")?;
    no_unknown_keys(object, "animation.reveal", &["unit", "soft"])?;
    let unit = match string(
        required(object, "animation.reveal", "unit")?,
        "animation.reveal.unit",
    )? {
        "char" => RevealUnit::Char,
        "word" => RevealUnit::Word,
        other => {
            return Err(PackageError::manifest(
                "animation.reveal.unit",
                format!("\"{other}\" is not one of char, word"),
            ));
        }
    };
    let soft = match object.get("soft") {
        None => 0.0,
        Some(value) => value
            .as_f64()
            .map(|v| v as f32)
            .filter(|v| v.is_finite() && REVEAL_SOFT_RANGE.contains(v))
            .ok_or_else(|| {
                PackageError::manifest("animation.reveal.soft", "expected a number in 0..=8")
            })?,
    };
    if slots.contains(&AnimationSlot::Combo) {
        return Err(PackageError::manifest(
            "animation.reveal",
            "a reveal fills only the in and out slots",
        ));
    }
    Ok(RevealSpec { unit, soft })
}

fn parse_motion(value: &Value) -> Result<Motion, PackageError> {
    let object = object_of(value, "animation.motion")?;
    no_unknown_keys(
        object,
        "animation.motion",
        &["opacity", "scale", "position", "rotation"],
    )?;
    let keys = |name: &str| -> Result<Option<&Vec<Value>>, PackageError> {
        let field = format!("animation.motion.{name}");
        match object.get(name) {
            None => Ok(None),
            Some(value) => value
                .as_array()
                .map(Some)
                .ok_or_else(|| PackageError::manifest(field, "expected a list of keys")),
        }
    };
    let scalar = |keys: &[Value], name: &str| -> Result<Vec<MotionKey<f32>>, PackageError> {
        parse_curve(keys, &format!("animation.motion.{name}"), finite)
    };
    let point = |keys: &[Value], name: &str| -> Result<Vec<MotionKey<Vec2>>, PackageError> {
        parse_curve(keys, &format!("animation.motion.{name}"), point_value)
    };
    let mut motion = Motion::default();
    if let Some(curve) = keys("opacity")? {
        motion.opacity = scalar(curve, "opacity")?;
    }
    if let Some(curve) = keys("scale")? {
        motion.scale = point(curve, "scale")?;
    }
    if let Some(curve) = keys("position")? {
        motion.position = point(curve, "position")?;
    }
    if let Some(curve) = keys("rotation")? {
        motion.rotation = scalar(curve, "rotation")?;
    }
    Ok(motion)
}

fn point_value(value: &Value, field: &str) -> Result<Vec2, PackageError> {
    let object = object_of(value, field)?;
    no_unknown_keys(object, field, &["x", "y"])?;
    Ok(Vec2 {
        x: finite(required(object, field, "x")?, &format!("{field}.x"))?,
        y: finite(required(object, field, "y")?, &format!("{field}.y"))?,
    })
}

fn parse_curve<T>(
    keys: &[Value],
    field: &str,
    value_of: impl Fn(&Value, &str) -> Result<T, PackageError>,
) -> Result<Vec<MotionKey<T>>, PackageError> {
    let mut curve: Vec<MotionKey<T>> = Vec::with_capacity(keys.len());
    let mut previous: Option<f32> = None;
    for (index, key) in keys.iter().enumerate() {
        let at = format!("{field}[{index}]");
        let object = object_of(key, &at)?;
        no_unknown_keys(object, &at, &["p", "v", "easing"])?;
        let p = finite(required(object, &at, "p")?, &format!("{at}.p"))?;
        if !(0.0..=1.0).contains(&p) {
            return Err(PackageError::manifest(
                format!("{at}.p"),
                format!("must be in 0..=1, got {p}"),
            ));
        }
        if previous.is_some_and(|previous| p <= previous) {
            return Err(PackageError::manifest(
                format!("{at}.p"),
                "progress values are strictly increasing",
            ));
        }
        previous = Some(p);
        let value = value_of(required(object, &at, "v")?, &format!("{at}.v"))?;
        let easing = match object.get("easing") {
            None => Easing::Linear,
            Some(value) => serde_json::from_value::<Easing>(value.clone())
                .map_err(|err| PackageError::manifest(format!("{at}.easing"), err.to_string()))?,
        };
        curve.push(MotionKey { p, value, easing });
    }
    Ok(curve)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WARM: &str = r#"{
        "id": "warm-film",
        "version": 1,
        "kind": "filter",
        "category": "warm",
        "name": { "en": "Warm film", "pl": "Ciepły film" },
        "description": { "en": "A warm look." },
        "params": [
            { "id": "intensity", "type": "float", "default": 0.6, "min": 0.0, "max": 1.0,
              "step": 0.01, "unit": "fraction", "ui": "slider",
              "name": { "en": "Intensity", "pl": "Intensywność" } }
        ]
    }"#;

    fn manifest(text: &str) -> EffectManifest {
        EffectManifest::parse(text).expect("a valid manifest")
    }

    fn error(text: &str) -> PackageError {
        EffectManifest::parse(text).expect_err("an invalid manifest")
    }

    fn source(id: &str, manifest: &str) -> PackageSource {
        PackageSource {
            id: id.to_owned(),
            manifest: manifest.to_owned(),
            shader: Some(
                "fn fx_main(uv: vec2<f32>) -> vec4<f32> { return vec4<f32>(1.0); }".into(),
            ),
            preview: None,
        }
    }

    #[test]
    fn a_minimal_manifest_gets_the_documented_defaults() {
        let parsed = manifest(WARM);
        assert_eq!(parsed.kind, EffectKind::Filter);
        assert_eq!(parsed.category, "warm");
        assert_eq!(parsed.version, 1);
        assert_eq!(parsed.pad, 0.0);
        assert!(parsed.mix);
        assert!(!parsed.hidden);
        assert!(parsed.migrations.is_empty());
        assert_eq!(
            parsed.passes,
            [PassSpec {
                entry: "fx_main".into(),
                scale: PassScale::Full
            }]
        );
        assert_eq!(parsed.name["pl"], "Ciepły film");
        let intensity = parsed.param("intensity").expect("a parameter");
        assert_eq!(intensity.unit, Some(ParamUnit::Fraction));
        assert_eq!(intensity.ui, Some(ParamUi::Slider));
        assert!(intensity.kind.animatable());
        assert_eq!(intensity.default_value(), ParamValue::Number(0.6));
    }

    #[test]
    fn ids_are_kebab_case_and_at_most_64_bytes() {
        assert!(EffectId::is_valid("gaussian-blur"));
        assert!(EffectId::is_valid("warm-film2"));
        for bad in [
            "",
            "-a",
            "a-",
            "Warm",
            "warm_film",
            "warm--film",
            "a b",
            "żółć",
        ] {
            assert!(!EffectId::is_valid(bad), "{bad}");
        }
        assert!(EffectId::is_valid(&"a".repeat(MAX_EFFECT_ID_LEN)));
        assert!(!EffectId::is_valid(&"a".repeat(MAX_EFFECT_ID_LEN + 1)));
        assert_eq!(
            error(&WARM.replace("\"warm-film\"", "\"Warm_Film\"")).field,
            "id"
        );
    }

    #[test]
    fn an_unknown_category_fails_to_load() {
        let err = error(&WARM.replace("\"warm\"", "\"sunny\""));
        assert_eq!(err.field, "category");
        assert!(err.message.contains("natural"), "{}", err.message);
    }

    #[test]
    fn a_category_of_another_kind_fails_too() {
        let err = error(&WARM.replace("\"warm\"", "\"blur\""));
        assert_eq!(err.field, "category");
    }

    #[test]
    fn the_english_name_is_required() {
        let err = error(&WARM.replace("\"en\": \"Warm film\", ", ""));
        assert_eq!(err.field, "name");
        let err = error(&WARM.replace("\"en\": \"Warm film\"", "\"de\": \"Warm\""));
        assert_eq!(err.field, "name");
        let err = error(&WARM.replace("\"en\": \"Warm film\", ", "\"\": \"Warm film\", "));
        assert_eq!(err.field, "name");
    }

    #[test]
    fn fields_the_parser_does_not_implement_are_rejected() {
        let err = error(&WARM.replace(
            "\"kind\": \"filter\",",
            "\"kind\": \"filter\", \"glow\": 1,",
        ));
        assert_eq!(err.field, "manifest.glow");
    }

    #[test]
    fn parameter_ids_are_camel_case_and_reserved_names_are_refused() {
        for bad in ["Mix", "intensity_v", "9lives", "fxRadius", "mix"] {
            let text = WARM.replace("\"intensity\"", &format!("\"{bad}\""));
            let err = error(&text);
            assert_eq!(err.field, "params[0].id", "{bad}");
        }
        let reserved = error(&WARM.replace("\"intensity\"", "\"fxRadius\""));
        assert!(reserved.message.contains("reserved"), "{reserved}");
        // A valid camelCase id still loads.
        assert!(EffectManifest::parse(&WARM.replace("\"intensity\"", "\"warmIntensity\"")).is_ok());
    }

    #[test]
    fn duplicate_parameters_are_refused() {
        let text = WARM.replace(
            "\"params\": [",
            "\"params\": [ { \"id\": \"intensity\", \"type\": \"bool\", \"default\": false, \
             \"name\": { \"en\": \"Twice\" } },",
        );
        let err = error(&text);
        assert_eq!(err.field, "params[1].id");
    }

    #[test]
    fn at_most_32_parameters() {
        let param = |i: usize| {
            format!(
                "{{ \"id\": \"p{i}\", \"type\": \"bool\", \"default\": false, \
                 \"name\": {{ \"en\": \"P\" }} }}"
            )
        };
        let text = |count: usize| {
            let params: Vec<String> = (0..count).map(param).collect();
            format!(
                "{{ \"id\": \"many\", \"kind\": \"effect\", \"category\": \"basic\", \
                 \"name\": {{ \"en\": \"Many\" }}, \"params\": [ {} ] }}",
                params.join(", ")
            )
        };
        assert_eq!(error(&text(MAX_PARAMS + 1)).field, "params");
        assert_eq!(manifest(&text(MAX_PARAMS)).params.len(), MAX_PARAMS);
    }

    #[test]
    fn defaults_must_be_inside_the_range() {
        let err = error(&WARM.replace("\"default\": 0.6", "\"default\": 1.6"));
        assert_eq!(err.field, "params[0].default");
        let err = error(&WARM.replace("\"min\": 0.0, \"max\": 1.0", "\"min\": 1.0, \"max\": 0.0"));
        assert_eq!(err.field, "params[0].min");
        let err = error(&WARM.replace("\"step\": 0.01", "\"step\": 0.0"));
        assert_eq!(err.field, "params[0].step");
    }

    /// An `effect` manifest `id` with `extra` keys.
    fn effect_text(id: &str, extra: &str) -> String {
        format!(
            r#"{{ "id": "{id}", "kind": "effect", "category": "basic",
                  "name": {{ "en": "Effect" }}{extra} }}"#
        )
    }

    #[test]
    fn the_matte_block_is_optional_and_checked() {
        let matte = |json: &str| effect_text("person", &format!(", \"matte\": {json}"));
        assert_eq!(manifest(&effect_text("plain", "")).matte, None);
        for (json, history) in [
            ("{}", 0),
            (r#"{ "history": 0 }"#, 0),
            (r#"{ "history": 6 }"#, 6),
        ] {
            assert_eq!(manifest(&matte(json)).matte, Some(MatteSpec { history }));
        }
        for (json, field) in [
            (r#"{ "history": 7 }"#, "matte.history"),
            (r#"{ "history": -1 }"#, "matte.history"),
            (r#"{ "history": 1.5 }"#, "matte.history"),
            (r#"{ "past": 1 }"#, "matte.past"),
            ("true", "matte"),
        ] {
            assert_eq!(error(&matte(json)).field, field, "{json}");
        }
        let filter = WARM.replace("\"version\": 1,", "\"version\": 1, \"matte\": {},");
        assert_eq!(error(&filter).field, "matte");
    }

    #[test]
    fn packages_that_read_the_matte_go_behind_the_ones_that_make_the_picture_transparent() {
        let package = |id: &str, extra: &str| source(id, &effect_text(id, extra));
        let (catalog, errors) = EffectCatalog::from_packages(vec![
            package("cutout", ", \"matte\": {}, \"single\": true"),
            package("person-trail", ", \"matte\": { \"history\": 6 }"),
            package("chroma-key", ""),
            package("shake", ""),
        ]);
        assert_eq!(errors, []);
        let leading = |id: &str| {
            let ids = catalog.leading_before(&id.parse().unwrap())?;
            Some(ids.iter().map(EffectId::to_string).collect::<Vec<_>>())
        };
        let front = ["chroma-key", "cutout", "person-trail"].map(String::from);
        assert_eq!(leading("person-trail"), Some(front.to_vec()));
        assert_eq!(leading("cutout"), Some(vec![]), "first");
        for other in ["shake", "chroma-key", "not-installed"] {
            assert_eq!(leading(other), None, "{other}");
        }
    }

    #[test]
    fn packages_that_read_the_faces_go_first_and_the_one_that_moves_them_last() {
        let package = |id: &str, extra: &str| source(id, &effect_text(id, extra));
        let (catalog, errors) = EffectCatalog::from_packages(vec![
            package("cutout", ", \"matte\": {}, \"single\": true"),
            package("makeup", ", \"faces\": true"),
            package("skin-smooth", ", \"faces\": true"),
            package("face-reshape", ", \"faces\": true"),
            package("shake", ""),
        ]);
        assert_eq!(errors, []);
        assert!(catalog.get(&"makeup".parse().unwrap()).unwrap().faces);
        let leading = |id: &str| {
            let ids = catalog.leading_before(&id.parse().unwrap())?;
            Some(ids.iter().map(EffectId::to_string).collect::<Vec<_>>())
        };
        let colours = ["cutout", "makeup", "skin-smooth"].map(String::from);
        assert_eq!(leading("makeup"), Some(colours.to_vec()));
        let all = ["cutout", "face-reshape", "makeup", "skin-smooth"].map(String::from);
        assert_eq!(leading("face-reshape"), Some(all.to_vec()));
        assert_eq!(leading("shake"), None);
        assert_eq!(error(&effect_text("p", ", \"faces\": 1")).field, "faces");
        let filter = WARM.replace("\"version\": 1,", "\"version\": 1, \"faces\": true,");
        assert_eq!(error(&filter).field, "faces");
    }

    #[test]
    fn a_package_is_idle_while_its_named_parameters_are_zero() {
        let float = |id: &str, default: f32| {
            format!(
                "{{ \"id\": \"{id}\", \"type\": \"float\", \"name\": {{ \"en\": \"{id}\" }}, \
                 \"min\": -1, \"max\": 1, \"default\": {default} }}"
            )
        };
        let params = format!(
            "\"params\": [{}, {}]",
            float("slim", 0.3),
            float("jaw", 0.0)
        );
        let text = |idle: &str| effect_text("p", &format!(", \"idle\": {idle}, {params}"));
        let manifest = EffectManifest::parse(&text("[\"slim\", \"jaw\"]")).unwrap();
        let slim = |value| ParamMap::from([("slim".to_owned(), ParamValue::Number(value))]);
        assert!(manifest.is_idle(&slim(0.0)));
        assert!(!manifest.is_idle(&slim(-0.1)) && !manifest.is_idle(&ParamMap::new()));
        assert!(
            !EffectManifest::parse(&text("[]"))
                .unwrap()
                .is_idle(&slim(0.0))
        );
        assert_eq!(error(&text("[\"slim\", \"nose\"]")).field, "idle[1]");
    }

    #[test]
    fn units_and_widgets_are_for_float_parameters_only() {
        const BOOL: &str = r#"{
            "id": "flag",
            "kind": "effect",
            "category": "basic",
            "name": { "en": "Flag" },
            "params": [ { "id": "invert", "type": "bool", "default": false,
                          "unit": "none", "name": { "en": "Invert" } } ]
        }"#;
        assert_eq!(error(BOOL).field, "params[0].unit");
        let widget = BOOL.replace("\"unit\": \"none\"", "\"ui\": \"angle\"");
        assert_eq!(error(&widget).field, "params[0].ui");
    }

    const CHOICE: &str = r##"{
        "id": "blur",
        "version": 1,
        "kind": "effect",
        "category": "blur",
        "name": { "en": "Blur" },
        "params": [
            { "id": "mode", "type": "choice", "default": "soft",
              "options": [ { "id": "soft", "name": { "en": "Soft" } },
                           { "id": "hard", "name": { "en": "Hard" } } ],
              "name": { "en": "Mode" } },
            { "id": "radius", "type": "float", "default": 0.02, "min": 0.0, "max": 0.2,
              "name": { "en": "Radius" } },
            { "id": "segments", "type": "int", "default": 6, "min": 2, "max": 16,
              "name": { "en": "Segments" } },
            { "id": "invert", "type": "bool", "default": false, "name": { "en": "Invert" } },
            { "id": "tint", "type": "color", "default": "#ffffffff", "name": { "en": "Tint" } },
            { "id": "center", "type": "point", "default": { "x": 0.5, "y": 0.5 },
              "name": { "en": "Centre" } }
        ]
    }"##;

    #[test]
    fn every_parameter_type_round_trips_its_default() {
        let parsed = manifest(CHOICE);
        assert_eq!(parsed.params.len(), 6);
        let mode = parsed.param("mode").expect("a choice");
        assert!(!mode.kind.animatable());
        assert_eq!(mode.default_value(), ParamValue::Choice("soft".to_owned()));
        let segments = parsed.param("segments").expect("an int");
        assert_eq!(segments.default_value(), ParamValue::Number(6.0));
        assert!(segments.kind.animatable());
        let tint = parsed.param("tint").expect("a colour");
        assert_eq!(
            tint.default_value(),
            ParamValue::Color(Rgba8::rgb(0xff, 0xff, 0xff))
        );
        let center = parsed.param("center").expect("a point");
        assert_eq!(
            center.default_value(),
            ParamValue::Point(Vec2 { x: 0.5, y: 0.5 })
        );
        assert!(!parsed.param("invert").expect("a bool").kind.animatable());

        // Every default serializes to the JSON the manifest wrote.
        for value in [
            mode.default_value(),
            segments.default_value(),
            tint.default_value(),
            center.default_value(),
            parsed.param("invert").expect("a bool").default_value(),
            parsed.param("radius").expect("a float").default_value(),
        ] {
            let json = serde_json::to_value(&value).expect("a value");
            assert_eq!(
                serde_json::from_value::<ParamValue>(json).unwrap(),
                value,
                "round trip of {value:?}"
            );
        }
    }

    #[test]
    fn choice_rules_are_checked() {
        let err = error(&CHOICE.replace("\"default\": \"soft\"", "\"default\": \"medium\""));
        assert_eq!(err.field, "params[0].default");
        let err = error(&CHOICE.replace("\"id\": \"hard\"", "\"id\": \"Hard\""));
        assert_eq!(err.field, "params[0].options[1].id");

        // One option is allowed; none is not.
        let one = CHOICE.replace(
            ",\n                           { \"id\": \"hard\", \"name\": { \"en\": \"Hard\" } }",
            "",
        );
        assert_ne!(one, CHOICE);
        assert_eq!(
            manifest(&one).param("mode").unwrap().kind.keyword(),
            "choice"
        );
        let empty = one.replace(
            "[ { \"id\": \"soft\", \"name\": { \"en\": \"Soft\" } } ]",
            "[]",
        );
        assert_eq!(error(&empty).field, "params[0].options");
    }

    #[test]
    fn numbers_must_be_whole_and_in_range() {
        let err = error(&CHOICE.replace("\"default\": 6", "\"default\": 6.5"));
        assert_eq!(err.field, "params[2].default");
        let err = error(&CHOICE.replace("\"default\": 6", "\"default\": 20"));
        assert_eq!(err.field, "params[2].default");
        let err = error(&CHOICE.replace("\"default\": \"#ffffffff\"", "\"default\": \"white\""));
        assert_eq!(err.field, "params[4].default");
        let err = error(&CHOICE.replace(
            "\"type\": \"point\"",
            "\"type\": \"point\", \"unit\": \"fraction\"",
        ));
        assert_eq!(err.field, "params[5].unit");
    }

    const VERSIONED: &str = r#"{
        "id": "blur",
        "version": 3,
        "kind": "effect",
        "category": "blur",
        "name": { "en": "Blur" },
        "params": [
            { "id": "radius", "type": "float", "default": 0.02, "min": 0.0, "max": 0.2,
              "name": { "en": "Radius" } }
        ],
        "migrations": [
            { "from": 1, "rename": { "amount": "radius" }, "remove": ["quality"], "setIfAbsent": { "radius": 0.05 } }, { "from": 2, "setIfAbsent": { "radius": 0.02 } }
        ]
    }"#;

    #[test]
    fn every_version_bump_needs_its_step() {
        assert_eq!(manifest(VERSIONED).version, 3);
        let missing = VERSIONED.replace(
            ", { \"from\": 2, \"setIfAbsent\": { \"radius\": 0.02 } }",
            "",
        );
        let err = error(&missing);
        assert_eq!(err.field, "migrations");
        let duplicate = VERSIONED.replace("\"from\": 2,", "\"from\": 1,");
        assert_eq!(error(&duplicate).field, "migrations");
        let extra = VERSIONED.replace(
            "{ \"from\": 2, \"setIfAbsent\": { \"radius\": 0.02 } }",
            "{ \"from\": 2 }, { \"from\": 3 }",
        );
        assert_eq!(error(&extra).field, "migrations");
        // A version 1 package has no steps at all.
        assert_eq!(
            error(&WARM.replace("\"version\": 1", "\"version\": 2")).field,
            "migrations"
        );
    }

    #[test]
    fn migration_steps_run_in_order_and_report_a_change() {
        let parsed = manifest(VERSIONED);
        let mut params = ParamMap::from([
            ("amount".to_owned(), ParamValue::Number(0.1)),
            ("quality".to_owned(), ParamValue::Number(2.0)),
        ]);
        assert!(parsed.migrate_params(1, &mut params));
        assert_eq!(
            params,
            ParamMap::from([("radius".to_owned(), ParamValue::Number(0.1))])
        );
        // Nothing left to migrate: no change.
        assert!(!parsed.migrate_params(3, &mut params));

        // A value the manifest no longer accepts is reported by `check`, not by the migration.
        let mut too_wide = ParamMap::from([("amount".to_owned(), ParamValue::Number(0.9))]);
        assert!(parsed.migrate_params(1, &mut too_wide));
        let (catalog, errors) = EffectCatalog::from_packages(vec![source("blur", VERSIONED)]);
        assert!(errors.is_empty(), "{errors:?}");
        let effect = EffectRef {
            id: parsed.id.clone(),
            version: 1,
        };
        assert!(matches!(
            catalog.check(&effect, &too_wide),
            Err(EffectIssue::InvalidValue { ref param, .. }) if param == "radius"
        ));
    }

    #[test]
    fn set_if_absent_fills_only_missing_values() {
        let parsed = manifest(VERSIONED);
        let mut params = ParamMap::from([("radius".to_owned(), ParamValue::Number(0.1))]);
        assert!(!parsed.migrate_params(2, &mut params), "nothing to do");
        assert_eq!(params["radius"], ParamValue::Number(0.1));
        let mut empty = ParamMap::new();
        assert!(parsed.migrate_params(2, &mut empty));
        assert_eq!(empty["radius"], ParamValue::Number(0.02));
    }

    const PASSES: &str = r#"{
        "id": "blur",
        "version": 1,
        "kind": "effect",
        "category": "blur",
        "name": { "en": "Blur" },
        "passes": [ { "entry": "blur_h", "scale": 0.5 }, { "entry": "blur_v", "scale": 0.5 },
                    { "entry": "fx_main" } ]
    }"#;

    #[test]
    fn pass_rules_are_checked() {
        let parsed = manifest(PASSES);
        assert_eq!(parsed.passes.len(), 3);
        assert_eq!(parsed.passes[0].scale, PassScale::Half);
        assert_eq!(parsed.passes[0].scale.factor(), 0.5);
        assert_eq!(parsed.passes[2].scale, PassScale::Full);

        let err = error(&PASSES.replace(
            "{ \"entry\": \"fx_main\" }",
            "{ \"entry\": \"fx_main\", \"scale\": 0.25 }",
        ));
        assert_eq!(err.field, "passes[2].scale");
        let err = error(&PASSES.replace("\"scale\": 0.5 }", "\"scale\": 0.3 }"));
        assert_eq!(err.field, "passes[0].scale");
        let err = error(&PASSES.replace("{ \"entry\": \"fx_main\" }", "{ \"entry\": \"blur_h\" }"));
        assert_eq!(err.field, "passes[2].entry");
        let err = error(&PASSES.replace("{ \"entry\": \"fx_main\" }", "{ \"entry\": \"output\" }"));
        assert_eq!(err.field, "passes");
        let err = error(&PASSES.replace("\"entry\": \"blur_v\"", "\"entry\": \"blur h\""));
        assert_eq!(err.field, "passes[1].entry");
        let too_many = PASSES.replace(
            "{ \"entry\": \"fx_main\" }",
            "{ \"entry\": \"a1\", \"scale\": 0.25 }, { \"entry\": \"a2\", \"scale\": 0.25 }, { \"entry\": \"fx_main\" }",
        );
        assert_eq!(error(&too_many).field, "passes");
    }

    #[test]
    fn pad_stays_inside_its_range() {
        let err = error(&WARM.replace("\"params\":", "\"pad\": 0.6, \"params\":"));
        assert_eq!(err.field, "pad");
        assert_eq!(
            manifest(&WARM.replace("\"params\":", "\"pad\": 0.5, \"params\":")).pad,
            0.5
        );
    }

    #[test]
    fn transition_and_animation_blocks_belong_to_their_kind() {
        const CROSS: &str = r#"{
            "id": "cross-dissolve",
            "version": 1,
            "kind": "transition",
            "category": "basic",
            "name": { "en": "Cross dissolve" },
            "transition": { "defaultDurationMs": 500 }
        }"#;
        let parsed = manifest(CROSS);
        assert_eq!(parsed.default_duration_ms(), Some(500));
        // The block is required for a transition package and refused by every other kind.
        let without = CROSS.replace(
            "\"transition\": { \"defaultDurationMs\": 500 }",
            "\"hidden\": false",
        );
        assert_eq!(error(&without).field, "transition");
        assert_eq!(
            error(&WARM.replace(
                "\"params\":",
                "\"transition\": { \"defaultDurationMs\": 500 }, \"params\":"
            ))
            .field,
            "transition"
        );

        const ZOOM: &str = r#"{
            "id": "zoom-in",
            "version": 1,
            "kind": "animation",
            "category": "zoom",
            "name": { "en": "Zoom in" },
            "animation": {
                "slots": ["in", "combo"],
                "defaultDurationMs": 600,
                "loop": true,
                "motion": {
                    "opacity": [ { "p": 0, "v": 0 }, { "p": 1, "v": 1, "easing": "easeOut" } ],
                    "scale": [ { "p": 0, "v": { "x": 0.8, "y": 0.8 } },
                               { "p": 1, "v": { "x": 1, "y": 1 }, "easing": "easeOut" } ]
                }
            }
        }"#;
        let parsed = manifest(ZOOM);
        assert_eq!(parsed.slots(), [AnimationSlot::In, AnimationSlot::Combo]);
        assert_eq!(parsed.default_duration_ms(), Some(600));
        let animation = parsed.animation.as_ref().expect("an animation block");
        assert!(animation.looping);
        assert_eq!(animation.motion.opacity.len(), 2);
        assert_eq!(animation.motion.opacity[1].easing, Easing::EaseOut);
        assert_eq!(animation.motion.opacity[1].value, 1.0);
        assert_eq!(animation.motion.scale[0].value, Vec2 { x: 0.8, y: 0.8 });
        assert!(animation.motion.rotation.is_empty());
        // An animation needs no shader.
        assert!(!parsed.needs_shader());

        let no_slots = ZOOM.replace("\"slots\": [\"in\", \"combo\"]", "\"slots\": []");
        assert_eq!(error(&no_slots).field, "animation.slots");
        let loop_without_combo =
            ZOOM.replace("\"slots\": [\"in\", \"combo\"]", "\"slots\": [\"in\"]");
        assert_eq!(error(&loop_without_combo).field, "animation.loop");
        let backwards = ZOOM
            .replace(
                "{ \"p\": 1, \"v\": 1, \"easing\": \"easeOut\" }",
                "{ \"p\": 0.5, \"v\": 1, \"easing\": \"easeOut\" }",
            )
            .replace("{ \"p\": 0, \"v\": 0 }", "{ \"p\": 0.9, \"v\": 0 }");
        assert_eq!(error(&backwards).field, "animation.motion.opacity[1].p");
        let unknown_motion = ZOOM.replace("\"opacity\":", "\"hue\": [], \"opacity\":");
        assert_eq!(error(&unknown_motion).field, "animation.motion.hue");
        assert_eq!(
            error(&WARM.replace(
                "\"params\":",
                "\"animation\": { \"slots\": [\"in\"], \"defaultDurationMs\": 1 }, \"params\":"
            ))
            .field,
            "animation"
        );
    }

    #[test]
    fn the_catalog_leaves_out_what_does_not_load() {
        let (catalog, errors) = EffectCatalog::from_packages(vec![
            source("warm-film", WARM),
            // The folder and the manifest disagree.
            source("other-folder", CHOICE),
            // A filter without a shader.
            PackageSource {
                shader: None,
                ..source("blur", CHOICE)
            },
            // Broken JSON.
            source("broken", "{ nope"),
        ]);
        assert_eq!(catalog.len(), 1);
        assert!(catalog.get(&"warm-film".parse().unwrap()).is_some());
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert!(
            errors[0]
                .to_string()
                .starts_with("package \"other-folder\": "),
            "{}",
            errors[0]
        );
        assert!(errors.iter().any(|err| err.field == "shader"), "{errors:?}");
        assert!(
            errors.iter().any(|err| err.field == "manifest"),
            "{errors:?}"
        );
        assert!(
            catalog
                .packages()
                .map(|package| package.manifest.id.as_str())
                .eq(["warm-film"])
        );
        assert!(catalog.get(&"missing".parse().unwrap()).is_none());
    }

    #[test]
    fn duplicate_packages_keep_the_first() {
        let mut first = source("warm-film", WARM);
        first.preview = Some(vec![1, 2, 3]);
        let (catalog, errors) =
            EffectCatalog::from_packages(vec![first, source("warm-film", WARM)]);
        assert_eq!(catalog.len(), 1);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, "id");
        let package = catalog
            .package(&"warm-film".parse().unwrap())
            .expect("a package");
        assert_eq!(package.preview(), Some(&[1, 2, 3][..]));
        assert!(package.shader().is_some());
    }

    #[test]
    fn check_reports_unknown_ids_newer_versions_and_values_that_do_not_fit() {
        let (catalog, errors) = EffectCatalog::from_packages(vec![source("blur", CHOICE)]);
        assert!(errors.is_empty(), "{errors:?}");
        let id: EffectId = "blur".parse().unwrap();
        let reference = |version| EffectRef {
            id: id.clone(),
            version,
        };
        assert_eq!(catalog.check(&reference(1), &ParamMap::new()), Ok(()));
        assert_eq!(
            catalog.check(&reference(2), &ParamMap::new()),
            Err(EffectIssue::NewerVersion {
                id: id.clone(),
                stored: 2,
                installed: 1
            })
        );
        let unknown = EffectRef {
            id: "missing".parse().unwrap(),
            version: 1,
        };
        assert!(matches!(
            catalog.check(&unknown, &ParamMap::new()),
            Err(EffectIssue::Unknown { .. })
        ));

        let fits = ParamMap::from([
            ("radius".to_owned(), ParamValue::Number(0.1)),
            ("mode".to_owned(), ParamValue::Choice("hard".into())),
            ("segments".to_owned(), ParamValue::Number(4.0)),
        ]);
        assert_eq!(catalog.check(&reference(1), &fits), Ok(()));
        for (name, value) in [
            ("radius", ParamValue::Number(0.5)),
            ("radius", ParamValue::Bool(true)),
            ("mode", ParamValue::Choice("medium".into())),
            ("segments", ParamValue::Number(4.5)),
            ("segments", ParamValue::Number(-1.0)),
            ("tint", ParamValue::Choice("soft".into())),
        ] {
            let params = ParamMap::from([(name.to_owned(), value.clone())]);
            match catalog.check(&reference(1), &params) {
                Err(EffectIssue::InvalidValue { param, .. }) => assert_eq!(param, name),
                other => panic!("{name} {value:?}: {other:?}"),
            }
        }
        let extra = ParamMap::from([("glow".to_owned(), ParamValue::Number(1.0))]);
        assert!(matches!(
            catalog.check(&reference(1), &extra),
            Err(EffectIssue::UnknownParam { .. })
        ));
    }

    const FADE: &str = r#"{
        "id": "fade-in",
        "version": 1,
        "kind": "animation",
        "category": "fade",
        "name": { "en": "Fade in", "pl": "Wjazd" },
        "animation": {
            "slots": ["in"],
            "defaultDurationMs": 500,
            "motion": {
                "opacity": [
                    { "p": 0.0, "v": 0.0 },
                    { "p": 1.0, "v": 1.0, "easing": "easeOut" }
                ]
            }
        }
    }"#;

    const FADE_OUT: &str = r#"{
        "id": "fade-out",
        "version": 1,
        "kind": "animation",
        "category": "fade",
        "name": { "en": "Fade out" },
        "animation": {
            "slots": ["out"],
            "defaultDurationMs": 500,
            "motion": {
                "opacity": [
                    { "p": 0.0, "v": 1.0 },
                    { "p": 1.0, "v": 0.0 }
                ]
            }
        }
    }"#;

    const PULSE: &str = r#"{
        "id": "pulse",
        "version": 1,
        "kind": "animation",
        "category": "other",
        "name": { "en": "Pulse" },
        "animation": {
            "slots": ["combo"],
            "defaultDurationMs": 1000,
            "loop": true,
            "motion": {
                "scale": [
                    { "p": 0.0, "v": { "x": 1.0, "y": 1.0 } },
                    { "p": 0.5, "v": { "x": 1.5, "y": 1.5 } },
                    { "p": 1.0, "v": { "x": 1.0, "y": 1.0 } }
                ]
            }
        }
    }"#;

    fn animation_catalog() -> EffectCatalog {
        let (catalog, errors) = EffectCatalog::from_packages(vec![
            source("fade-in", FADE),
            source("fade-out", FADE_OUT),
            source("pulse", PULSE),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
        catalog
    }

    fn animation(effect: &str, duration: i64) -> ClipAnimation {
        ClipAnimation {
            effect: EffectRef {
                id: EffectId::from_str(effect).unwrap(),
                version: 1,
            },
            duration: Time(duration),
        }
    }

    #[test]
    fn motion_curves_interpolate_with_easing_and_hold_their_edges() {
        let motion = Motion {
            opacity: vec![
                MotionKey {
                    p: 0.0,
                    value: 0.0,
                    easing: Easing::Linear,
                },
                MotionKey {
                    p: 1.0,
                    value: 1.0,
                    easing: Easing::Linear,
                },
            ],
            rotation: vec![MotionKey {
                p: 0.0,
                value: -90.0,
                easing: Easing::Linear,
            }],
            ..Motion::default()
        };
        assert_eq!(motion.values_at(-1.0).opacity, 0.0);
        assert_eq!(motion.values_at(2.0).opacity, 1.0);
        assert!(motion.values_at(0.5).opacity == 0.5);
        assert_eq!(motion.values_at(0.5).rotation, -90.0);
        assert_eq!(motion.values_at(0.5).scale, Vec2::ONE);
    }

    #[test]
    fn in_runs_at_the_start_out_at_the_end_and_short_clips_scale_both() {
        let catalog = animation_catalog();
        let animations = ClipAnimations {
            r#in: Some(animation("fade-in", 500)),
            // `fade-in` fills only the in slot, so this out animation is skipped.
            out: Some(animation("fade-in", 500)),
            combo: None,
        };
        let duration = Time(2000);
        assert_eq!(
            animations.values_at(duration, Time(0), &catalog).opacity,
            0.0
        );
        assert!(animations.values_at(duration, Time(499), &catalog).opacity > 0.99);
        assert_eq!(
            animations.values_at(duration, Time(1900), &catalog).opacity,
            1.0,
            "the out slot is skipped"
        );

        // Both valid windows scale by D / (d_in + d_out): the in window ends at 450.
        let scaled = ClipAnimations {
            r#in: Some(animation("fade-in", 900)),
            out: Some(animation("fade-out", 900)),
            combo: None,
        };
        let short = Time(900);
        assert!(scaled.values_at(short, Time(449), &catalog).opacity < 1.0);
        assert_eq!(scaled.values_at(short, Time(450), &catalog).opacity, 1.0);
    }

    #[test]
    fn a_lone_in_window_longer_than_the_clip_scales_to_fit() {
        let catalog = animation_catalog();
        let animations = ClipAnimations {
            r#in: Some(animation("fade-in", 2000)),
            ..ClipAnimations::default()
        };
        let duration = Time(1000);
        assert_eq!(
            animations.values_at(duration, Time(0), &catalog).opacity,
            0.0
        );
        assert!(animations.values_at(duration, Time(500), &catalog).opacity > 0.49);
        assert!(animations.values_at(duration, Time(999), &catalog).opacity > 0.99);
    }

    #[test]
    fn out_runs_at_the_end_and_reaches_gone() {
        let catalog = animation_catalog();
        let animations = ClipAnimations {
            out: Some(animation("fade-out", 500)),
            ..ClipAnimations::default()
        };
        let duration = Time(2000);
        assert_eq!(
            animations.values_at(duration, Time(0), &catalog).opacity,
            1.0
        );
        assert_eq!(
            animations.values_at(duration, Time(1500), &catalog).opacity,
            1.0,
            "the out window starts at the clip's end minus its duration"
        );
        assert!(animations.values_at(duration, Time(1750), &catalog).opacity < 1.0);
        assert_eq!(
            animations.values_at(duration, Time(2000), &catalog).opacity,
            0.0,
            "an out animation is authored rest to gone"
        );
    }

    #[test]
    fn a_looping_combo_repeats_every_duration() {
        let catalog = animation_catalog();
        let animations = ClipAnimations {
            combo: Some(animation("pulse", 400)),
            ..ClipAnimations::default()
        };
        let duration = Time(10_000);
        // At the start of each 400-flick period the scale is 1 again; halfway it is 1.5.
        assert_eq!(
            animations.values_at(duration, Time(0), &catalog).scale.x,
            1.0
        );
        assert!(animations.values_at(duration, Time(200), &catalog).scale.x > 1.4);
        assert_eq!(
            animations.values_at(duration, Time(400), &catalog).scale.x,
            1.0
        );
        assert_eq!(
            animations.values_at(duration, Time(800), &catalog).scale.x,
            1.0
        );
    }

    #[test]
    fn a_missing_package_or_slot_leaves_the_clip_alone() {
        let catalog = animation_catalog();
        let unknown = ClipAnimations {
            r#in: Some(animation("nope", 500)),
            ..ClipAnimations::default()
        };
        assert_eq!(
            unknown.values_at(Time(1000), Time(100), &catalog),
            MotionValues::default()
        );
        // fade-in is an in package: an out slot of it is ignored.
        let wrong_slot = ClipAnimations {
            out: Some(animation("fade-in", 500)),
            ..ClipAnimations::default()
        };
        assert_eq!(
            wrong_slot.values_at(Time(1000), Time(900), &catalog),
            MotionValues::default()
        );
    }

    #[test]
    fn motion_values_compose_and_clamp_into_visual_ranges() {
        let mut values = VisualValues {
            position: Vec2::ZERO,
            scale: Vec2 { x: 0.5, y: 0.5 },
            rotation: 0.0,
            opacity: 0.9,
            crop: crate::props::CropInsets::default(),
        };
        let motion = MotionValues {
            opacity: 0.5,
            scale: Vec2 { x: 1.0, y: -1.0 },
            position: Vec2 { x: 0.25, y: 0.0 },
            rotation: 90.0,
        };
        motion.apply(&mut values);
        assert_eq!(values.opacity, 0.45);
        assert_eq!(values.scale, Vec2 { x: 0.5, y: -0.5 });
        assert_eq!(values.rotation, 90.0);
        assert_eq!(values.position.x, 0.25);
    }

    // ---- Reveal (design `text-advanced.md` §3.4) ----------------------------------------------

    const TYPEWRITER: &str = r#"{
        "id": "typewriter",
        "version": 1,
        "kind": "animation",
        "category": "text",
        "name": { "en": "Typewriter" },
        "animation": {
            "slots": ["in"],
            "defaultDurationMs": 1000,
            "reveal": { "unit": "char" }
        }
    }"#;

    const ERASE: &str = r#"{
        "id": "typewriter-out",
        "version": 1,
        "kind": "animation",
        "category": "text",
        "name": { "en": "Typewriter out" },
        "animation": {
            "slots": ["out"],
            "defaultDurationMs": 1000,
            "reveal": { "unit": "word", "soft": 2 }
        }
    }"#;

    fn reveal_catalog() -> EffectCatalog {
        let (catalog, errors) = EffectCatalog::from_packages(vec![
            source("typewriter", TYPEWRITER),
            source("typewriter-out", ERASE),
            source("fade-in", FADE),
        ]);
        assert!(errors.is_empty(), "{errors:?}");
        catalog
    }

    #[test]
    fn a_reveal_block_parses() {
        let manifest = EffectManifest::parse(TYPEWRITER).unwrap();
        let spec = manifest.animation.unwrap();
        assert_eq!(
            spec.reveal,
            Some(RevealSpec {
                unit: RevealUnit::Char,
                soft: 0.0
            })
        );
        assert_eq!(spec.motion, Motion::default());
        let spec = EffectManifest::parse(ERASE).unwrap().animation.unwrap();
        assert_eq!(
            spec.reveal,
            Some(RevealSpec {
                unit: RevealUnit::Word,
                soft: 2.0
            })
        );
    }

    #[test]
    fn bad_reveal_blocks_fail_to_load() {
        for (from, to, field) in [
            (
                r#""slots": ["in"]"#,
                r#""slots": ["combo"]"#,
                "animation.reveal",
            ),
            (
                r#""unit": "char""#,
                r#""unit": "line""#,
                "animation.reveal.unit",
            ),
            (
                r#""unit": "char""#,
                r#""unit": "char", "soft": 9"#,
                "animation.reveal.soft",
            ),
            (
                r#""unit": "char""#,
                r#""unit": "char", "soft": -1"#,
                "animation.reveal.soft",
            ),
            (
                r#""unit": "char""#,
                r#""unit": "char", "x": 1"#,
                "animation.reveal.x",
            ),
        ] {
            let text = TYPEWRITER.replace(from, to);
            let err = EffectManifest::parse(&text).unwrap_err();
            assert_eq!(err.field, field, "{to}");
        }
    }

    #[test]
    fn reveal_positions_follow_the_in_and_out_windows() {
        let catalog = reveal_catalog();
        let animations = ClipAnimations {
            r#in: Some(animation("typewriter", 1000)),
            out: Some(animation("typewriter-out", 1000)),
            combo: None,
        };
        let duration = Time(4000);
        let units = |unit| match unit {
            RevealUnit::Char => 10,
            RevealUnit::Word => 3,
        };
        let at = |local| animations.reveal_at(duration, Time(local), &catalog, units);
        // In: cut reveal, whole units.
        assert_eq!(at(0).unwrap().position, 0.0);
        assert_eq!(at(500).unwrap().position, 5.0);
        assert_eq!(at(549).unwrap().position, 5.0, "floor");
        assert_eq!(at(999).unwrap().position, 9.0);
        assert_eq!(at(0).unwrap().unit, RevealUnit::Char);
        // Between the windows: no reveal.
        assert_eq!(at(1000), None);
        assert_eq!(at(2999), None);
        // Out: soft word reveal, backspace order, quantised to 1/8 unit.
        let start = at(3000).unwrap();
        assert_eq!(
            (start.unit, start.position, start.soft),
            (RevealUnit::Word, 5.0, 2.0)
        );
        assert_eq!(at(3500).unwrap().position, 2.5);
        assert_eq!(at(3999).unwrap().position, 0.0);
        let p = at(3333).unwrap().position;
        assert_eq!(p * 8.0, (p * 8.0).round());
    }

    #[test]
    fn reveal_windows_scale_with_short_clips_and_skip_other_packages() {
        let catalog = reveal_catalog();
        let animations = ClipAnimations {
            r#in: Some(animation("typewriter", 1000)),
            out: Some(animation("typewriter-out", 1000)),
            combo: None,
        };
        let units = |_| 8;
        // A 1000-flick clip: both windows scale to 500.
        let short = Time(1000);
        assert_eq!(
            animations
                .reveal_at(short, Time(250), &catalog, units)
                .unwrap()
                .position,
            4.0
        );
        assert_eq!(
            animations
                .reveal_at(short, Time(500), &catalog, units)
                .unwrap()
                .soft,
            2.0,
            "the out window starts at 500"
        );
        // A package without a reveal, and text without units, reveal nothing.
        let fade = ClipAnimations {
            r#in: Some(animation("fade-in", 1000)),
            ..ClipAnimations::default()
        };
        assert_eq!(fade.reveal_at(short, Time(10), &catalog, units), None);
        assert_eq!(animations.reveal_at(short, Time(10), &catalog, |_| 0), None);
        // Unknown package.
        let unknown = ClipAnimations {
            r#in: Some(animation("nope", 1000)),
            ..ClipAnimations::default()
        };
        assert_eq!(unknown.reveal_at(short, Time(10), &catalog, units), None);
    }

    #[test]
    fn reveal_alpha_cuts_or_fades() {
        let cut = RevealValue {
            unit: RevealUnit::Char,
            position: 3.0,
            soft: 0.0,
        };
        assert_eq!((cut.alpha(2), cut.alpha(3)), (1.0, 0.0));
        let soft = RevealValue {
            position: 3.0,
            soft: 2.0,
            ..cut
        };
        assert_eq!(
            (soft.alpha(0), soft.alpha(2), soft.alpha(3)),
            (1.0, 0.5, 0.0)
        );
    }
}
