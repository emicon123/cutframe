//! Shape reveal (design `effects.md` §5.3): a shape grows from the centre and shows side B
//! (`src_b`) inside it over side A (`src`). `params.shape`: 0 circle, 1 diamond, 2 star,
//! 3 heart. The shapes are signed distance functions in input heights (y up), so they keep their
//! form on any aspect; `params.softness` is the width of the edge in input heights.
//! Premultiplied throughout.

/// A five-pointed star of outer radius 1 (after Inigo Quilez, MIT).
fn shape_star(q: vec2<f32>) -> f32 {
  let k1 = vec2<f32>(0.809016994375, -0.587785252292);
  let k2 = vec2<f32>(-k1.x, k1.y);
  var p = vec2<f32>(abs(q.x), q.y);
  p = p - 2.0 * max(dot(k1, p), 0.0) * k1;
  p = p - 2.0 * max(dot(k2, p), 0.0) * k2;
  p = vec2<f32>(abs(p.x), p.y - 1.0);
  let ba = 0.45 * vec2<f32>(-k1.y, k1.x) - vec2<f32>(0.0, 1.0);
  let h = clamp(dot(p, ba) / dot(ba, ba), 0.0, 1.0);
  return length(p - ba * h) * sign(p.y * ba.x - p.x * ba.y);
}

/// A heart about one unit tall, centred (after Inigo Quilez, MIT).
fn shape_heart(q: vec2<f32>) -> f32 {
  let p = vec2<f32>(abs(q.x), q.y + 0.55);
  if (p.y + p.x > 1.0) {
    return length(p - vec2<f32>(0.25, 0.75)) - 0.35355339;
  }
  let a = p - vec2<f32>(0.0, 1.0);
  let b = p - vec2<f32>(0.5 * max(p.x + p.y, 0.0));
  return sqrt(min(dot(a, a), dot(b, b))) * sign(p.x - p.y);
}

/// The unit shape's distance at `q`, and the size that covers a picture whose corner is `corner`.
fn shape_distance(q: vec2<f32>) -> f32 {
  var d = length(q) - 1.0;
  switch params.shape {
    case 1u: { d = (abs(q.x) + abs(q.y) - 1.0) * 0.70710678; }
    case 2u: { d = shape_star(q); }
    case 3u: { d = shape_heart(q); }
    default: {}
  }
  return d;
}

fn shape_cover(corner: vec2<f32>) -> f32 {
  var cover = length(corner);
  switch params.shape {
    case 1u: { cover = corner.x + corner.y; }
    case 2u: { cover = length(corner) * 2.8; }
    case 3u: { cover = length(corner) * 2.8; }
    default: {}
  }
  return cover;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let aspect = fx.size.x / fx.size.y;
  let q = (uv - vec2<f32>(0.5)) * vec2<f32>(aspect, -1.0);
  let soft = max(params.softness, 1e-3);
  let size = max(p * (shape_cover(vec2<f32>(aspect * 0.5, 0.5)) + soft), 1e-4);
  let d = shape_distance(q / size) * size;
  let inside = 1.0 - smoothstep(-soft * 0.5, soft * 0.5, d);
  return mix(fx_sample(src, uv), fx_sample(src_b, uv), inside);
}
