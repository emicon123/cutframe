//! Light leak (design `effects.md` §5.3): a warm glow in `params.color` sweeps from left to right
//! across the picture and screens over it while side A (`src`) dissolves into side B (`src_b`).
//! Distances are in input heights. Inputs and the result are premultiplied; the colour
//! parameter is straight alpha.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let aspect = fx.size.x / fx.size.y;
  let base = fx_unpremultiply(mix(fx_sample(src, uv), fx_sample(src_b, uv), smoothstep(0.3, 0.7, p)));
  let q = uv * vec2<f32>(aspect, 1.0);
  let strength = sin(p * 3.14159265);
  // A large soft blob and a smaller, hotter one trailing it, both drifting down a little.
  let centre = vec2<f32>(mix(-0.4, aspect + 0.4, p), mix(0.3, 0.6, p));
  let glow = exp(-dot(q - centre, q - centre) / 0.18);
  let hot_centre = centre + vec2<f32>(-0.25, 0.15);
  let hot = exp(-dot(q - hot_centre, q - hot_centre) / 0.04);
  let tint = params.color.rgb * params.color.a;
  let leak = clamp((tint * glow + mix(tint, vec3<f32>(1.0), 0.5) * hot) * strength * 1.4, vec3<f32>(0.0), vec3<f32>(1.0));
  let rgb = vec3<f32>(1.0) - (vec3<f32>(1.0) - base.rgb) * (vec3<f32>(1.0) - leak);
  return fx_premultiply(vec4<f32>(rgb, base.a));
}
