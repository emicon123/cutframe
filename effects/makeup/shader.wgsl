//! Makeup (F4.07, design `face-retouch.md` §5.2): lipstick, blush, eyeshadow and eyeliner, each with a
//! strength. The colours take the light of the skin under them, so its shape and texture stay.

/// `colour` in the light of `c`, where skin of brightness `normal` shows it as chosen.
fn makeup_tint(c: vec3<f32>, colour: vec3<f32>, normal: f32) -> vec3<f32> {
  return colour * min(fx_luma(c) / max(normal, 0.05), 1.7);
}

fn makeup_face(face: i32, uv: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
  let size = fx_face_size(face);
  let weight = fx_face_weight(face);
  let scale = vec2<f32>(fx_aspect(), 1.0);
  let p = uv * scale;
  let up = normalize((fx_face_point(face, FX_FACE.x) - fx_face_point(face, FX_FACE.x + 18)) * scale);
  let skin = 0.5 * (
    fx_luma(fx_unpremultiply(fx_sample(src, fx_face_point(face, FX_CHEEK_A))).rgb) +
    fx_luma(fx_unpremultiply(fx_sample(src, fx_face_point(face, FX_CHEEK_B))).rgb)
  );
  var c = base;
  if (params.blush > 0.0) {
    let a = distance(p, fx_face_point(face, FX_CHEEK_A) * scale);
    let b = distance(p, fx_face_point(face, FX_CHEEK_B) * scale);
    let d = min(a, b) / (0.13 * size);
    let inside = 1.0 - smoothstep(-0.05 * size, 0.0, fx_face_distance(face, FX_FACE, uv));
    let m = exp(-d * d) * inside * weight * params.blush * 0.7;
    c = mix(c, makeup_tint(c, params.blushColour.rgb, skin), m);
  }
  if (params.shadow > 0.0 || params.liner > 0.0) {
    for (var side = 0; side < 2; side = side + 1) {
      let eye = select(FX_EYE_B, FX_EYE_A, side == 0);
      let brow = select(FX_BROW_B, FX_BROW_A, side == 0);
      let d = fx_face_distance(face, eye, uv) / size;
      if (d > 0.12) {
        continue;
      }
      // From the line between the corners upwards.
      let corner = fx_face_point(face, eye.x) * scale;
      let other = fx_face_point(face, eye.x + 8) * scale;
      let above = dot(p - 0.5 * (corner + other), up) / size;
      let lid = smoothstep(-0.004, 0.012, above);
      let outside = smoothstep(-0.002, 0.004, d);
      let free = smoothstep(0.0, 0.02, fx_face_distance(face, brow, uv) / size);
      let shade = (1.0 - smoothstep(0.015, 0.085, d)) * smoothstep(0.0, 0.035, above) * outside * free;
      c = mix(c, makeup_tint(c, params.shadowColour.rgb, skin), shade * weight * params.shadow * 0.85);
      let line = (1.0 - smoothstep(0.004, 0.013, abs(d - 0.004))) * lid;
      c = mix(c, vec3<f32>(0.04, 0.03, 0.03), line * weight * params.liner * 0.85);
    }
  }
  if (params.lips > 0.0) {
    let lips = 1.0 - smoothstep(-0.014 * size, 0.006 * size, fx_face_distance(face, FX_LIPS, uv));
    let mouth = smoothstep(-0.006 * size, 0.004 * size, fx_face_distance(face, FX_MOUTH, uv));
    let m = lips * mouth * weight * params.lips;
    c = mix(c, makeup_tint(c, params.lipColour.rgb, skin * 0.75), m);
  }
  return c;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_sample(src, uv);
  if (max(max(params.lips, params.blush), max(params.shadow, params.liner)) <= 0.0) {
    return input;
  }
  var c = fx_unpremultiply(input).rgb;
  var changed = false;
  for (var face = 0; face < FX_FACES; face = face + 1) {
    if (fx_face_weight(face) > 0.0 && fx_face_near(face, uv, 0.0)) {
      c = makeup_face(face, uv, c);
      changed = true;
    }
  }
  if (!changed) {
    return input;
  }
  return fx_premultiply(vec4<f32>(c, input.a));
}
