//! Face shape (F4.07, design `face-retouch.md` §5.3): the sum of smooth warps in the frame of each face
//! (its size is the unit, x to the right and y down along the face). A warp says where the picture of
//! a pixel comes from. It fades to nothing around the face and towards the edges of the picture, so no
//! line of edge pixels is drawn out.

/// 1 in the middle of an ellipse with the half axes `radii`, 0 from its edge on, smooth.
fn reshape_window(q: vec2<f32>, radii: vec2<f32>) -> f32 {
  let r = q / radii;
  let w = max(1.0 - dot(r, r), 0.0);
  return w * w;
}

/// Where the pixel at `q` comes from, relative to it.
fn reshape_offset(face: i32, q: vec2<f32>, to_face: mat2x2<f32>, center: vec2<f32>) -> vec2<f32> {
  let size = fx_face_size(face);
  let scale = vec2<f32>(fx_aspect(), 1.0);
  var out = vec2<f32>(0.0);

  out.x = out.x + params.slim * 0.24 * q.x * reshape_window(q - vec2<f32>(0.0, 0.05), vec2<f32>(0.85, 0.95));
  out.x = out.x + params.jaw * 0.32 * q.x * reshape_window(q - vec2<f32>(0.0, 0.32), vec2<f32>(0.75, 0.4));

  let chin = to_face * (fx_face_point(face, FX_FACE.x + 18) * scale - center) / size;
  out.y = out.y - params.chin * 0.07 * reshape_window(q - chin - vec2<f32>(0.0, 0.07), vec2<f32>(0.5, 0.27));

  let nose = to_face * (fx_face_point(face, FX_NOSE_TIP) * scale - center) / size;
  let n = q - nose;
  out.x = out.x + params.nose * 0.4 * n.x * reshape_window(n + vec2<f32>(0.0, 0.06), vec2<f32>(0.2, 0.26));

  for (var side = 0; side < 2; side = side + 1) {
    let part = select(FX_EYE_B, FX_EYE_A, side == 0).x;
    let ends = fx_face_point(face, part) + fx_face_point(face, part + 8);
    let eye = to_face * (0.5 * ends * scale - center) / size;
    let e = q - eye;
    out = out - e * params.eyes * 0.3 * reshape_window(e, vec2<f32>(0.2, 0.17));

    let point = FX_LIPS.x + select(10, 0, side == 0);
    let corner = to_face * (fx_face_point(face, point) * scale - center) / size;
    let away = select(1.0, -1.0, side == 0);
    let lift = vec2<f32>(away * 0.018, -0.042) * params.smile;
    out = out - lift * reshape_window(q - corner, vec2<f32>(0.24, 0.2));
  }
  return out;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let scale = vec2<f32>(fx_aspect(), 1.0);
  let p = uv * scale;
  var offset = vec2<f32>(0.0);
  for (var face = 0; face < FX_FACES; face = face + 1) {
    let weight = fx_face_weight(face);
    let size = fx_face_size(face);
    if (weight <= 0.0 || size <= 0.0) {
      continue;
    }
    let top = fx_face_point(face, FX_FACE.x) * scale;
    let bottom = fx_face_point(face, FX_FACE.x + 18) * scale;
    let center = 0.5 * (top + bottom);
    let down = normalize(bottom - top);
    // Rows: the axes of the face.
    let to_face = mat2x2<f32>(vec2<f32>(down.y, down.x), vec2<f32>(-down.x, down.y));
    let q = to_face * (p - center) / size;
    if (dot(q, q) > 2.0) {
      continue;
    }
    let o = reshape_offset(face, q, to_face, center) * size * weight;
    offset = offset + vec2<f32>(o.x * down.y + o.y * down.x, o.y * down.y - o.x * down.x);
  }
  let near = min(uv, vec2<f32>(1.0) - uv) * scale;
  let from_uv = uv + offset / scale * smoothstep(0.0, 0.06, min(near.x, near.y));
  return fx_sample(src, clamp(from_uv, fx.texel * 0.5, vec2<f32>(1.0) - fx.texel * 0.5));
}
