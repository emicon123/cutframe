//! White teeth (F4.07, design `face-retouch.md` §5.1): inside the opening of the mouth, pixels that are
//! bright and not red (lips, gums, tongue) lose their yellow and get lighter.

fn teeth_mask(uv: vec2<f32>, c: vec3<f32>) -> f32 {
  var mask = 0.0;
  for (var face = 0; face < FX_FACES; face = face + 1) {
    let weight = fx_face_weight(face);
    if (weight <= 0.0 || !fx_face_near(face, uv, 0.0)) {
      continue;
    }
    let size = fx_face_size(face);
    let d = fx_face_distance(face, FX_MOUTH, uv);
    let skin = fx_unpremultiply(fx_sample(src, fx_face_point(face, FX_NOSE_BRIDGE))).rgb;
    let light = max(fx_luma(c), 0.02);
    let bright = smoothstep(0.35, 0.65, light / max(fx_luma(skin), 0.05));
    let red = smoothstep(0.35, 0.6, (c.r - c.g) / light);
    let inside = 1.0 - smoothstep(-0.01 * size, 0.002 * size, d);
    mask = max(mask, weight * inside * bright * (1.0 - red));
  }
  return mask;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_sample(src, uv);
  if (params.amount <= 0.0) {
    return input;
  }
  let c = fx_unpremultiply(input).rgb;
  let k = teeth_mask(uv, c) * params.amount;
  if (k <= 0.0) {
    return input;
  }
  let light = max(fx_luma(c), max(c.r, c.g) * 0.95);
  let white = mix(c, vec3<f32>(light), 0.8 * k);
  let lifted = white + white * max(vec3<f32>(1.0) - white, vec3<f32>(0.0)) * 0.6 * k;
  return fx_premultiply(vec4<f32>(lifted, input.a));
}
