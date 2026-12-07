//! Basic adjustments (design `effects.md`, task 0540 §A). Inputs and the result are
//! premultiplied; the grade works on straight display-referred R'G'B'. White balance, exposure
//! and levels match `app_core::adjust` (the constants there are the contract). Every parameter is
//! neutral at its default, so a default instance renders its input unchanged.
//!
//! Passes: `clarity_h` and `clarity_v` blur the input at quarter scale (a separable Gaussian of
//! radius 0.02 input heights, 25 taps each), then `fx_main` grades `src` and uses the blurred
//! `prev` for clarity.

const CLARITY_RADIUS: f32 = 0.02;

/// 25 Gaussian taps along `dir` (a UV direction scaled to one input height).
fn clarity_blur(uv: vec2<f32>, dir: vec2<f32>) -> vec4<f32> {
  let sigma = CLARITY_RADIUS / 2.0;
  var sum = fx_sample(prev, uv);
  var weight = 1.0;
  for (var i = 1; i <= 12; i = i + 1) {
    let d = CLARITY_RADIUS * f32(i) / 12.0;
    let w = exp(-0.5 * (d / sigma) * (d / sigma));
    sum = sum + (fx_sample(prev, uv + dir * d) + fx_sample(prev, uv - dir * d)) * w;
    weight = weight + 2.0 * w;
  }
  return sum / weight;
}

fn aspect() -> f32 {
  return fx.size.y / max(fx.size.x, 1.0);
}

fn clarity_h(uv: vec2<f32>) -> vec4<f32> {
  return clarity_blur(uv, vec2<f32>(aspect(), 0.0));
}

fn clarity_v(uv: vec2<f32>) -> vec4<f32> {
  return clarity_blur(uv, vec2<f32>(0.0, 1.0));
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_unpremultiply(fx_sample(src, uv));
  var rgb = input.rgb;

  // LUT (an identity texture without one).
  rgb = mix(rgb, fx_lut(rgb), clamp(params.lutAmount, 0.0, 1.0));

  // White balance and exposure, in linear light.
  if (params.temperature != 0.0 || params.tint != 0.0 || params.exposure != 0.0) {
    let gains = vec3<f32>(
      1.0 + 0.3 * params.temperature,
      1.0 - 0.3 * params.tint,
      1.0 - 0.3 * params.temperature,
    );
    rgb = fx_to_display(fx_to_linear(rgb) * gains * exp2(2.0 * params.exposure));
  }

  // Levels: white point 1 - 0.2 whites, black point -0.2 blacks.
  let white = 1.0 - 0.2 * params.whites;
  let black = -0.2 * params.blacks;
  rgb = clamp((rgb - vec3<f32>(black)) / (white - black), vec3<f32>(0.0), vec3<f32>(1.0));

  // Highlights and shadows: luma-masked lifts on the upper and lower half.
  if (params.highlights != 0.0 || params.shadows != 0.0) {
    let l = fx_luma(rgb);
    let low = 1.0 - smoothstep(0.0, 0.5, l);
    let high = smoothstep(0.5, 1.0, l);
    rgb = rgb + vec3<f32>(0.25 * params.shadows * low + 0.25 * params.highlights * high);
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
  }

  // Contrast: an S-curve around 0.5 (+), towards flat grey (-).
  if (params.contrast > 0.0) {
    let s = rgb * rgb * (vec3<f32>(3.0) - 2.0 * rgb);
    rgb = mix(rgb, s, params.contrast);
  } else if (params.contrast < 0.0) {
    rgb = mix(rgb, vec3<f32>(0.5), -params.contrast);
  }

  // Brightness: a mid-tone gamma, the ends stay fixed.
  if (params.brightness != 0.0) {
    rgb = pow(max(rgb, vec3<f32>(1e-6)), vec3<f32>(exp2(-params.brightness)));
  }

  // Saturation (-1 grey, +1 double) and vibrance (weighted towards dull pixels).
  if (params.saturation != 0.0) {
    rgb = fx_saturation(rgb, 1.0 + params.saturation);
  }
  if (params.vibrance != 0.0) {
    let chroma = max(rgb.r, max(rgb.g, rgb.b)) - min(rgb.r, min(rgb.g, rgb.b));
    rgb = fx_saturation(rgb, 1.0 + params.vibrance * (1.0 - clamp(chroma, 0.0, 1.0)));
  }

  // Clarity: mid-tone local contrast against the blurred input.
  if (params.clarity != 0.0) {
    let detail = fx_luma(input.rgb) - fx_luma(fx_unpremultiply(fx_sample(prev, uv)).rgb);
    let l = fx_luma(rgb);
    let mid = 1.0 - abs(2.0 * l - 1.0);
    rgb = rgb + vec3<f32>(params.clarity * 1.5 * detail * mid);
  }

  // Sharpen: an unsharp mask of five taps, radius 0.001 input heights.
  if (params.sharpen > 0.0) {
    let o = vec2<f32>(0.001 * aspect(), 0.001);
    let around = (
      fx_unpremultiply(fx_sample(src, uv + vec2<f32>(o.x, 0.0))).rgb +
      fx_unpremultiply(fx_sample(src, uv - vec2<f32>(o.x, 0.0))).rgb +
      fx_unpremultiply(fx_sample(src, uv + vec2<f32>(0.0, o.y))).rgb +
      fx_unpremultiply(fx_sample(src, uv - vec2<f32>(0.0, o.y))).rgb
    ) * 0.25;
    rgb = rgb + (input.rgb - around) * (2.0 * params.sharpen);
  }

  // Fade: lifted blacks, lower contrast (a matte).
  if (params.fade > 0.0) {
    rgb = mix(rgb, rgb * 0.78 + vec3<f32>(0.12), params.fade);
  }

  // Vignette: darkens the edges; the distance is in input heights, so it is aspect-aware.
  if (params.vignette > 0.0) {
    let d = length((uv - vec2<f32>(0.5)) * vec2<f32>(1.0 / aspect(), 1.0));
    rgb = rgb * (1.0 - 0.8 * params.vignette * smoothstep(0.35, 1.0, d));
  }

  // Grain: luma noise in cells of 1/1080 of the input height, new every frame.
  if (params.grain > 0.0) {
    let cell = floor(uv * vec2<f32>(1080.0 / aspect(), 1080.0));
    let n = fx_hash(cell, fx.seed + fx.frame) - 0.5;
    rgb = rgb + vec3<f32>(0.2 * params.grain * n);
  }

  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), input.a));
}
