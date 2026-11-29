// One direction of the separable Gaussian blur of the canvas background
// (docs/design/render-graph.md §4.2 step 1, task 0350). Runs twice on a quarter-size
// Rgba16Float texture: horizontally, then vertically. Premultiplied colour blurs as it is.

struct Blur {
    // UV distance of one texel along the blur direction.
    step: vec2<f32>,
    // Gaussian sigma in texels (> 0 when radius > 0).
    sigma: f32,
    // Taps on each side of the centre (a whole number, 0 = copy).
    radius: f32,
};

@group(0) @binding(0) var<uniform> blur: Blur;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var source: texture_2d<f32>;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    // One triangle that covers the target.
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let p = corners[index];
    var out: VertexOut;
    out.position = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    var sum = textureSampleLevel(source, source_sampler, in.uv, 0.0);
    var total = 1.0;
    let taps = i32(blur.radius);
    let k = -0.5 / max(blur.sigma * blur.sigma, 1e-6);
    for (var i = 1; i <= taps; i = i + 1) {
        let x = f32(i);
        let w = exp(k * x * x);
        let offset = blur.step * x;
        sum = sum + w * (textureSampleLevel(source, source_sampler, in.uv + offset, 0.0)
            + textureSampleLevel(source, source_sampler, in.uv - offset, 0.0));
        total = total + 2.0 * w;
    }
    return sum / total;
}
