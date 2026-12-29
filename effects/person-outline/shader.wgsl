//! Person outline (F4.09, design `local-cutout.md` §6.2): the clip's matte grown by `width` input
//! heights (the largest value on 3 rings of 16 taps, at half scale), drawn in `colour` behind the
//! subject and over the background. `softness` fades the line outwards.

fn outline_grow(uv: vec2<f32>) -> vec4<f32> {
  let scale = vec2<f32>(fx.size.y / fx.size.x, 1.0) * params.width;
  var grown = fx_matte(uv);
  for (var ring = 1; ring <= 3; ring = ring + 1) {
    let r = f32(ring) / 3.0;
    let strength = 1.0 - params.softness * r;
    for (var i = 0; i < 16; i = i + 1) {
      // Every other ring is turned by half a tap.
      let angle = (f32(i) + 0.5 * f32(ring & 1)) * 0.3926991;
      let at = uv + vec2<f32>(cos(angle), sin(angle)) * r * scale;
      grown = max(grown, fx_matte(at) * strength);
    }
  }
  return vec4<f32>(grown);
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let base = fx_sample(src, uv);
  let line = fx_premultiply(params.colour) * fx_sample(prev, uv).r;
  return fx_behind(base, line, fx_matte(uv));
}
