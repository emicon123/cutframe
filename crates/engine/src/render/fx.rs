//! Effect passes (design `effects.md` §5.2, §5.3; task 0540 §A, §B): the WGSL contract of effect
//! packages and the GPU runner that executes [`EffectPass`]es for the compositor.
//!
//! **Pure part** (no GPU): [`ParamsLayout`] turns a manifest's parameters into the `Params`
//! uniform struct (declared order, WGSL uniform alignment, `_padN` fields, at most
//! [`MAX_PARAMS_BYTES`]); [`pack_params`] writes evaluated values in that layout (what
//! `EffectPass::params` holds); [`shader_source`] builds one module per pass from the generated
//! prelude, the package's `shader.wgsl` and a generated wrapper.
//!
//! Value encoding: `float` is `f32`, `int` is `i32`, `bool` is `u32` (0 or 1), `choice` is the
//! `u32` index of the option in the manifest, `color` is a `vec4<f32>` of the straight R'G'B'A
//! components in `0..=1`, `point` a `vec2<f32>`, `curve` the `u32` handle `fx_curve` takes: 0 for
//! the neutral curve, else its row in the curve table plus 1 ([`pack_curves`]).
//!
//! **Bindings.** Group 0: `fx: FxFrame` (dynamic offset) and the linear clamp sampler
//! `fx_linear`. Group 1: `src` (the instance's input), `prev` (the previous pass's output, `src`
//! for the first pass), `src_b` (transitions; a transparent texel otherwise), `fx_lut_tex` (the
//! instance's LUT, a 2x2x2 identity when it has none), `fx_curve_tex` (the instance's curves, one
//! row of [`CURVE_SAMPLES`] each) and `fx_matte_tex` (the clip's mattes, layer 0 of this frame, then the
//! earlier ones; a white texel for a package that reads none) and `fx_face_tex` (the points of the clip's
//! faces, [`super::matte::FaceTextures`]; no face for a package that reads none). Group 2: `params` (dynamic offset). All
//! uniforms of one composite live in one buffer: slot `i` holds `FxFrame` at `i * SLOT` and
//! `Params` at `i * SLOT + PARAMS_OFFSET`.
//!
//! **Runner.** [`FxRunner::run`] draws an instance's passes into pooled `Rgba16Float` textures
//! (pass scale relative to the input, the last pass at the input size), or the last pass into a
//! given target (adjustment items write the canvas). Pipelines are made on first use per
//! `(id, version, pass)`; a package whose module or pipeline fails to compile is bypassed for the
//! rest of the session with one warning. Missing packages are bypassed too, and so are packages that
//! read the matte or the faces (`EffectManifest::matte`, `faces`) while there is none.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use app_core::effects::{
    EffectCatalog, EffectId, EffectKind, EffectManifest, ParamMap, ParamType, ParamValue, curve,
};
use app_core::faces;
use app_core::lut::CubeLut;
use app_core::{ClipId, LutId};
use bytemuck::{Pod, Zeroable};

use super::compositor::CANVAS_FORMAT;
use super::plan::EffectPass;

/// Largest `Params` struct of a package (design §5.3).
pub const MAX_PARAMS_BYTES: usize = 256;
/// Bytes between two uniform slots.
const SLOT: u64 = 512;
/// Offset of `Params` inside a slot.
const PARAMS_OFFSET: u64 = 256;
/// Samples of one curve in the table a shader reads (design `curves-hsl.md` §5).
pub const CURVE_SAMPLES: usize = 256;
/// Curve tables kept on the GPU; more curved clips than this in one frame upload again.
const MAX_CURVE_TABLES: usize = 16;
/// Pool textures kept between composites.
const MAX_POOL: usize = 24;

/// How one parameter is stored in `Params`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    F32,
    I32,
    U32,
    Vec2,
    Vec4,
}

impl FieldKind {
    fn of(kind: &ParamType) -> Self {
        match kind {
            ParamType::Float { .. } => Self::F32,
            ParamType::Int { .. } => Self::I32,
            ParamType::Bool { .. } | ParamType::Choice { .. } | ParamType::Curve { .. } => {
                Self::U32
            }
            ParamType::Point { .. } => Self::Vec2,
            ParamType::Color { .. } => Self::Vec4,
        }
    }

    /// WGSL type, alignment and size in bytes.
    fn wgsl(self) -> (&'static str, usize, usize) {
        match self {
            Self::F32 => ("f32", 4, 4),
            Self::I32 => ("i32", 4, 4),
            Self::U32 => ("u32", 4, 4),
            Self::Vec2 => ("vec2<f32>", 8, 8),
            Self::Vec4 => ("vec4<f32>", 16, 16),
        }
    }
}

/// The `Params` struct of a manifest: field offsets, the byte size (a multiple of 16, at least
/// 16) and the WGSL declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamsLayout {
    /// Offset of each manifest parameter, in manifest order.
    offsets: Vec<usize>,
    pub size: usize,
    pub wgsl: String,
}

