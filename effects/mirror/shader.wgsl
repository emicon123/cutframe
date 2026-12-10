//! Mirror (design `effects.md` §5.3): `left` copies the left half mirrored onto the right,
//! `right`, `top` and `bottom` likewise; `quad` shows the picture four times at half size,
//! mirrored so the copies meet at their edges.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  var p = uv;
  switch params.mode {
    case 0u: { p.x = 0.5 - abs(uv.x - 0.5); }
    case 1u: { p.x = 0.5 + abs(uv.x - 0.5); }
    case 2u: { p.y = 0.5 - abs(uv.y - 0.5); }
    case 3u: { p.y = 0.5 + abs(uv.y - 0.5); }
    default: {
      let q = uv * 2.0;
      p = select(q, vec2<f32>(2.0) - q, q > vec2<f32>(1.0));
    }
  }
  return fx_sample(src, p);
}
