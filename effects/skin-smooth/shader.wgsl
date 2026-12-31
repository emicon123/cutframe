//! Smooth skin (F4.07, design `face-retouch.md` §5.1): two half-scale passes of an edge-keeping blur
//! that leave the smoothed colour in `rgb` and the skin mask in `a`; `fx_main` puts it over the picture
//! with `texture` of the fine detail kept. The radius follows the size of the face.

const TAPS: i32 = 7;

fn skin_step(edge: f32, soft: f32, d: f32) -> f32 {
  return smoothstep(edge, edge + soft, d);
}

/// How far `c` is from the skin of `face`, as seen on its cheeks and the bridge of the nose: 1 = skin.
fn skin_likeness(face: i32, c: vec3<f32>) -> f32 {
  let skin = (
    fx_unpremultiply(fx_sample(src, fx_face_point(face, FX_CHEEK_A))).rgb +
    fx_unpremultiply(fx_sample(src, fx_face_point(face, FX_CHEEK_B))).rgb +
    fx_unpremultiply(fx_sample(src, fx_face_point(face, FX_NOSE_BRIDGE))).rgb
  ) / 3.0;
  let light = vec2<f32>(max(fx_luma(skin), 0.05), max(fx_luma(c), 0.05));
  let a = vec2<f32>(skin.r - skin.g, skin.b - skin.g) / light.x;
  let b = vec2<f32>(c.r - c.g, c.b - c.g) / light.y;
  return (1.0 - smoothstep(0.35, 0.7, distance(a, b))) * smoothstep(0.3, 0.55, light.y / light.x);
}

/// 1 on the skin of a face: inside its outline, away from eyes, eyebrows and lips.
fn skin_mask(uv: vec2<f32>, c: vec3<f32>) -> f32 {
  var mask = 0.0;
  for (var face = 0; face < FX_FACES; face = face + 1) {
    let weight = fx_face_weight(face);
    if (weight <= 0.0 || !fx_face_near(face, uv, 0.0)) {
      continue;
    }
    let size = fx_face_size(face);
    var m = 1.0 - smoothstep(-0.045 * size, 0.0, fx_face_distance(face, FX_FACE, uv));
    if (m <= 0.0) {
      continue;
    }
    m = m * skin_step(0.012 * size, 0.03 * size, fx_face_distance(face, FX_EYE_A, uv));
    m = m * skin_step(0.012 * size, 0.03 * size, fx_face_distance(face, FX_EYE_B, uv));
    m = m * skin_step(0.0, 0.025 * size, fx_face_distance(face, FX_BROW_A, uv));
    m = m * skin_step(0.0, 0.025 * size, fx_face_distance(face, FX_BROW_B, uv));
    m = m * skin_step(0.0, 0.025 * size, fx_face_distance(face, FX_LIPS, uv));
    mask = max(mask, m * weight * skin_likeness(face, c));
  }
  return mask;
}

/// The size of the largest face around `uv`, in picture heights.
fn skin_size(uv: vec2<f32>) -> f32 {
  var size = 0.0;
  for (var face = 0; face < FX_FACES; face = face + 1) {
    if (fx_face_weight(face) > 0.0 && fx_face_near(face, uv, 0.02)) {
      size = max(size, fx_face_size(face));
    }
  }
  return size;
}

fn skin_weight(i: i32, a: vec3<f32>, b: vec3<f32>) -> f32 {
  let d = a - b;
  return exp(-f32(i * i) / 24.0 - dot(d, d) / 0.02);
}

fn smooth_h(uv: vec2<f32>) -> vec4<f32> {
  let base = fx_unpremultiply(fx_sample(src, uv)).rgb;
  let size = skin_size(uv);
  if (size <= 0.0 || params.amount <= 0.0) {
    return vec4<f32>(base, 0.0);
  }
  let step_uv = vec2<f32>(0.045 * size / fx_aspect() / f32(TAPS), 0.0);
  var sum = base;
  var weight = 1.0;
  for (var i = 1; i <= TAPS; i = i + 1) {
    for (var side = -1; side <= 1; side = side + 2) {
      let c = fx_unpremultiply(fx_sample(src, uv + step_uv * f32(i * side))).rgb;
      let w = skin_weight(i, base, c);
      sum = sum + c * w;
      weight = weight + w;
    }
  }
  return vec4<f32>(sum / weight, skin_mask(uv, base));
}

fn smooth_v(uv: vec2<f32>) -> vec4<f32> {
  let base = fx_sample(prev, uv);
  let size = skin_size(uv);
  if (size <= 0.0 || params.amount <= 0.0) {
    return base;
  }
  let step_uv = vec2<f32>(0.0, 0.045 * size / f32(TAPS));
  var sum = base.rgb;
  var weight = 1.0;
  for (var i = 1; i <= TAPS; i = i + 1) {
    for (var side = -1; side <= 1; side = side + 2) {
      let c = fx_sample(prev, uv + step_uv * f32(i * side)).rgb;
      let w = skin_weight(i, base.rgb, c);
      sum = sum + c * w;
      weight = weight + w;
    }
  }
  return vec4<f32>(sum / weight, base.a);
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_sample(src, uv);
  let soft = fx_sample(prev, uv);
  if (soft.a <= 0.0 || params.amount <= 0.0) {
    return input;
  }
  let base = fx_unpremultiply(input).rgb;
  let smoothed = soft.rgb + (base - soft.rgb) * params.texture;
  return fx_premultiply(vec4<f32>(mix(base, smoothed, soft.a * params.amount), input.a));
}