impl ParamsLayout {
    /// The layout of `manifest`'s parameters; `None` when it needs more than
    /// [`MAX_PARAMS_BYTES`].
    pub fn of(manifest: &EffectManifest) -> Option<Self> {
        let mut wgsl = String::from("struct Params {\n");
        let mut offsets = Vec::with_capacity(manifest.params.len());
        let mut offset = 0usize;
        let mut pads = 0usize;
        for spec in &manifest.params {
            let (ty, align, size) = FieldKind::of(&spec.kind).wgsl();
            while !offset.is_multiple_of(align) {
                wgsl.push_str(&format!("  _pad{pads}: u32,\n"));
                pads += 1;
                offset += 4;
            }
            offsets.push(offset);
            wgsl.push_str(&format!("  {}: {ty},\n", spec.id));
            offset += size;
        }
        if manifest.params.is_empty() {
            wgsl.push_str("  _unused: vec4<f32>,\n");
            offset = 16;
        }
        wgsl.push_str("};\n");
        let size = offset.div_ceil(16).max(1) * 16;
        (size <= MAX_PARAMS_BYTES).then_some(Self {
            offsets,
            size,
            wgsl,
        })
    }
}

/// `values` (every parameter of `manifest`, as `EffectInstance::params_at` gives them) in the
/// `Params` layout; missing or mistyped values write their default. Empty when the layout is
/// too large (the pass is then bypassed by the runner).
pub fn pack_params(manifest: &EffectManifest, values: &ParamMap) -> Vec<u8> {
    let Some(layout) = ParamsLayout::of(manifest) else {
        return Vec::new();
    };
    let mut bytes = vec![0u8; layout.size];
    let mut curves = 0u32;
    for (spec, &offset) in manifest.params.iter().zip(&layout.offsets) {
        let value = values
            .get(&spec.id)
            .filter(|v| spec.kind.fits(v).is_ok())
            .cloned()
            .unwrap_or_else(|| spec.default_value());
        let mut put =
            |at: usize, word: [u8; 4]| bytes[offset + at..offset + at + 4].copy_from_slice(&word);
        match (&spec.kind, value) {
            (ParamType::Float { .. }, ParamValue::Number(n)) => put(0, n.to_le_bytes()),
            (ParamType::Int { .. }, ParamValue::Number(n)) => put(0, (n as i32).to_le_bytes()),
            (ParamType::Bool { .. }, ParamValue::Bool(b)) => put(0, u32::from(b).to_le_bytes()),
            (ParamType::Choice { options, .. }, ParamValue::Choice(id)) => {
                let index = options.iter().position(|o| o.id == id).unwrap_or(0);
                put(0, (index as u32).to_le_bytes());
            }
            (ParamType::Point { .. }, ParamValue::Point(p)) => {
                put(0, p.x.to_le_bytes());
                put(4, p.y.to_le_bytes());
            }
            (ParamType::Color { .. }, ParamValue::Color(c)) => {
                for (i, channel) in [c.r, c.g, c.b, c.a].into_iter().enumerate() {
                    put(i * 4, (f32::from(channel) / 255.0).to_le_bytes());
                }
            }
            (ParamType::Curve { .. }, ParamValue::Curve(points)) if !points.is_empty() => {
                curves += 1;
                put(0, curves.to_le_bytes());
            }
            _ => {}
        }
    }
    bytes
}

/// The curve table of `values`: [`CURVE_SAMPLES`] changes (`curve::table`) for every curve that is
/// not neutral, in manifest order, which is the order [`pack_params`] numbers them in. Empty when
/// all of them are neutral.
pub fn pack_curves(manifest: &EffectManifest, values: &ParamMap) -> Vec<f32> {
    let mut table = Vec::new();
    for spec in &manifest.params {
        if let ParamType::Curve { domain } = spec.kind
            && let Some(value @ ParamValue::Curve(points)) = values.get(&spec.id)
            && !points.is_empty()
            && spec.kind.fits(value).is_ok()
        {
            table.extend(curve::table(domain, points, CURVE_SAMPLES));
        }
    }
    table
}

/// The prelude every pass module starts with (module docs, design §5.3), before `Params`.
const PRELUDE: &str = r"// ---- prelude (generated by the engine) ----
struct FxFrame {
  size: vec2<f32>,
  texel: vec2<f32>,
  time: f32,
  progress: f32,
  mix: f32,
  frame: u32,
  seed: u32,
  _pad0: u32,
  _pad1: u32,
  _pad2: u32,
};
@group(0) @binding(0) var<uniform> fx: FxFrame;
@group(0) @binding(1) var fx_linear: sampler;
@group(1) @binding(0) var src: texture_2d<f32>;
@group(1) @binding(1) var prev: texture_2d<f32>;
@group(1) @binding(2) var src_b: texture_2d<f32>;
@group(1) @binding(3) var fx_lut_tex: texture_3d<f32>;
@group(1) @binding(4) var fx_curve_tex: texture_2d<f32>;
@group(1) @binding(5) var fx_matte_tex: texture_2d_array<f32>;
@group(1) @binding(6) var fx_face_tex: texture_2d<f32>;

fn fx_sample(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
  return textureSampleLevel(t, fx_linear, uv, 0.0);
}

