// The detail filter after the upscaling network (docs/design/video-upscaling.md §4.4). Mirrors
// `engine::upscale::reference::Detail`.
//
// The result is a smooth enlargement of the input plus what the network adds to it: without the added
// brightness and colour of whole areas, weaker, and averaged over time where the input does not change.
//
// Entry points, in this order: `change`, `measure`, `cut`, `settle` (in bands of rows).

struct Params {
    // Of the input.
    size: vec2<u32>,
    cells: vec2<u32>,
    first_row: u32,
    // 1 when there is an earlier frame.
    follows: u32,
    pad0: u32,
    pad1: u32,
};

// Side of a cell in input pixels, and of the window the change is averaged over: 2 * REACH + 1.
const CELL: u32 = 16u;
const REACH: i32 = 2;
// Of the earlier detail where nothing changes.
const KEEP: f32 = 0.9;
// Mean change of the input at which it starts to count for less, and for nothing.
const STILL: f32 = 1.0 / 255.0;
const MOVING: f32 = 6.0 / 255.0;
// How much of the detail is added.
const STRENGTH: f32 = 0.7;
// A cut: more than half of the cells change by more than this.
const CUT: f32 = 12.0 / 255.0;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var previous: texture_2d<f32>;
@group(0) @binding(3) var enlarged: texture_2d<f32>;
@group(0) @binding(4) var history: texture_2d<f32>;
@group(0) @binding(5) var next_history: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var result: texture_storage_2d<rgba16float, write>;
// Per cell what the network adds on average, and in `w` the change. After the last one: 1 in `x` at a cut.
@group(0) @binding(7) var<storage, read_write> cells: array<vec4<f32>>;
// Per input pixel.
@group(0) @binding(8) var<storage, read_write> changes: array<f32>;

fn limited(value: vec4<f32>) -> vec3<f32> {
    return clamp(value.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn difference(p: vec2<i32>) -> f32 {
    let d = abs(limited(textureLoad(picture, p, 0)) - limited(textureLoad(previous, p, 0)));
    return (d.r + d.g + d.b) / 3.0;
}

@compute @workgroup_size(8, 8)
fn change(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.size) {
        return;
    }
    let p = vec2<i32>(id.xy);
    let start = max(p - REACH, vec2<i32>(0));
    let to = min(p + REACH, vec2<i32>(params.size) - 1);
    var sum = 0.0;
    for (var y = start.y; y <= to.y; y++) {
        for (var x = start.x; x <= to.x; x++) {
            sum += difference(vec2<i32>(x, y));
        }
    }
    let count = (to - start + 1).x * (to - start + 1).y;
    changes[id.y * params.size.x + id.x] = sum / f32(count);
}

@compute @workgroup_size(4, 4)
fn measure(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= params.cells) {
        return;
    }
    let start = id.xy * CELL;
    let to = min(start + CELL, params.size);
    var added = vec3<f32>(0.0);
    var changed = 0.0;
    for (var y = start.y; y < to.y; y++) {
        for (var x = start.x; x < to.x; x++) {
            let p = vec2<u32>(x, y);
            var sum = vec3<f32>(0.0);
            for (var n = 0u; n < 4u; n++) {
                sum += limited(textureLoad(enlarged, 2u * p + vec2<u32>(n & 1u, n >> 1u), 0));
            }
            added += sum / 4.0 - limited(textureLoad(picture, p, 0));
            changed += difference(vec2<i32>(p));
        }
    }
    let count = f32((to.x - start.x) * (to.y - start.y));
    cells[id.y * params.cells.x + id.x] = vec4<f32>(added, changed) / count;
}

@compute @workgroup_size(1)
fn cut() {
    let count = params.cells.x * params.cells.y;
    var changed = 0u;
    for (var n = 0u; n < count; n++) {
        if cells[n].w > CUT {
            changed += 1u;
        }
    }
    cells[count] = vec4<f32>(select(0.0, 1.0, 2u * changed > count), 0.0, 0.0, 0.0);
}

// Weights of four neighbours, a quarter of a pixel after the second one.
const CUBIC = vec4<f32>(-0.084375, 0.871875, 0.240625, -0.028125);

fn cell(p: vec2<i32>) -> vec3<f32> {
    let at = clamp(p, vec2<i32>(0), vec2<i32>(params.cells) - 1);
    return cells[u32(at.y) * params.cells.x + u32(at.x)].rgb;
}

@compute @workgroup_size(8, 8)
fn settle(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = vec2<u32>(id.x, id.y + params.first_row);
    if any(p >= 2u * params.size) {
        return;
    }
    // The smooth enlargement. Even pixels lie a quarter before an input pixel, odd ones after it.
    let start = p / 2u;
    let toward = select(vec2<i32>(-1), vec2<i32>(1), (p & vec2<u32>(1u)) == vec2<u32>(1u));
    let last = vec2<i32>(params.size) - 1;
    var base = vec3<f32>(0.0);
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let at = vec2<i32>(start) + (vec2<i32>(x, y) - 1) * toward;
            let value = limited(textureLoad(picture, clamp(at, vec2<i32>(0), last), 0));
            base += CUBIC[x] * CUBIC[y] * value;
        }
    }
    base = clamp(base, vec3<f32>(0.0), vec3<f32>(1.0));

    // What the network adds around here, between the middles of four cells.
    let place = (vec2<f32>(p) + 0.5) / f32(2u * CELL) - 0.5;
    let corner = vec2<i32>(floor(place));
    let part = place - floor(place);
    let added = mix(
        mix(cell(corner), cell(corner + vec2<i32>(1, 0)), part.x),
        mix(cell(corner + vec2<i32>(0, 1)), cell(corner + vec2<i32>(1, 1)), part.x),
        part.y,
    );
    var detail = limited(textureLoad(enlarged, p, 0)) - base - added;

    let is_cut = cells[params.cells.x * params.cells.y].x > 0.5;
    if params.follows == 1u && !is_cut {
        let changed = changes[start.y * params.size.x + start.x];
        let keep = KEEP * (1.0 - smoothstep(STILL, MOVING, changed));
        detail = mix(detail, textureLoad(history, p, 0).rgb, keep);
    }
    textureStore(next_history, p, vec4<f32>(detail, 1.0));
    let sum = clamp(base + STRENGTH * detail, vec3<f32>(0.0), vec3<f32>(1.0));
    textureStore(result, p, vec4<f32>(sum, 1.0));
}
