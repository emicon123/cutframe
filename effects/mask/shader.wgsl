//! Mask (design `compositing.md` §2, F2.64, F2.65): keeps the part of the clip inside a shape.
//! Distances are in input heights (y down) in the mask's own frame: centred on `params.center`
//! (input UV), rotated clockwise by `params.rotation` degrees, sized by `params.width` x
//! `params.height`. `params.shape`: 0 linear (the half below a line through the centre),
//! 1 mirror (a band `height` wide), 2 circle (an ellipse), 3 rectangle (corners rounded by
//! `params.roundness`), 4 heart, 5 star. The edge is `params.feather` wide; `params.invert`
//! keeps the outside instead. Premultiplied throughout; the engine's `mix` is the strength.

/// A five-pointed star of outer radius 1, y up (after Inigo Quilez, MIT).
fn mask_star(q: vec2<f32>) -> f32 {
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

/// A heart about one unit tall and wide, centred, y up (after Inigo Quilez, MIT).
fn mask_heart(q: vec2<f32>) -> f32 {
  let p = vec2<f32>(abs(q.x), q.y + 0.55);
  if (p.y + p.x > 1.0) {
    return length(p - vec2<f32>(0.25, 0.75)) - 0.35355339;
  }
  let a = p - vec2<f32>(0.0, 1.0);
  let b = p - vec2<f32>(0.5 * max(p.x + p.y, 0.0));
  return sqrt(min(dot(a, a), dot(b, b))) * sign(p.x - p.y);
}

/// The signed distance (negative inside) of `l`, a point in the mask's frame in input heights.
fn mask_distance(l: vec2<f32>) -> f32 {
  let half = max(vec2<f32>(params.width, params.height) * 0.5, vec2<f32>(1e-4));
  let small = min(half.x, half.y);
  switch params.shape {
    case 0u: { return -l.y; }
    case 1u: { return abs(l.y) - half.y; }
    case 3u: {
      let r = clamp(params.roundness, 0.0, 1.0) * small;
      let q = abs(l) - half + vec2<f32>(r);
      return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
    }
    case 4u: { return mask_heart(vec2<f32>(l.x, -l.y) / (half * 2.0)) * small * 2.0; }
    case 5u: { return mask_star(vec2<f32>(l.x, -l.y) / half) * small; }
    default: { return (length(l / half) - 1.0) * small; }
  }
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let p = (uv - params.center) * vec2<f32>(aspect, 1.0);
  // Into the mask's frame: undo its clockwise rotation (y down).
  let a = radians(params.rotation);
  let c = cos(a);
  let s = sin(a);
  let l = vec2<f32>(c * p.x + s * p.y, -s * p.x + c * p.y);
  let d = mask_distance(l);
  let f = max(params.feather, 1.0 / fx_height_px());
  var coverage = 1.0 - smoothstep(-0.5 * f, 0.5 * f, d);
  if (params.invert != 0u) {
    coverage = 1.0 - coverage;
  }
  return fx_sample(src, uv) * coverage;
}
