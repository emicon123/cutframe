//! Chroma key (design `compositing.md` §3, F2.66): makes the colour `params.key` transparent.
//! The distance between a pixel and the key is measured on the BT.709 Cb/Cr plane (luma
//! ignored, so shadows on the screen key too), scaled so that pure primaries are about 1 apart.
//! Below `0.5 * intensity` the pixel is removed, over the next `0.5 * edge` it fades in. Spill:
//! what remains loses `spill` of its chroma in the key's direction (luma kept), which removes the
//! green or blue fringe. Premultiplied in and out.

fn ck_chroma(rgb: vec3<f32>) -> vec2<f32> {
  let y = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
  return vec2<f32>((rgb.b - y) / 1.8556, (rgb.r - y) / 1.5748) * 2.0;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_unpremultiply(fx_sample(src, uv));
  let key = ck_chroma(params.key.rgb);
  let c = ck_chroma(input.rgb);
  let d = length(c - key);
  let t = 0.5 * clamp(params.intensity, 0.0, 1.0);
  let e = 0.5 * clamp(params.edge, 0.0, 1.0) + 1e-3;
  let alpha = smoothstep(t, t + e, d);
  // Spill: remove the part of the chroma that points towards the key.
  var rgb = input.rgb;
  let key_len = length(key);
  if (key_len > 1e-4) {
    let dir = key / key_len;
    let along = max(dot(c, dir), 0.0);
    let reduced = c - dir * along * clamp(params.spill, 0.0, 1.0);
    let y = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let cb = reduced.x * 0.5 * 1.8556;
    let cr = reduced.y * 0.5 * 1.5748;
    let r = y + cr;
    let b = y + cb;
    let g = (y - 0.2126 * r - 0.0722 * b) / 0.7152;
    rgb = clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
  }
  return fx_premultiply(vec4<f32>(rgb, input.a * alpha));
}