fn fx_luma(c: vec3<f32>) -> f32 {
  return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn fx_unpremultiply(c: vec4<f32>) -> vec4<f32> {
  if (c.a <= 0.0) {
    return vec4<f32>(0.0);
  }
  return vec4<f32>(c.rgb / c.a, c.a);
}

fn fx_premultiply(c: vec4<f32>) -> vec4<f32> {
  return vec4<f32>(c.rgb * c.a, c.a);
}

fn fx_hash(p: vec2<f32>, seed: u32) -> f32 {
  var h = (u32(max(p.x, 0.0)) * 1664525u) ^ (u32(max(p.y, 0.0)) * 22695477u) ^ (seed * 2654435761u);
  h = h ^ (h >> 16u);
  h = h * 2246822519u;
  h = h ^ (h >> 13u);
  h = h * 3266489917u;
  h = h ^ (h >> 16u);
  return f32(h) / 4294967295.0;
}

fn fx_height_px() -> f32 {
  return f32(textureDimensions(src).y);
}

fn fx_to_linear(rgb: vec3<f32>) -> vec3<f32> {
  return pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn fx_to_display(rgb: vec3<f32>) -> vec3<f32> {
  return pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
}

fn fx_saturation(rgb: vec3<f32>, s: f32) -> vec3<f32> {
  return mix(vec3<f32>(fx_luma(rgb)), rgb, s);
}

fn fx_lut_row(p: vec3<i32>, last: i32, f: f32) -> vec3<f32> {
  let a = textureLoad(fx_lut_tex, p, 0).rgb;
  let b = textureLoad(fx_lut_tex, vec3<i32>(min(p.x + 1, last), p.yz), 0).rgb;
  return mix(a, b, f);
}

// Trilinear in f32: the sampler's weights have 8 bits, which would cut every pixel that passes
// through a LUT (the 2x2x2 identity too) to 8 bits (ADR-0014).
fn fx_lut(rgb: vec3<f32>) -> vec3<f32> {
  let last = i32(textureDimensions(fx_lut_tex).x) - 1;
  let c = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * f32(last);
  let p = vec3<i32>(floor(c));
  let f = c - floor(c);
  let y1 = min(p.y + 1, last);
  let z1 = min(p.z + 1, last);
  let near = mix(fx_lut_row(p, last, f.x), fx_lut_row(vec3<i32>(p.x, y1, p.z), last, f.x), f.y);
  let far = mix(
    fx_lut_row(vec3<i32>(p.x, p.y, z1), last, f.x),
    fx_lut_row(vec3<i32>(p.x, y1, z1), last, f.x),
    f.y,
  );
  return mix(near, far, f.z);
}

// The change curve parameter `curve` makes at `x`: output minus input of a tone curve, -1..1 for
// the others, 0 for a neutral one. Interpolated here: sampler weights have too few bits and
// differ between GPUs.
fn fx_curve(curve: u32, x: f32) -> f32 {
  if (curve == 0u) {
    return 0.0;
  }
  let last = i32(textureDimensions(fx_curve_tex).x) - 1;
  let at = clamp(x, 0.0, 1.0) * f32(last);
  let i = min(i32(at), last - 1);
  let row = i32(curve) - 1;
  let a = textureLoad(fx_curve_tex, vec2<i32>(i, row), 0).r;
  let b = textureLoad(fx_curve_tex, vec2<i32>(i + 1, row), 0).r;
  return mix(a, b, at - f32(i));
}

// The clip's matte at this frame: 1 on the subject, 0 on the background. `uv` as for `src`.
fn fx_matte(uv: vec2<f32>) -> f32 {
  return textureSampleLevel(fx_matte_tex, fx_linear, uv, 0, 0.0).r;
}

// The matte `n` steps of 0.08 s earlier, 1 to the manifest's `history`; 0 where there is none.
fn fx_matte_past(uv: vec2<f32>, n: u32) -> f32 {
  if (n >= textureNumLayers(fx_matte_tex)) {
    return 0.0;
  }
  return textureSampleLevel(fx_matte_tex, fx_linear, uv, i32(n), 0.0).r;
}

// Premultiplied `c` behind the subject and over the background of `base`, at a pixel with matte `m`.
// The background may be cut out already (`base.a` near `m`): the soft edge then stays opaque.
fn fx_behind(base: vec4<f32>, c: vec4<f32>, m: f32) -> vec4<f32> {
  let subject = base * min(m / max(base.a, 0.0001), 1.0);
  return subject + c * (1.0 - m) + (base - subject) * (1.0 - c.a);
}

// Faces 0 to FX_FACES - 1: how much is done to one, 0 where there is none.
fn fx_face_weight(face: i32) -> f32 {
  return textureLoad(fx_face_tex, vec2<i32>(0, face), 0).r;
}

// Point `n` of a face (the FX_* constants), as a `uv` of `src`.
fn fx_face_point(face: i32, n: i32) -> vec2<f32> {
  return textureLoad(fx_face_tex, vec2<i32>(n + 1, face), 0).rg;
}

// Width / height of the picture; `uv * vec2(fx_aspect(), 1.0)` is in picture heights.
fn fx_aspect() -> f32 {
  return fx.size.x / fx.size.y;
}

// From the forehead to the chin, or across where that is more (a face that looks up or down), in picture
// heights: the unit that sizes on a face are given in.
fn fx_face_size(face: i32) -> f32 {
  let scale = vec2<f32>(fx_aspect(), 1.0);
  let tall = (fx_face_point(face, FX_FACE.x) - fx_face_point(face, FX_FACE.x + 18)) * scale;
  let wide = (fx_face_point(face, FX_FACE.x + 8) - fx_face_point(face, FX_FACE.x + 28)) * scale;
  return max(length(tall), length(wide));
}

// Whether `uv` is within `margin` picture heights of the box around a face.
fn fx_face_near(face: i32, uv: vec2<f32>, margin: f32) -> bool {
  let low = textureLoad(fx_face_tex, vec2<i32>(FX_FACE_POINTS + 1, face), 0).rg;
  let high = textureLoad(fx_face_tex, vec2<i32>(FX_FACE_POINTS + 2, face), 0).rg;
  let m = vec2<f32>(margin / fx_aspect(), margin);
  return all(uv >= low - m) && all(uv <= high + m);
}

// Signed distance in picture heights from `uv` to the outline that the points of `part` (first,
// count) of a face make: negative inside.
fn fx_face_distance(face: i32, part: vec2<i32>, uv: vec2<f32>) -> f32 {
  let scale = vec2<f32>(fx_aspect(), 1.0);
  let p = uv * scale;
  var b = fx_face_point(face, part.x + part.y - 1) * scale;
  var near = 1e9;
  var inside = false;
  for (var i = 0; i < part.y; i = i + 1) {
    let a = fx_face_point(face, part.x + i) * scale;
    let e = b - a;
    let w = p - a;
    let d = w - e * clamp(dot(w, e) / max(dot(e, e), 1e-12), 0.0, 1.0);
    near = min(near, dot(d, d));
    if ((a.y > p.y) != (b.y > p.y) && p.x < e.x * w.y / e.y + a.x) {
      inside = !inside;
    }
    b = a;
  }
  return select(sqrt(near), -sqrt(near), inside);
}
";

/// The places of the points in a face table, from [`faces`].
fn face_constants() -> String {
    let mut out = format!(
        "const FX_FACES: i32 = {};\nconst FX_FACE_POINTS: i32 = {};\n",
        faces::MAX_FACES,
        faces::FACE_POINTS
    );
    for (name, part) in [
        ("FACE", faces::OVAL),
        ("LIPS", faces::LIPS_OUTER),
        ("MOUTH", faces::LIPS_INNER),
        ("EYE_A", faces::EYE_A),
        ("EYE_B", faces::EYE_B),
        ("BROW_A", faces::BROW_A),
        ("BROW_B", faces::BROW_B),
    ] {
        let (first, count) = (part.start, part.len());
        out += &format!("const FX_{name}: vec2<i32> = vec2<i32>({first}, {count});\n");
    }
    for (name, point) in [
        ("IRIS_A", faces::IRIS_A),
        ("IRIS_B", faces::IRIS_B),
        ("NOSE_TIP", faces::NOSE_TIP),
        ("NOSE_BRIDGE", faces::NOSE_BRIDGE),
        ("NOSE_A", faces::NOSE_A),
        ("NOSE_B", faces::NOSE_B),
        ("CHEEK_A", faces::CHEEK_A),
        ("CHEEK_B", faces::CHEEK_B),
    ] {
        out += &format!("const FX_{name}: i32 = {point};\n");
    }
    out
}

/// The module of pass `pass` of `manifest` (module docs): prelude, `Params`, the package source
/// and the wrapper. `None` when the parameters do not fit.
pub fn shader_source(manifest: &EffectManifest, package: &str, pass: usize) -> Option<String> {
    let layout = ParamsLayout::of(manifest)?;
    let entry = &manifest.passes.get(pass)?.entry;
    let last = pass + 1 == manifest.passes.len();
    let result = if last && blends(manifest) {
        "mix(fx_sample(src, in.uv), out, fx.mix)"
    } else {
        "out"
    };
    Some(format!(
        "{PRELUDE}\n{}\n{}@group(2) @binding(0) var<uniform> params: Params;\n\n\
         // ---- package source ----\n{package}\n\n\
         // ---- wrapper (generated) ----\n\
         struct FxVertexOut {{\n  @builtin(position) position: vec4<f32>,\n  @location(0) uv: vec2<f32>,\n}};\n\n\
         @vertex\nfn fx_vertex(@builtin(vertex_index) index: u32) -> FxVertexOut {{\n\
         \x20 let x = f32((index << 1u) & 2u);\n  let y = f32(index & 2u);\n\
         \x20 var out: FxVertexOut;\n  out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);\n\
         \x20 out.uv = vec2<f32>(x, y);\n  return out;\n}}\n\n\
         @fragment\nfn fx_fragment(in: FxVertexOut) -> @location(0) vec4<f32> {{\n\
         \x20 let out = {entry}(in.uv);\n  return {result};\n}}\n",
        face_constants(),
        layout.wgsl
    ))
}

/// Whether the wrapper blends the last pass with the input by `fx.mix`: packages with `mix`,
/// except transitions, which ignore it (design §3.2).
fn blends(manifest: &EffectManifest) -> bool {
    manifest.mix && manifest.kind != EffectKind::Transition
}

/// A stable per-instance seed for `fx_hash` (design §5.1): the low bits of the id's hash.
pub fn seed_of(id: app_core::effects::EffectInstanceId, clip: ClipId) -> u32 {
    let bytes = id.0.as_u128() ^ clip.0.as_u128().rotate_left(64);
    (bytes as u32) ^ ((bytes >> 32) as u32) ^ ((bytes >> 64) as u32) ^ ((bytes >> 96) as u32)
}

// ---- LUTs ---------------------------------------------------------------------------------------

/// The parsed LUTs of the open project, shared by the preview and every offline renderer
/// (task 0540 §B). The shell fills it when a project opens and on import and relink; a missing
/// entry renders as no LUT.
#[derive(Debug, Clone, Default)]
pub struct LutStore {
    luts: Arc<RwLock<HashMap<LutId, Arc<CubeLut>>>>,
    /// Bumped on every change, so a canvas that only changed LUT contents is redrawn.
    generation: Arc<AtomicU64>,
}

impl LutStore {
    pub fn get(&self, id: LutId) -> Option<Arc<CubeLut>> {
        self.luts.read().ok()?.get(&id).cloned()
    }

    pub fn insert(&self, id: LutId, lut: Arc<CubeLut>) {
        if let Ok(mut luts) = self.luts.write() {
            luts.insert(id, lut);
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    pub fn remove(&self, id: LutId) {
        if let Ok(mut luts) = self.luts.write()
            && luts.remove(&id).is_some()
        {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Drops every LUT (a project closed or another one opened).
    pub fn clear(&self) {
        if let Ok(mut luts) = self.luts.write() {
            luts.clear();
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    pub fn contains(&self, id: LutId) -> bool {
        self.luts.read().is_ok_and(|luts| luts.contains_key(&id))
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
}

/// `value` as an IEEE half float, rounded to nearest (even); out of range saturates to infinity,
/// tiny values flush towards zero through the subnormals.
pub(crate) fn f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mantissa = bits & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if mantissa != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    if e <= 0 {
        // Subnormal: multiples of 2^-24.
        let m = (f32::from_bits(bits & 0x7fff_ffff) * 16_777_216.0).round() as u16;
        return sign | m;
    }
    let half = (sign as u32) | ((e as u32) << 10) | (mantissa >> 13);
    let rest = mantissa & 0x1fff;
    let up = rest > 0x1000 || (rest == 0x1000 && half & 1 == 1);
    (half + u32::from(up)) as u16
}

/// `lut` as `Rgba16Float` texels (alpha 1), red fastest.
fn lut_texels(lut: &CubeLut) -> Vec<u8> {
    let one = f16_bits(1.0).to_le_bytes();
    let mut bytes = Vec::with_capacity(lut.data.len() * 8);
    for rgb in &lut.data {
        for c in rgb {
            bytes.extend_from_slice(&f16_bits(*c).to_le_bytes());
        }
        bytes.extend_from_slice(&one);
    }
    bytes
}

// ---- GPU runner ---------------------------------------------------------------------------------

/// The shader's `FxFrame`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct FxFrame {
    size: [f32; 2],
    texel: [f32; 2],
    time: f32,
    progress: f32,
    mix: f32,
    frame: u32,
    seed: u32,
    pad: [u32; 3],
}

/// A pooled render target.
#[derive(Debug)]
struct PoolTexture {
    view: wgpu::TextureView,
    size: (u32, u32),
    /// Composite number of the last use; a texture is handed out once per composite.
    used: u64,
}

/// A pipeline cache key: package, version and pass index.
type PipelineKey = (EffectId, u32, usize);

/// The compiled pipelines, `None` for a package that failed to compile (bypassed). Shared by a
/// compositor and the ones it draws compounds with, all on one thread.
type Pipelines = Arc<Mutex<HashMap<PipelineKey, Option<wgpu::RenderPipeline>>>>;

/// Executes effect passes (module docs). One per compositor.
#[derive(Debug)]
pub(crate) struct FxRunner {
    catalog: Arc<EffectCatalog>,
    luts: LutStore,
    layouts: Layouts,
    sampler: wgpu::Sampler,
    pipelines: Pipelines,
    uniforms: wgpu::Buffer,
    capacity: usize,
    frame_group: wgpu::BindGroup,
    params_group: wgpu::BindGroup,
    staging: Vec<u8>,
    slots: usize,
    pool: Vec<PoolTexture>,
    composite: u64,
    /// A transparent texel for `src_b`.
    clear: wgpu::TextureView,
    identity_lut: wgpu::TextureView,
    /// Uploaded LUTs: the `Arc` they were made from (by address) and the view.
    lut_textures: HashMap<LutId, (usize, wgpu::TextureView)>,
    /// Uploaded curve tables, the most recently used last.
    curve_textures: Vec<(Vec<f32>, wgpu::TextureView)>,
    /// Bound for an instance without curves.
    no_curves: wgpu::TextureView,
    /// Bound for a package that reads no matte.
    no_matte: wgpu::TextureView,
    /// Bound for a package that reads no faces.
    no_faces: wgpu::TextureView,
}

/// What the effects of a clip read besides its picture; an instance that needs one that is missing is
/// skipped.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Reads<'a> {
    /// Its mattes ([`super::matte::MatteTextures`]).
    pub matte: Option<&'a wgpu::TextureView>,
    /// The points of its faces ([`super::matte::FaceTextures`]).
    pub faces: Option<&'a wgpu::TextureView>,
}

impl FxRunner {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let layouts = Layouts::new(device);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fx.linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let clear = texture_3d_or_2d(device, queue, "fx.clear", (1, 1, 1), false, &[0u8; 8]);
        let identity_lut = texture_3d_or_2d(
            device,
            queue,
            "fx.identity_lut",
            (2, 2, 2),
            true,
            &lut_texels(&CubeLut::identity(2)),
        );
        let no_curves = curve_texture(device, queue, &[0.0; CURVE_SAMPLES]);
        Self::from_parts(
            device,
            layouts,
            sampler,
            Pipelines::default(),
            clear,
            identity_lut,
            no_curves,
            white_matte(device, queue),
            super::matte::no_faces(device, queue),
        )
    }

    /// A runner with the packages, LUTs and pipelines of this one and its own uniforms and
    /// textures, so both can record between two submissions.
    pub fn share(&self, device: &wgpu::Device) -> Self {
        Self {
            catalog: Arc::clone(&self.catalog),
            luts: self.luts.clone(),
            ..Self::from_parts(
                device,
                self.layouts.clone(),
                self.sampler.clone(),
                Arc::clone(&self.pipelines),
                self.clear.clone(),
                self.identity_lut.clone(),
                self.no_curves.clone(),
                self.no_matte.clone(),
                self.no_faces.clone(),
            )
        }
    }

    #[expect(clippy::too_many_arguments, reason = "the parts that runners share")]
    fn from_parts(
        device: &wgpu::Device,
        layouts: Layouts,
        sampler: wgpu::Sampler,
        pipelines: Pipelines,
        clear: wgpu::TextureView,
        identity_lut: wgpu::TextureView,
        no_curves: wgpu::TextureView,
        no_matte: wgpu::TextureView,
        no_faces: wgpu::TextureView,
    ) -> Self {
        let capacity = 16;
        let uniforms = uniform_buffer(device, capacity);
        let (frame_group, params_group) =
            uniform_groups(device, &layouts.frame, &layouts.params, &uniforms, &sampler);
        Self {
            catalog: Arc::new(EffectCatalog::default()),
            luts: LutStore::default(),
            layouts,
            sampler,
            pipelines,
            uniforms,
            capacity,
            frame_group,
            params_group,
            staging: Vec::new(),
            slots: 0,
            pool: Vec::new(),
            composite: 0,
            clear,
            identity_lut,
            lut_textures: HashMap::new(),
            curve_textures: Vec::new(),
            no_curves,
            no_matte,
            no_faces,
        }
    }

    pub fn set_catalog(&mut self, catalog: Arc<EffectCatalog>) {
        self.catalog = catalog;
        self.pipelines().clear();
    }

    pub fn set_luts(&mut self, luts: LutStore) {
        self.luts = luts;
        self.lut_textures.clear();
    }

    pub fn lut_generation(&self) -> u64 {
        self.luts.generation()
    }

    fn pipelines(&self) -> MutexGuard<'_, HashMap<PipelineKey, Option<wgpu::RenderPipeline>>> {
        self.pipelines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The draws `passes` need (one uniform slot each).
    pub fn slots_of(&self, passes: &[EffectPass]) -> usize {
        passes
            .iter()
            .filter_map(|pass| self.catalog.get(&pass.effect.id))
            .map(|manifest| manifest.passes.len())
            .sum()
    }

    /// Starts a composite that runs at most `slots` draws.
    pub fn begin(&mut self, device: &wgpu::Device, slots: usize) {
        self.composite += 1;
        self.slots = 0;
        self.staging.clear();
        if slots > self.capacity {
            self.capacity = slots.next_power_of_two();
            self.uniforms = uniform_buffer(device, self.capacity);
            let (frame, params) = uniform_groups(
                device,
                &self.layouts.frame,
                &self.layouts.params,
                &self.uniforms,
                &self.sampler,
            );
            self.frame_group = frame;
            self.params_group = params;
        }
        // Drop the pool textures nobody used lately, keeping the newest.
        if self.pool.len() > MAX_POOL {
            self.pool.sort_by_key(|t| std::cmp::Reverse(t.used));
            self.pool.truncate(MAX_POOL);
        }
    }

    /// Writes the uniforms of the composite; call after the last [`Self::run`], before submit.
    pub fn finish(&mut self, queue: &wgpu::Queue) {
        if !self.staging.is_empty() {
            queue.write_buffer(&self.uniforms, 0, &self.staging);
        }
    }

    /// A pooled render target of `size`, unused in this composite.
    pub fn target(&mut self, device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
        let size = (size.0.max(1), size.1.max(1));
        let now = self.composite;
        if let Some(texture) = self
            .pool
            .iter_mut()
            .find(|t| t.size == size && t.used != now)
        {
            texture.used = now;
            return texture.view.clone();
        }
        let view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("fx.target"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: CANVAS_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.pool.push(PoolTexture {
            view: view.clone(),
            size,
            used: now,
        });
        view
    }

    /// Runs `passes` over `input` (`size` pixels) and returns the result: a pooled texture, or
    /// `output` when given (the last draw writes it; it must have `size`). Instances whose
    /// package is missing or broken are skipped; when nothing ran, the result is `input` (or a
    /// copy into `output`, done by the caller: `None` is returned then).
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        passes: &[EffectPass],
        input: &wgpu::TextureView,
        reads: Reads<'_>,
        size: (u32, u32),
        output: Option<&wgpu::TextureView>,
    ) -> Option<wgpu::TextureView> {
        self.run_with(
            device,
            queue,
            encoder,
            passes,
            (input, None, reads),
            size,
            output,
        )
    }

    /// Runs the transition `pass` with side A as `src` and side B as `src_b` (both `size`
    /// pixels) into a pooled texture. `None` when the package is missing or broken.
    #[allow(clippy::too_many_arguments)]
    pub fn run_transition(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pass: &EffectPass,
        side_a: &wgpu::TextureView,
        side_b: &wgpu::TextureView,
        size: (u32, u32),
    ) -> Option<wgpu::TextureView> {
        self.run_with(
            device,
            queue,
            encoder,
            std::slice::from_ref(pass),
            (side_a, Some(side_b), Reads::default()),
            size,
            None,
        )
    }

    /// [`Self::run`] with `src`, `src_b` (a transparent texel when `None`) and the rest.
    #[allow(clippy::too_many_arguments)]
    fn run_with(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        passes: &[EffectPass],
        (input, input_b, reads): (&wgpu::TextureView, Option<&wgpu::TextureView>, Reads<'_>),
        size: (u32, u32),
        output: Option<&wgpu::TextureView>,
    ) -> Option<wgpu::TextureView> {
        let src_b = input_b.unwrap_or(&self.clear).clone();
        let mattes = reads.matte.unwrap_or(&self.no_matte).clone();
        let faces = reads.faces.unwrap_or(&self.no_faces).clone();
        let catalog = Arc::clone(&self.catalog);
        let runnable: Vec<(usize, &EffectManifest)> = passes
            .iter()
            .enumerate()
            .filter_map(|(i, pass)| {
                let manifest = catalog.get(&pass.effect.id)?;
                (manifest.version == pass.effect.version
                    && !pass.params.is_empty()
                    && (manifest.matte.is_none() || reads.matte.is_some())
                    && (!manifest.faces || reads.faces.is_some())
                    && self.compile(device, manifest))
                .then_some((i, manifest))
            })
            .collect();
        let mut current = input.clone();
        let mut result = None;
        for (n, (index, manifest)) in runnable.iter().enumerate() {
            let pass = &passes[*index];
            let lut = self.lut_view(device, queue, pass.lut);
            let curves = self.curve_view(device, queue, &pass.curves);
            let src = current.clone();
            let mut prev = current.clone();
            let count = manifest.passes.len();
            for (p, spec) in manifest.passes.iter().enumerate() {
                let last_draw = n + 1 == runnable.len() && p + 1 == count;
                let pass_size = if p + 1 == count {
                    size
                } else {
                    let f = spec.scale.factor();
                    (
                        ((size.0 as f32 * f).round() as u32).max(1),
                        ((size.1 as f32 * f).round() as u32).max(1),
                    )
                };
                let target = match (last_draw, output) {
                    (true, Some(output)) => output.clone(),
                    _ => self.target(device, pass_size),
                };
                let slot = self.slots;
                self.slots += 1;
                let frame = FxFrame {
                    size: [pass_size.0 as f32, pass_size.1 as f32],
                    texel: [1.0 / pass_size.0 as f32, 1.0 / pass_size.1 as f32],
                    time: pass.time,
                    progress: pass.progress,
                    mix: if blends(manifest) { pass.mix } else { 1.0 },
                    frame: pass.frame,
                    seed: pass.seed,
                    pad: [0; 3],
                };
                let base = slot * SLOT as usize;
                self.staging.resize(base + SLOT as usize, 0);
                self.staging[base..base + std::mem::size_of::<FxFrame>()]
                    .copy_from_slice(bytemuck::bytes_of(&frame));
                let params = base + PARAMS_OFFSET as usize;
                self.staging[params..params + pass.params.len()].copy_from_slice(&pass.params);
                let textures = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("fx.textures"),
                    layout: &self.layouts.textures,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&src),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&prev),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&src_b),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(&lut),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(&curves),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(&mattes),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::TextureView(&faces),
                        },
                    ],
                });
                let key = (manifest.id.clone(), manifest.version, p);
                let Some(pipeline) = self.pipelines().get(&key).cloned().flatten() else {
                    continue;
                };
                {
                    let mut render = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("fx.pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &target,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    render.set_pipeline(&pipeline);
                    let offset = (slot as u64 * SLOT) as u32;
                    render.set_bind_group(0, &self.frame_group, &[offset]);
                    render.set_bind_group(1, &textures, &[]);
                    render.set_bind_group(2, &self.params_group, &[offset + PARAMS_OFFSET as u32]);
                    render.draw(0..3, 0..1);
                }
                prev = target.clone();
                result = Some(target);
            }
            current = prev;
        }
        result
    }

    /// Makes the pipelines of `manifest` if needed; `false` when it is broken.
    fn compile(&mut self, device: &wgpu::Device, manifest: &EffectManifest) -> bool {
        let first = (manifest.id.clone(), manifest.version, 0);
        if let Some(pipeline) = self.pipelines().get(&first) {
            return pipeline.is_some();
        }
        let package = self
            .catalog
            .package(&manifest.id)
            .and_then(|p| p.shader())
            .map(str::to_owned);
        let mut ok = package.is_some();
        let mut made = Vec::new();
        if let Some(package) = &package {
            for pass in 0..manifest.passes.len() {
                match make_pipeline(device, &self.layouts.pipeline, manifest, package, pass) {
                    Ok(pipeline) => made.push(pipeline),
                    Err(err) => {
                        tracing::warn!(effect = %manifest.id, pass, %err, "effect shader does not compile; bypassed");
                        ok = false;
                        break;
                    }
                }
            }
        }
        if ok {
            for (pass, pipeline) in made.into_iter().enumerate() {
                self.pipelines().insert(
                    (manifest.id.clone(), manifest.version, pass),
                    Some(pipeline),
                );
            }
        } else {
            self.pipelines().insert(first, None);
        }
        ok
    }

    /// The view of LUT `id`, uploaded on first use; the identity when absent or missing.
    fn lut_view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: Option<LutId>,
    ) -> wgpu::TextureView {
        let Some(id) = id else {
            return self.identity_lut.clone();
        };
        let Some(lut) = self.luts.get(id) else {
            return self.identity_lut.clone();
        };
        let address = Arc::as_ptr(&lut) as usize;
        if let Some((known, view)) = self.lut_textures.get(&id)
            && *known == address
        {
            return view.clone();
        }
        let n = lut.size;
        let view = texture_3d_or_2d(device, queue, "fx.lut", (n, n, n), true, &lut_texels(&lut));
        self.lut_textures.insert(id, (address, view.clone()));
        view
    }

    /// The view of a curve table ([`pack_curves`]), uploaded when it is new.
    fn curve_view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        table: &[f32],
    ) -> wgpu::TextureView {
        if table.is_empty() {
            return self.no_curves.clone();
        }
        let known = self.curve_textures.iter().position(|(t, _)| t == table);
        let entry = match known {
            Some(at) => self.curve_textures.remove(at),
            None => {
                if self.curve_textures.len() >= MAX_CURVE_TABLES {
                    self.curve_textures.remove(0);
                }
                (table.to_vec(), curve_texture(device, queue, table))
            }
        };
        let view = entry.1.clone();
        self.curve_textures.push(entry);
        view
    }
}

