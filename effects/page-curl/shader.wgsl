//! Page curl (design `effects.md` §5.3): side A (`src`) rolls up like a page around a cylinder
//! whose axis crosses the picture in `params.direction` (0 left, 1 right, 2 up, 3 down: where the
//! curl travels), uncovering side B (`src_b`). An approximation seen from straight above: the
//! flat page, the front of the roll (shaded), the back of the roll and the rolled-over back of the
//! page (both pale paper showing the picture through), and a soft shadow on side B. The radius is
//! a fraction of the input height. Premultiplied throughout.

const CURL_RADIUS: f32 = 0.12;
const CURL_PI: f32 = 3.14159265;

/// The coordinate along the curl's travel (0 where it starts, the far edge 1), and the
/// length of that axis in input heights.
fn curl_axis(uv: vec2<f32>) -> vec2<f32> {
  let aspect = fx.size.x / fx.size.y;
  var axis = vec2<f32>(uv.x, aspect);
  switch params.direction {
    case 1u: { axis = vec2<f32>(1.0 - uv.x, aspect); }
    case 2u: { axis = vec2<f32>(uv.y, 1.0); }
    case 3u: { axis = vec2<f32>(1.0 - uv.y, 1.0); }
    default: {}
  }
  return axis;
}

/// `uv` with its axis coordinate replaced by `x` (the inverse of `curl_axis`).
fn curl_uv(uv: vec2<f32>, x: f32) -> vec2<f32> {
  var at = vec2<f32>(x, uv.y);
  switch params.direction {
    case 1u: { at = vec2<f32>(1.0 - x, uv.y); }
    case 2u: { at = vec2<f32>(uv.x, x); }
    case 3u: { at = vec2<f32>(uv.x, 1.0 - x); }
    default: {}
  }
  return at;
}

/// The back of the page at axis coordinate `x`: pale paper with the picture showing through.
fn curl_back(uv: vec2<f32>, x: f32) -> vec4<f32> {
  let c = fx_sample(src, curl_uv(uv, x));
  return vec4<f32>(mix(c.rgb, vec3<f32>(0.92) * c.a, 0.75), c.a);
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let axis = curl_axis(uv);
  let x = axis.x;
  let r = CURL_RADIUS / axis.y;
  // The line where the page leaves the table: from the far edge to one radius before the start.
  let pos = mix(1.0, -r, p);
  if (x < pos) {
    // Flat: the rolled-over back of the page lies on top where it reaches.
    let back = 2.0 * pos + CURL_PI * r - x;
    if (back <= 1.0) {
      return curl_back(uv, back);
    }
    return fx_sample(src, curl_uv(uv, x));
  }
  if (x <= pos + r) {
    let angle = asin(clamp((x - pos) / r, 0.0, 1.0));
    let back = pos + r * (CURL_PI - angle);
    if (back <= 1.0) {
      return curl_back(uv, back);
    }
    let front = pos + r * angle;
    if (front <= 1.0) {
      let c = fx_sample(src, curl_uv(uv, front));
      return vec4<f32>(c.rgb * (0.55 + 0.45 * cos(angle)), c.a);
    }
  }
  // Uncovered: side B, darkened in the roll's shadow.
  let shadow = 1.0 - 0.45 * exp(-max(x - pos - r, 0.0) / max(r * 0.6, 1e-4)) * sin(p * CURL_PI);
  let b = fx_sample(src_b, uv);
  return vec4<f32>(b.rgb * shadow, b.a);
}
