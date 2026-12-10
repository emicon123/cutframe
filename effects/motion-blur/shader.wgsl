//! Motion blur (design `effects.md` §5.3): 31 taps along `angle`, spread over `distance` input
//! heights centred on the pixel, weighted towards the middle.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let a = radians(params.angle);
  let dir = vec2<f32>(cos(a) / aspect, sin(a)) * params.distance;
  var sum = vec4<f32>(0.0);
  var weight = 0.0;
  for (var i = -15; i <= 15; i = i + 1) {
    let s = f32(i) / 15.0;
    let w = 1.0 - 0.5 * abs(s);
    sum = sum + fx_sample(src, uv + dir * (s * 0.5)) * w;
    weight = weight + w;
  }
  return sum / weight;
}
