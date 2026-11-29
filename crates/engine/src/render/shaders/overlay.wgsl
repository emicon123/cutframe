// Editing chrome over the preview (docs/design/preview-manipulation.md §5): solid-colour
// triangles in window pixels (selection outlines, handles, guides), drawn over the presented
// picture with straight-alpha blending. Preview only: never part of the render graph, so export
// never contains it. Engine-internal like present.wgsl, not an effect.

struct Params {
    // The target size in pixels; zw is padding.
    size: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) colour: vec4<f32>,
};

@vertex
fn vs_main(@location(0) position: vec2<f32>, @location(1) colour: vec4<f32>) -> VertexOutput {
    // Window pixels (y down) to clip space (y up).
    let ndc = vec2<f32>(
        position.x / params.size.x * 2.0 - 1.0,
        1.0 - position.y / params.size.y * 2.0,
    );
    var out: VertexOutput;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.colour = colour;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.colour;
}
