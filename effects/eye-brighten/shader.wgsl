//! Bright eyes (F4.07, design `face-retouch.md` §5.1): inside the lids the picture gets lighter; the
//! whites, which are bright already, also lose their colour, and the pupil stays dark.

fn eye_mask(uv: vec2<f32>) -> f32 {
  var mask = 0.0;
  for (var face = 0; face < FX_FACES; face = face + 1) {
    let weight = fx_face_weight(face);
    if (weight <= 0.0 || !fx_face_near(face, uv, 0.0)) {
      continue;
    }
    let size = fx_face_size(face);
    let d = min(fx_face_distance(face, FX_EYE_A, uv), fx_face_distance(face, FX_EYE_B, uv));
    mask = max(mask, weight * (1.0 - smoothstep(-0.014 * size, 0.002 * size, d)));
  }
  return mask;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_sample(src, uv);
  if (params.amount <= 0.0) {
    return input;
  }
  let k = eye_mask(uv) * params.amount;
  if (k <= 0.0) {
    return input;
  }
  let c = fx_unpremultiply(input).rgb;
  let white = smoothstep(0.3, 0.6, fx_luma(c));
  let clear = fx_saturation(c, 1.0 - 0.5 * k * white);
  // Highest in the middle tones: the pupil stays dark and nothing burns out.
  let lifted = clear + clear * max(vec3<f32>(1.0) - clear, vec3<f32>(0.0)) * 0.9 * k;
  return fx_premultiply(vec4<f32>(lifted, input.a));
}
