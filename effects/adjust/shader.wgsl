//! Basic adjustments (design `effects.md`, task 0540 §A). Inputs and the result are
//! premultiplied; the grade works on straight display-referred R'G'B'. White balance, exposure
//! and levels match `app_core::adjust` (the constants there are the contract). Every parameter is
//! neutral at its default, so a default instance renders its input unchanged.
//!
//! Curves, then HSL and the hue curves, come after saturation and vibrance (task 0760, design
//! `curves-hsl.md` §5); `app_core::adjust` holds the same maths for the colour part.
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

/// Whether any HSL slider or hue or luma curve is set.
fn colour_is_set() -> bool {
  let sliders =
    abs(params.hslRedHue) + abs(params.hslRedSat) + abs(params.hslRedLum) +
    abs(params.hslOrangeHue) + abs(params.hslOrangeSat) + abs(params.hslOrangeLum) +
    abs(params.hslYellowHue) + abs(params.hslYellowSat) + abs(params.hslYellowLum) +
    abs(params.hslGreenHue) + abs(params.hslGreenSat) + abs(params.hslGreenLum) +
    abs(params.hslAquaHue) + abs(params.hslAquaSat) + abs(params.hslAquaLum) +
    abs(params.hslBlueHue) + abs(params.hslBlueSat) + abs(params.hslBlueLum) +
    abs(params.hslPurpleHue) + abs(params.hslPurpleSat) + abs(params.hslPurpleLum) +
    abs(params.hslMagentaHue) + abs(params.hslMagentaSat) + abs(params.hslMagentaLum);
  let curves =
    params.curveHueHue | params.curveHueSat | params.curveHueLum | params.curveLumaSat;
  return sliders > 0.0 || curves != 0u;
}

/// The HSL sliders (hue, saturation, lightness) at `hue` in turns: a smooth blend of the two
/// nearest of the bands centred at 0, 30, 60, 120, 180, 240, 270 and 300 degrees.
fn hsl_at(hue: f32) -> vec3<f32> {
  let red = vec3<f32>(params.hslRedHue, params.hslRedSat, params.hslRedLum);
  let orange = vec3<f32>(params.hslOrangeHue, params.hslOrangeSat, params.hslOrangeLum);
  let yellow = vec3<f32>(params.hslYellowHue, params.hslYellowSat, params.hslYellowLum);
  let green = vec3<f32>(params.hslGreenHue, params.hslGreenSat, params.hslGreenLum);
  let aqua = vec3<f32>(params.hslAquaHue, params.hslAquaSat, params.hslAquaLum);
  let blue = vec3<f32>(params.hslBlueHue, params.hslBlueSat, params.hslBlueLum);
  let purple = vec3<f32>(params.hslPurpleHue, params.hslPurpleSat, params.hslPurpleLum);
  let magenta = vec3<f32>(params.hslMagentaHue, params.hslMagentaSat, params.hslMagentaLum);
  let d = hue * 360.0;
  if (d < 30.0) {
    return mix(red, orange, smoothstep(0.0, 30.0, d));
  } else if (d < 60.0) {
    return mix(orange, yellow, smoothstep(30.0, 60.0, d));
  } else if (d < 120.0) {
    return mix(yellow, green, smoothstep(60.0, 120.0, d));
  } else if (d < 180.0) {
    return mix(green, aqua, smoothstep(120.0, 180.0, d));
  } else if (d < 240.0) {
    return mix(aqua, blue, smoothstep(180.0, 240.0, d));
  } else if (d < 270.0) {
    return mix(blue, purple, smoothstep(240.0, 270.0, d));
  } else if (d < 300.0) {
    return mix(purple, magenta, smoothstep(270.0, 300.0, d));
  }
  return mix(magenta, red, smoothstep(300.0, 360.0, d));
}

/// HSL and the hue and luma curves. Every change scales with the pixel's chroma, so greys and
/// noise in near-greys stay as they are.
fn colour(rgb: vec3<f32>) -> vec3<f32> {
  let high = max(rgb.r, max(rgb.g, rgb.b));
  let low = min(rgb.r, min(rgb.g, rgb.b));
  let chroma = high - low;
  if (chroma <= 0.0) {
    return rgb;
  }
  var sixths = (rgb.r - rgb.g) / chroma + 4.0;
  if (high == rgb.r) {
    sixths = (rgb.g - rgb.b) / chroma;
  } else if (high == rgb.g) {
    sixths = (rgb.b - rgb.r) / chroma + 2.0;
  }
  let hue = fract(sixths / 6.0);
  let l = fx_luma(rgb);
  let hsl = hsl_at(hue);
  let turn = hsl.x / 12.0 + fx_curve(params.curveHueHue, hue) / 6.0;
  let saturation = (1.0 + hsl.y)
    * (1.0 + fx_curve(params.curveHueSat, hue))
    * (1.0 + fx_curve(params.curveLumaSat, l));
  let lightness = hsl.z + fx_curve(params.curveHueLum, hue);

  // The turned hue at the pixel's own chroma, floor and luma.
  let h = fract(hue + turn) * 6.0;
  let pure = clamp(
    vec3<f32>(abs(h - 3.0) - 1.0, 2.0 - abs(h - 2.0), 2.0 - abs(h - 4.0)),
    vec3<f32>(0.0),
    vec3<f32>(1.0),
  );
  let turned = vec3<f32>(low) + chroma * pure;
  let lift = lightness * 0.5 * chroma;
  return vec3<f32>(l + lift) + (turned - vec3<f32>(fx_luma(turned))) * saturation;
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

  // Curves: the master curve on every channel, then each channel's own.
  if ((params.curveMaster | params.curveRed | params.curveGreen | params.curveBlue) != 0u) {
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    rgb = rgb + vec3<f32>(
      fx_curve(params.curveMaster, rgb.r),
      fx_curve(params.curveMaster, rgb.g),
      fx_curve(params.curveMaster, rgb.b),
    );
    rgb = rgb + vec3<f32>(
      fx_curve(params.curveRed, rgb.r),
      fx_curve(params.curveGreen, rgb.g),
      fx_curve(params.curveBlue, rgb.b),
    );
  }

  // HSL and the hue and luma curves.
  if (colour_is_set()) {
    rgb = colour(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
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
