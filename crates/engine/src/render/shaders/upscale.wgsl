// The upscaling network (docs/design/video-upscaling.md §4.2): SRVGGNetCompact, 2x. Mirrors
// `engine::upscale::reference`.
//
// One tile of the picture at a time. `load` puts its pixels into a feature buffer, `conv` runs once per
// layer and row band, from one buffer into the other, and `store` adds the last layer's values to the
// enlarged pixels.
//
// A feature buffer holds `stride` groups of 4 channels per pixel, each packed as 4 16-bit floats, and a
// border of one pixel that stays zero around the tile: the padding of the convolutions.
//
// `conv` computes 16 outputs of 4 neighbouring pixels at once: reading the weights is what takes the
// time, and every one is used for all four.

struct Params {
    // Of the tile, in the picture.
    origin: vec2<u32>,
    size: vec2<u32>,
    // The part of the tile that is kept: its first pixel and the one after its last.
    keep_from: vec2<u32>,
    keep_to: vec2<u32>,
    // Groups per pixel in the buffers, and of the layer's input.
    stride: u32,
    inputs: u32,
    // Where the layer's values start in `weights`.
    weights: u32,
    first_row: u32,
};

@group(0) @binding(0) var<uniform> params: Params;
// Pairs of vectors of 4 16-bit floats. Per layer and block of 16 outputs: the biases, the PReLU slopes,
// then for every kernel row, input group, output group and kernel column a 4 x 4 matrix.
@group(0) @binding(1) var<storage, read> weights: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> source: array<vec2<u32>>;
@group(0) @binding(3) var<storage, read_write> results: array<vec2<u32>>;
@group(0) @binding(4) var picture: texture_2d<f32>;
@group(0) @binding(5) var enlarged: texture_storage_2d<rgba16float, write>;

fn unpack(value: vec2<u32>) -> vec4<f32> {
    return vec4<f32>(unpack2x16float(value.x), unpack2x16float(value.y));
}

// Rounds to the nearest: `pack2x16float` cuts the last 13 bits off on D3D12, and over 18 layers that
// adds up to more than one of 255 steps. What it gets here has nothing left to cut off.
fn pack(value: vec4<f32>) -> vec2<u32> {
    let bits = (bitcast<vec4<u32>>(value) + 0x1000u) & vec4<u32>(0xffffe000u);
    let rounded = bitcast<vec4<f32>>(bits);
    return vec2<u32>(pack2x16float(rounded.xy), pack2x16float(rounded.zw));
}

// The first group of pixel `p` of the tile.
fn at(p: vec2<u32>) -> u32 {
    return ((p.y + 1u) * (params.size.x + 2u) + p.x + 1u) * params.stride;
}

fn pixel(p: vec2<u32>) -> vec3<f32> {
    let value = textureLoad(picture, params.origin + p, 0).rgb;
    return clamp(value, vec3<f32>(0.0), vec3<f32>(1.0));
}

@compute @workgroup_size(8, 8)
fn load(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.size) {
        return;
    }
    results[at(id.xy)] = pack(vec4<f32>(pixel(id.xy), 0.0));
}

fn matrix_at(w: u32) -> mat4x4<f32> {
    let l = weights[w];
    let r = weights[w + 1u];
    return mat4x4<f32>(unpack(l.xy), unpack(l.zw), unpack(r.xy), unpack(r.zw));
}

fn activated(value: vec4<f32>, slope: vec2<u32>) -> vec2<u32> {
    return pack(max(value, vec4<f32>(0.0)) + unpack(slope) * min(value, vec4<f32>(0.0)));
}

@compute @workgroup_size(4, 8)
fn conv(@builtin(global_invocation_id) id: vec3<u32>) {
    // The first of the four pixels.
    let p = vec2<u32>(4u * id.x, id.y + params.first_row);
    if any(p >= params.size) {
        return;
    }
    let start = params.weights + id.z * (4u + 72u * params.inputs);
    let bias0 = weights[start];
    let bias1 = weights[start + 1u];
    // One output group each, with a column per pixel.
    var a = mat4x4<f32>(unpack(bias0.xy), unpack(bias0.xy), unpack(bias0.xy), unpack(bias0.xy));
    var b = mat4x4<f32>(unpack(bias0.zw), unpack(bias0.zw), unpack(bias0.zw), unpack(bias0.zw));
    var c = mat4x4<f32>(unpack(bias1.xy), unpack(bias1.xy), unpack(bias1.xy), unpack(bias1.xy));
    var d = mat4x4<f32>(unpack(bias1.zw), unpack(bias1.zw), unpack(bias1.zw), unpack(bias1.zw));
    let stride = params.stride;
    let row = (params.size.x + 2u) * stride;
    var w = start + 4u;
    var line = at(p) - row - stride;
    for (var y = 0u; y < 3u; y++) {
        for (var i = 0u; i < params.inputs; i++) {
            let v0 = unpack(source[line + i]);
            let v1 = unpack(source[line + i + stride]);
            let v2 = unpack(source[line + i + 2u * stride]);
            let v3 = unpack(source[line + i + 3u * stride]);
            let v4 = unpack(source[line + i + 4u * stride]);
            let v5 = unpack(source[line + i + 5u * stride]);
            // What lies left of the four pixels, on them and right of them.
            let left = mat4x4<f32>(v0, v1, v2, v3);
            let middle = mat4x4<f32>(v1, v2, v3, v4);
            let right = mat4x4<f32>(v2, v3, v4, v5);
            a += matrix_at(w) * left + matrix_at(w + 2u) * middle + matrix_at(w + 4u) * right;
            b += matrix_at(w + 6u) * left + matrix_at(w + 8u) * middle + matrix_at(w + 10u) * right;
            c += matrix_at(w + 12u) * left + matrix_at(w + 14u) * middle + matrix_at(w + 16u) * right;
            d += matrix_at(w + 18u) * left + matrix_at(w + 20u) * middle + matrix_at(w + 22u) * right;
            w += 24u;
        }
        line += row;
    }
    let slope0 = weights[start + 2u];
    let slope1 = weights[start + 3u];
    for (var n = 0u; n < min(4u, params.size.x - p.x); n++) {
        let to = at(p) + n * stride + 4u * id.z;
        results[to] = activated(a[n], slope0.xy);
        results[to + 1u] = activated(b[n], slope0.zw);
        results[to + 2u] = activated(c[n], slope1.xy);
        results[to + 3u] = activated(d[n], slope1.zw);
    }
}

@compute @workgroup_size(8, 8)
fn store(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = params.keep_from + id.xy;
    if any(p >= params.keep_to) {
        return;
    }
    // Per colour, the four pixels it becomes.
    let first = at(p);
    let r = unpack(source[first]);
    let g = unpack(source[first + 1u]);
    let b = unpack(source[first + 2u]);
    let base = pixel(p);
    for (var n = 0u; n < 4u; n++) {
        let to = 2u * (params.origin + p) + vec2<u32>(n & 1u, n >> 1u);
        textureStore(enlarged, to, vec4<f32>(base + vec3<f32>(r[n], g[n], b[n]), 1.0));
    }
}
