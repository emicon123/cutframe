//! Glow (design `effects.md` §5.3): the parts brighter than `threshold` are blurred in two
//! quarter-scale passes (13 taps each) and added back over the picture.

fn glow_bright(c: vec4<f32>) -> vec4<f32> {
  let luma = fx_luma(c.rgb);
  let keep = smoothstep(params.threshold, params.threshold + 0.15, luma);
  return c * keep;
}

fn glow_axis(uv: vec2<f32>, dir: vec2<f32>, first: bool) -> vec4<f32> {
  let step_uv = dir * params.radius / 6.0;
  var sum = vec4<f32>(0.0);
  var weight = 0.0;
  for (var i = -6; i <= 6; i = i + 1) {
    let w = exp(-f32(i * i) / 18.0);
    var c = fx_sample(prev, uv + step_uv * f32(i));
    if (first) {
      c = glow_bright(c);
    }
    sum = sum + c * w;
    weight = weight + w;
  }
  return sum / weight;
}

fn glow_h(uv: vec2<f32>) -> vec4<f32> {
  return glow_axis(uv, vec2<f32>(fx.size.y / fx.size.x, 0.0), true);
}

fn glow_v(uv: vec2<f32>) -> vec4<f32> {
  return glow_axis(uv, vec2<f32>(0.0, 1.0), false);
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let base = fx_sample(src, uv);
  let glow = fx_sample(prev, uv) * params.intensity;
  let rgb = min(base.rgb + glow.rgb, vec3<f32>(1.0));
  // Glow may spill past a transparent edge: the alpha covers the brightest added channel.
  let a = clamp(max(base.a, max(max(rgb.r, rgb.g), rgb.b)), 0.0, 1.0);
  return vec4<f32>(rgb, a);
}
