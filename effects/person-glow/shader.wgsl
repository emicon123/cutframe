//! Person glow (F4.09, design `local-cutout.md` §6.2): the clip's matte blurred in two quarter-scale
//! passes (13 taps each, as in `glow`), drawn in `colour` behind the subject and over the background.

fn halo_weight(i: i32) -> f32 {
  return exp(-f32(i * i) / 18.0);
}

fn halo_h(uv: vec2<f32>) -> vec4<f32> {
  let step_uv = vec2<f32>(fx.size.y / fx.size.x, 0.0) * params.radius / 6.0;
  var sum = 0.0;
  var weight = 0.0;
  for (var i = -6; i <= 6; i = i + 1) {
    sum = sum + fx_matte(uv + step_uv * f32(i)) * halo_weight(i);
    weight = weight + halo_weight(i);
  }
  return vec4<f32>(sum / weight);
}

fn halo_v(uv: vec2<f32>) -> vec4<f32> {
  let step_uv = vec2<f32>(0.0, params.radius / 6.0);
  var sum = 0.0;
  var weight = 0.0;
  for (var i = -6; i <= 6; i = i + 1) {
    sum = sum + fx_sample(prev, uv + step_uv * f32(i)).r * halo_weight(i);
    weight = weight + halo_weight(i);
  }
  return vec4<f32>(sum / weight);
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let base = fx_sample(src, uv);
  let light = clamp(fx_sample(prev, uv).r * params.intensity, 0.0, 1.0);
  let halo = fx_premultiply(params.colour) * light;
  return fx_behind(base, halo, fx_matte(uv));
}
