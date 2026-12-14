//! Swirl: the picture twists into a whirlpool around the centre, the clips cross over at its
//! strongest, and the next clip untwists. The twist fades out towards the edge of a circle that
//! reaches the corners, measured in input heights so it stays round. Premultiplied throughout.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let aspect = fx.size.x / fx.size.y;
  let q = (uv - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0);
  let radius = 0.5 * sqrt(aspect * aspect + 1.0);
  let falloff = pow(max(0.0, 1.0 - length(q) / radius), 2.0);
  let angle = sin(p * 3.14159265) * 7.0 * falloff;
  let c = cos(angle);
  let s = sin(angle);
  let r = vec2<f32>(c * q.x - s * q.y, s * q.x + c * q.y);
  let at = r / vec2<f32>(aspect, 1.0) + vec2<f32>(0.5);
  return mix(fx_sample(src, at), fx_sample(src_b, at), smoothstep(0.35, 0.65, p));
}