/// Compiles pass `pass` of `manifest` inside a validation error scope.
fn make_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    manifest: &EffectManifest,
    package: &str,
    pass: usize,
) -> Result<wgpu::RenderPipeline, String> {
    let source = shader_source(manifest, package, pass)
        .ok_or_else(|| format!("more than {MAX_PARAMS_BYTES} bytes of parameters"))?;
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(manifest.id.as_str()),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(manifest.id.as_str()),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("fx_vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fx_fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: CANVAS_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    match pollster::block_on(scope.pop()) {
        Some(err) => Err(err.to_string()),
        None => Ok(pipeline),
    }
}

/// Compiles every pass of every shader package of `catalog` on `device`; the errors by package
/// (the bundled-shader test, design §10).
pub fn compile_catalog(device: &wgpu::Device, catalog: &EffectCatalog) -> Vec<(EffectId, String)> {
    let layouts = Layouts::new(device);
    let mut errors = Vec::new();
    for package in catalog.packages() {
        let manifest = &package.manifest;
        let Some(shader) = package.shader() else {
            continue;
        };
        for pass in 0..manifest.passes.len() {
            if let Err(err) = make_pipeline(device, &layouts.pipeline, manifest, shader, pass) {
                errors.push((manifest.id.clone(), err));
                break;
            }
        }
    }
    errors
}

