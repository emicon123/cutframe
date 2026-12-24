// Ordered dither of the output passes (docs/adr/0014-colour-pipeline-precision.md), prepended to
// present.wgsl and nv12.wgsl. Mirrors `engine::color::dither_offset`; change both or neither.

// The offset to add to a value in code units before it is rounded, for the target pixel `p`:
// an 8 x 8 Bayer pattern of +-0.369 code. Values within 0.13 code of a code value stay that code,
// so 8-bit content (exact up to the rounding of the Rgba16Float canvas) passes unchanged.
fn dither_offset(p: vec2<u32>) -> f32 {
    let a = p.x ^ p.y;
    let b = p.y;
    let index = ((a & 1u) << 5u) | ((b & 1u) << 4u)
        | ((a & 2u) << 2u) | ((b & 2u) << 1u)
        | ((a & 4u) >> 1u) | ((b & 4u) >> 2u);
    return 0.75 * ((f32(index) + 0.5) / 64.0 - 0.5);
}
