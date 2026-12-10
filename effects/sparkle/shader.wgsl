//! Sparkle (design `effects.md` §5.3): a grid of cells three star sizes wide; a cell may hold a
//! star (by `density`) placed at a random point, drawn only where the picture there is brighter
//! than `threshold`, twinkling over time. Each pixel checks its own and the eight neighbouring
//! cells (9 iterations). Stars never go fully dark (they pulse between 20 % and 100 %).

fn sparkle_star(d: vec2<f32>, size: f32) -> f32 {
  let ray_h = max(0.0, 1.0 - abs(d.x) / size) * exp(-abs(d.y) / (size * 0.06));
  let ray_v = max(0.0, 1.0 - abs(d.y) / size) * exp(-abs(d.x) / (size * 0.06));
  let core = exp(-dot(d, d) / (size * size * 0.02));
  return ray_h + ray_v + core;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let cell_size = params.size * 3.0;
  let p = vec2<f32>(uv.x * aspect, uv.y);
  let here = floor(p / cell_size);
  var light = 0.0;
  for (var j = -1; j <= 1; j = j + 1) {
    for (var i = -1; i <= 1; i = i + 1) {
      let cell = here + vec2<f32>(f32(i), f32(j)) + vec2<f32>(4096.0);
      let h = fx_hash(cell, fx.seed);
      if (h < params.density * 0.6) {
        let star = (cell - vec2<f32>(4096.0) + vec2<f32>(fx_hash(cell + vec2<f32>(0.0, 9000.0), fx.seed),
                                                       fx_hash(cell + vec2<f32>(9000.0, 0.0), fx.seed))) * cell_size;
        let under = fx_unpremultiply(fx_sample(src, vec2<f32>(star.x / aspect, star.y)));
        let bright = smoothstep(params.threshold - 0.1, params.threshold, fx_luma(under.rgb));
        let twinkle = 0.6 + 0.4 * sin(fx.time * 5.0 + h * 60.0);
        light = light + sparkle_star(p - star, params.size * (0.5 + 0.5 * twinkle)) * bright * twinkle;
      }
    }
  }
  let base = fx_unpremultiply(fx_sample(src, uv));
  let add = params.colour.rgb * clamp(light, 0.0, 1.0) * params.amount * params.colour.a;
  let rgb = vec3<f32>(1.0) - (vec3<f32>(1.0) - base.rgb) * (vec3<f32>(1.0) - add);
  return fx_premultiply(vec4<f32>(rgb, base.a));
}