/// The bind group and pipeline layouts of every effect pipeline.
#[derive(Debug, Clone)]
struct Layouts {
    frame: wgpu::BindGroupLayout,
    textures: wgpu::BindGroupLayout,
    params: wgpu::BindGroupLayout,
    pipeline: wgpu::PipelineLayout,
}

impl Layouts {
    fn new(device: &wgpu::Device) -> Self {
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: None,
            },
            count: None,
        };
        let texture = |binding, view_dimension, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        let frame = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fx.frame_layout"),
            entries: &[
                uniform(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let textures = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fx.texture_layout"),
            entries: &[
                texture(0, wgpu::TextureViewDimension::D2, true),
                texture(1, wgpu::TextureViewDimension::D2, true),
                texture(2, wgpu::TextureViewDimension::D2, true),
                texture(3, wgpu::TextureViewDimension::D3, true),
                // `R32Float` cannot be filtered on every GPU.
                texture(4, wgpu::TextureViewDimension::D2, false),
                texture(5, wgpu::TextureViewDimension::D2Array, true),
                texture(6, wgpu::TextureViewDimension::D2, false),
            ],
        });
        let params = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fx.params_layout"),
            entries: &[uniform(0)],
        });
        let pipeline = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fx.pipeline_layout"),
            bind_group_layouts: &[Some(&frame), Some(&textures), Some(&params)],
            ..Default::default()
        });
        Self {
            frame,
            textures,
            params,
            pipeline,
        }
    }
}

