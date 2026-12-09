//! Wipe (design `effects.md` §5.3): an edge moves across the picture in `params.direction`
//! (0 left, 1 right, 2 up, 3 down); side B (`src_b`) is behind it, side A (`src`) ahead of it.
//! `params.softness` is the width of the soft edge in input heights. Premultiplied throughout.

/// Position along the direction of travel, 0 where the edge starts and 1 where it ends, and the
/// length of that axis in input heights.
fn wipe_axis(uv: vec2<f32>) -> vec2<f32> {
  let aspect = fx.size.x / fx.size.y;
  var axis = vec2<f32>(uv.x, aspect);
  switch params.direction {
    case 0u: { axis = vec2<f32>(1.0 - uv.x, aspect); }
    case 2u: { axis = vec2<f32>(1.0 - uv.y, 1.0); }
    case 3u: { axis = vec2<f32>(uv.y, 1.0); }
    default: {}
  }
  return axis;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let axis = wipe_axis(uv);
  let soft = max(params.softness / axis.y, 1e-4);
  let edge = clamp(fx.progress, 0.0, 1.0) * (1.0 + soft);
  // 1 behind the edge (side B), 0 ahead of it (side A).
  let behind = 1.0 - smoothstep(edge - soft, edge, axis.x);
  return mix(fx_sample(src, uv), fx_sample(src_b, uv), behind);
}
