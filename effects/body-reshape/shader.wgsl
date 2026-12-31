//! Body shape (F4.08, design `face-retouch.md` §5.5): narrows (or widens) what is inside a box around the
//! body, across the box only: all of it, the waist, or the legs. The change is largest half way to the
//! sides of the box and fades to nothing there, so the background bends a little and never tears. The
//! box is measured as that of `mask`: a centre, sizes in picture heights and a clockwise rotation.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let scale = vec2<f32>(fx_aspect(), 1.0);
  let half_size = max(vec2<f32>(params.width, params.height) * 0.5, vec2<f32>(1e-4));
  let angle = radians(params.rotation);
  let across = vec2<f32>(cos(angle), sin(angle));
  let p = (uv - params.center) * scale;
  let q = vec2<f32>(dot(p, across), dot(p, vec2<f32>(-across.y, across.x))) / half_size;
  if (abs(q.x) >= 1.0 || abs(q.y) >= 1.0) {
    return fx_sample(src, uv);
  }
  let ends = 1.0 - smoothstep(0.8, 1.0, abs(q.y));
  let body = 1.0 - smoothstep(0.55, 0.95, -q.y);
  let waist = (q.y + 0.1) / 0.26;
  let legs = smoothstep(0.05, 0.4, q.y);
  let amount = params.slim * 0.3 * body + params.waist * 0.4 * exp(-waist * waist) + params.legs * 0.3 * legs;
  let side = 1.0 - q.x * q.x;
  let offset = across * q.x * amount * ends * side * side * half_size.x / scale;
  // Nothing is drawn out of the edge of the picture.
  let near = min(uv, vec2<f32>(1.0) - uv) * scale;
  let from_uv = uv + offset * smoothstep(0.0, 0.06, min(near.x, near.y));
  return fx_sample(src, clamp(from_uv, fx.texel * 0.5, vec2<f32>(1.0) - fx.texel * 0.5));
}