fn uniform_buffer(device: &wgpu::Device, slots: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fx.uniforms"),
        size: SLOT * slots as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn uniform_groups(
    device: &wgpu::Device,
    frame_layout: &wgpu::BindGroupLayout,
    params_layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
) -> (wgpu::BindGroup, wgpu::BindGroup) {
    let frame = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("fx.frame"),
        layout: frame_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(std::mem::size_of::<FxFrame>() as u64),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    let params = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("fx.params"),
        layout: params_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer,
                offset: 0,
                size: wgpu::BufferSize::new(MAX_PARAMS_BYTES as u64),
            }),
        }],
    });
    (frame, params)
}

/// An `Rgba16Float` texture with `texels` (tight rows); 3D when `three_d`.
fn texture_3d_or_2d(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    (w, h, d): (u32, u32, u32),
    three_d: bool,
    texels: &[u8],
) -> wgpu::TextureView {
    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: d,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: if three_d {
            wgpu::TextureDimension::D3
        } else {
            wgpu::TextureDimension::D2
        },
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        texels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 8),
            rows_per_image: Some(h),
        },
        size,
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// One white texel for `fx_matte_tex`.
fn white_matte(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let (texture, view) = super::matte::array_texture(device, (1, 1), 1);
    super::matte::write_layer(queue, &texture, 0, (1, 1), &[0xff]);
    view
}

/// The `R32Float` texture of a curve table: [`CURVE_SAMPLES`] wide, one row per curve.
fn curve_texture(device: &wgpu::Device, queue: &wgpu::Queue, table: &[f32]) -> wgpu::TextureView {
    let width = CURVE_SAMPLES as u32;
    let size = wgpu::Extent3d {
        width,
        height: (table.len() / CURVE_SAMPLES) as u32,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("fx.curves"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(table),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: None,
        },
        size,
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

#[cfg(test)]
mod tests;
