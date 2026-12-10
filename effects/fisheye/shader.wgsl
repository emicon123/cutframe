//! Fisheye (design `effects.md` §5.3): inside `radius` input heights of `center` the distance
//! is remapped by r^e (e > 1 bulges out, e < 1 pinches in); the edge of the circle stays put.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let p = (uv - params.center) * vec2<f32>(aspect, 1.0);
  let r = length(p) / params.radius;
  var q = p;
  if (r > 0.0 && r < 1.0) {
    let e = select(1.0 / (1.0 - params.amount), 1.0 + params.amount, params.amount >= 0.0);
    q = p * (pow(r, e) / r);
  }
  return fx_sample(src, params.center + q / vec2<f32>(aspect, 1.0));
}
