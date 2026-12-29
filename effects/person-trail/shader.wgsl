//! Person trail (F4.09, design `local-cutout.md` §6.2): where the subject was `length` times 0.08 s
//! ago, as silhouettes in `colour`, the older the fainter, behind the subject and over the
//! background. There is none beyond a cut or the start of the media.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let base = fx_sample(src, uv);
  var shade = 0.0;
  for (var n = 1; n <= params.length; n = n + 1) {
    let strength = 1.0 - f32(n - 1) / f32(params.length);
    shade = max(shade, fx_matte_past(uv, u32(n)) * strength);
  }
  let trail = fx_premultiply(params.colour) * shade * params.opacity;
  return fx_behind(base, trail, fx_matte(uv));
}
