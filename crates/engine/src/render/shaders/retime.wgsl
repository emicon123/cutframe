// The frame effects of a video layer (docs/design/retime-image-processing.md §5): the motion between
// two source frames, pictures in between, averages, motion blur and noise reduction. Every pass is
// one full-screen triangle into a texture; `render/retime.rs` orders them.
//
// Motion ("flow") is stored in fractions of the picture, for both directions at once: `xy` is
// where the point of frame A at this place is in frame B (as a distance), `zw` the other way round.
// A `grad` texture holds x: luma, yz: its slope per texel.

struct Params {
    // xy: size of the target in texels, zw: 1 / size.
    target_size: vec4<f32>,
    // xy: size of a texel of the motion grid in fractions of the picture, z: its level (0 finest).
    grid: vec4<f32>,
    // The numbers of the pass.
    a: vec4<f32>,
    b: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var smooth_sampler: sampler;
@group(0) @binding(2) var t0: texture_2d<f32>;
@group(0) @binding(3) var t1: texture_2d<f32>;
@group(0) @binding(4) var t2: texture_2d<f32>;
@group(0) @binding(5) var t3: texture_2d<f32>;
@group(0) @binding(6) var t4: texture_2d<f32>;
@group(0) @binding(7) var t5: texture_2d<f32>;
@group(0) @binding(8) var t6: texture_2d<f32>;
@group(0) @binding(9) var t7: texture_2d<f32>;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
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

fn tap(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(t, smooth_sampler, uv, 0.0);
}

// How far `uv` lies outside the picture.
fn outside(uv: vec2<f32>) -> f32 {
    let d = max(max(-uv, uv - vec2<f32>(1.0)), vec2<f32>(0.0));
    return d.x + d.y;
}

// ---- Luma pyramid ----

// t0: a picture. Its luma on the motion grid, 4x4 taps per texel.
@fragment
fn fs_luma(in: VertexOut) -> @location(0) vec4<f32> {
    var sum = 0.0;
    for (var y = 0; y < 4; y = y + 1) {
        for (var x = 0; x < 4; x = x + 1) {
            let offset = (vec2<f32>(f32(x), f32(y)) - 1.5) * 0.25 * params.target_size.zw;
            sum = sum + dot(tap(t0, in.uv + offset).rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        }
    }
    return vec4<f32>(sum / 16.0, 0.0, 0.0, 1.0);
}

// t0: the level below. Half its size, a little softened.
@fragment
fn fs_half(in: VertexOut) -> @location(0) vec4<f32> {
    let d = params.target_size.zw * 0.375;
    let sum = tap(t0, in.uv + vec2<f32>(-d.x, -d.y)) + tap(t0, in.uv + vec2<f32>(d.x, -d.y))
        + tap(t0, in.uv + vec2<f32>(-d.x, d.y)) + tap(t0, in.uv + vec2<f32>(d.x, d.y));
    return sum * 0.25;
}

// t0: luma. Luma and its slope.
@fragment
fn fs_grad(in: VertexOut) -> @location(0) vec4<f32> {
    let d = params.target_size.zw;
    let dx = tap(t0, in.uv + vec2<f32>(d.x, 0.0)).x - tap(t0, in.uv - vec2<f32>(d.x, 0.0)).x;
    let dy = tap(t0, in.uv + vec2<f32>(0.0, d.y)).x - tap(t0, in.uv - vec2<f32>(0.0, d.y)).x;
    return vec4<f32>(tap(t0, in.uv).x, 0.5 * dx, 0.5 * dy, 1.0);
}

// ---- Motion ----

// How badly the patch of `from` at `uv` fits `to` moved by `flow`. Half of an even change of
// brightness is forgiven.
fn misfit(
    from_grad: texture_2d<f32>,
    to_grad: texture_2d<f32>,
    uv: vec2<f32>,
    flow: vec2<f32>,
) -> f32 {
    let texel = params.grid.xy;
    var sum = 0.0;
    var squares = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let at = uv + vec2<f32>(f32(x), f32(y)) * 1.5 * texel;
            let d = tap(from_grad, at).x - tap(to_grad, at + flow).x;
            sum = sum + d;
            squares = squares + d * d;
        }
    }
    let away = outside(uv + flow);
    return squares / 9.0 - 0.5 * (sum / 9.0) * (sum / 9.0) + away * 0.05;
}

fn search(
    from_grad: texture_2d<f32>,
    to_grad: texture_2d<f32>,
    uv: vec2<f32>,
) -> vec2<f32> {
    var best = vec2<f32>(0.0);
    var least = misfit(from_grad, to_grad, uv, best);
    for (var y = -4; y <= 4; y = y + 1) {
        for (var x = -4; x <= 4; x = x + 1) {
            let step = vec2<f32>(f32(x), f32(y));
            let flow = step * params.grid.xy;
            let cost = misfit(from_grad, to_grad, uv, flow) + 2e-5 * dot(step, step);
            if cost < least {
                least = cost;
                best = flow;
            }
        }
    }
    return best;
}

// t0, t1: grads of A and B at the coarsest level. The first guess, from a full search.
@fragment
fn fs_search(in: VertexOut) -> @location(0) vec4<f32> {
    return vec4<f32>(search(t0, t1, in.uv), search(t1, t0, in.uv));
}

// The share of a candidate with `cost` where the best one has `least`: 1 for the best, falling to
// nothing for those that are worse by more than `floor` and `part` of it. Picking the best alone
// would let the rounding of a GPU, or a little noise, decide between two that are as good.
fn close(cost: vec2<f32>, least: vec2<f32>, floor: f32, part: f32) -> vec2<f32> {
    return exp((least - cost) / (floor + part * max(least, vec2<f32>(0.0))));
}

// t0, t1: grads. t2: the motion of the next coarser level. The best of its motions around here.
@fragment
fn fs_match(in: VertexOut) -> @location(0) vec4<f32> {
    var offsets = array<vec2<f32>, 5>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(-6.0, 0.0),
        vec2<f32>(6.0, 0.0),
        vec2<f32>(0.0, -6.0),
        vec2<f32>(0.0, 6.0),
    );
    var flows: array<vec4<f32>, 7>;
    var costs: array<vec2<f32>, 7>;
    // The one here, those around, none, and the one found for the way back.
    flows[0] = tap(t2, in.uv);
    for (var i = 1; i < 5; i = i + 1) {
        flows[i] = tap(t2, in.uv + offsets[i] * params.grid.xy);
    }
    flows[5] = vec4<f32>(0.0);
    flows[6] = -flows[0].zwxy;
    var least = vec2<f32>(1e9);
    for (var i = 0; i < 7; i = i + 1) {
        costs[i] = vec2<f32>(misfit(t0, t1, in.uv, flows[i].xy), misfit(t1, t0, in.uv, flows[i].zw));
        if i == 0 {
            // Another motion has to fit clearly better.
            costs[i] = costs[i] * 0.9 - 1e-5;
        }
        least = min(least, costs[i]);
    }
    var best = vec4<f32>(0.0);
    var shares = vec2<f32>(0.0);
    for (var i = 0; i < 7; i = i + 1) {
        let share = close(costs[i], least, 1e-5, 0.3);
        best = best + flows[i] * share.xxyy;
        shares = shares + share;
    }
    return best / shares.xxyy;
}

// One step towards the motion that makes the 5x5 window around `uv` fit (Lucas-Kanade). Texels
// that look unlike the centre or fit badly count less, so the window does not mix two objects.
fn refine(
    from_grad: texture_2d<f32>,
    to_grad: texture_2d<f32>,
    uv: vec2<f32>,
    flow: vec2<f32>,
) -> vec2<f32> {
    let texel = params.grid.xy;
    let centre = tap(from_grad, uv).x;
    // xx, xy, yy of the slopes; the products with the difference.
    var h = vec3<f32>(0.0);
    var r = vec2<f32>(0.0);
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            let at = uv + vec2<f32>(f32(x), f32(y)) * texel;
            let here = tap(from_grad, at).xyz;
            let there = tap(to_grad, at + flow).xyz;
            let slope = 0.5 * (here.yz + there.yz);
            let d = here.x - there.x;
            let unlike = (here.x - centre) * 8.0;
            let w = 1.0 / (1.0 + unlike * unlike) / (1.0 + d * d * 25.0);
            h = h + w * vec3<f32>(slope.x * slope.x, slope.x * slope.y, slope.y * slope.y);
            r = r + w * slope * d;
        }
    }
    h = h + vec3<f32>(params.a.x, 0.0, params.a.x);
    let det = h.x * h.z - h.y * h.y;
    let step = vec2<f32>(h.z * r.x - h.y * r.y, h.x * r.y - h.y * r.x) / max(det, 1e-12);
    return flow + clamp(step, vec2<f32>(-1.0), vec2<f32>(1.0)) * texel;
}

// t0, t1: grads. t2: the motion so far.
@fragment
fn fs_refine(in: VertexOut) -> @location(0) vec4<f32> {
    let flow = tap(t2, in.uv);
    return vec4<f32>(refine(t0, t1, in.uv, flow.xy), refine(t1, t0, in.uv, flow.zw));
}

// t0, t1: grads. t2: the motion. The motion around here that is closest to all the others
// (a soft vector median, which drops outliers and keeps edges), averaged with those like it.
// Motions of places that look like this one count more. a.x: distance of the places in texels.
@fragment
fn fs_smooth(in: VertexOut) -> @location(0) vec4<f32> {
    var flows: array<vec4<f32>, 9>;
    var weights: array<vec2<f32>, 9>;
    let centre = vec2<f32>(tap(t0, in.uv).x, tap(t1, in.uv).x);
    for (var i = 0; i < 9; i = i + 1) {
        let offset = vec2<f32>(f32(i % 3) - 1.0, f32(i / 3) - 1.0) * params.a.x * params.grid.xy;
        let at = in.uv + offset;
        flows[i] = tap(t2, at);
        let unlike = (vec2<f32>(tap(t0, at).x, tap(t1, at).x) - centre) * 12.0;
        weights[i] = 1.0 / (1.0 + unlike * unlike);
    }
    let to_texels = vec4<f32>(1.0 / params.grid.xy, 1.0 / params.grid.xy);
    var sums: array<vec2<f32>, 9>;
    var least = vec2<f32>(1e9);
    for (var i = 0; i < 9; i = i + 1) {
        var sum = vec2<f32>(0.0);
        for (var k = 0; k < 9; k = k + 1) {
            let d = (flows[i] - flows[k]) * to_texels;
            sum = sum + weights[k] * vec2<f32>(length(d.xy), length(d.zw));
        }
        sums[i] = sum;
        least = min(least, sum);
    }
    var best = vec4<f32>(0.0);
    var shares = vec2<f32>(0.0);
    for (var i = 0; i < 9; i = i + 1) {
        let share = close(sums[i], least, 0.05, 0.3);
        best = best + flows[i] * share.xxyy;
        shares = shares + share;
    }
    best = best / shares.xxyy;
    var mean = vec4<f32>(0.0);
    var total = vec2<f32>(0.0);
    for (var i = 0; i < 9; i = i + 1) {
        let d = (flows[i] - best) * to_texels;
        let w = weights[i] / (1.0 + 4.0 * vec2<f32>(dot(d.xy, d.xy), dot(d.zw, d.zw)));
        mean = mean + flows[i] * w.xxyy;
        total = total + w;
    }
    return mean / total.xxyy;
}

// t0, t1: grads. t2: the motion. One texel. x: the part of the picture whose motion is not found
// again on the way back or does not fit, near 1 at a cut.
@fragment
fn fs_trust(in: VertexOut) -> @location(0) vec4<f32> {
    var lost = 0.0;
    for (var y = 0; y < 18; y = y + 1) {
        for (var x = 0; x < 32; x = x + 1) {
            let uv = (vec2<f32>(f32(x), f32(y)) + 0.5) / vec2<f32>(32.0, 18.0);
            let there = tap(t2, uv).xy;
            let back = tap(t2, uv + there).zw;
            let gap = length((there + back) / params.grid.xy);
            let d = abs(tap(t0, uv).x - tap(t1, uv + there).x);
            if gap > 3.0 || d > 0.1 {
                lost = lost + 1.0;
            }
        }
    }
    return vec4<f32>(lost / (32.0 * 18.0), 0.0, 0.0, 1.0);
}

// ---- Pictures in between ----

struct Guess {
    // The place in A and in B of what shows here.
    a: vec2<f32>,
    b: vec2<f32>,
    // The motion from A to B.
    flow: vec2<f32>,
    // How likely it is wrong.
    cost: f32,
    // 0: seen in both frames .. 1: hidden in the other one.
    hidden: f32,
};

// What moves through `uv` at `phase`, followed from A (`from_a`) or from B.
fn guess(uv: vec2<f32>, phase: f32, from_a: bool, a: texture_2d<f32>, b: texture_2d<f32>, motion: texture_2d<f32>) -> Guess {
    let part = select(1.0 - phase, phase, from_a);
    var at = uv;
    var flow = vec2<f32>(0.0);
    // The place whose motion leads here, by fixed-point steps.
    for (var i = 0; i < 4; i = i + 1) {
        let both = tap(motion, at);
        flow = select(both.zw, both.xy, from_a);
        at = uv - part * flow;
    }
    // At the edge of a thing the steps can go back and forth between two motions.
    let settled = tap(motion, at);
    flow = 0.5 * (flow + select(settled.zw, settled.xy, from_a));
    at = uv - part * flow;
    let both = tap(motion, at);
    flow = select(both.zw, both.xy, from_a);
    let miss = length((at + part * flow - uv) / params.grid.xy);
    let other = at + flow;
    let back = tap(motion, other);
    let gap = length((flow + select(back.xy, back.zw, from_a)) / params.grid.xy);
    var out: Guess;
    out.a = select(other, at, from_a);
    out.b = select(at, other, from_a);
    out.flow = select(-flow, flow, from_a);
    var d = 0.0;
    // Four places around, so the choice does not flicker from texel to texel.
    for (var i = 0; i < 4; i = i + 1) {
        let o = (vec2<f32>(f32(i % 2), f32(i / 2)) * 2.0 - 1.0) * params.grid.xy;
        d = d + abs(tap(a, out.a + o).x - tap(b, out.b + o).x) * 0.25;
    }
    let away = outside(other) * 200.0;
    // Large motion may differ more on the way back.
    let allowed = 1.5 + 0.2 * length(flow / params.grid.xy);
    out.hidden = clamp((gap - allowed) / allowed + away, 0.0, 1.0);
    out.cost = min(d * 10.0, 1.0) * (1.0 - out.hidden) + out.hidden * 0.5 + min(max(miss - 0.5, 0.0) * 0.5, 2.0);
    return out;
}

// t0, t1: pictures A and B. t2, t3: their grads. t4: the motion. t5: `fs_trust`.
// a.x: phase, 0 (A) ..= 1 (B).
@fragment
fn fs_between(in: VertexOut) -> @location(0) vec4<f32> {
    let phase = params.a.x;
    let lost = textureLoad(t5, vec2<i32>(0, 0), 0).x;
    if lost > CUT {
        // Two different shots: no picture lies between them.
        if phase < 0.5 {
            return tap(t0, in.uv);
        }
        return tap(t1, in.uv);
    }
    let from_a = guess(in.uv, phase, true, t2, t3, t4);
    let from_b = guess(in.uv, phase, false, t2, t3, t4);
    // What is hidden in the other frame is taken from its own.
    let share_a = mix(phase, 0.0, from_a.hidden);
    let share_b = mix(phase, 1.0, from_b.hidden);
    let colour_a = mix(tap(t0, from_a.a), tap(t1, from_a.b), share_a);
    let colour_b = mix(tap(t0, from_b.a), tap(t1, from_b.b), share_b);
    let weight_a = exp(-SURE * from_a.cost) * (1.0 - phase + 0.02);
    let weight_b = exp(-SURE * from_b.cost) * (phase + 0.02);
    // Without a believable motion the two frames are mixed, sooner where much of the picture has
    // none: ghosts are easier on the eye than torn pieces.
    let weight_mix = mix(1e-4, 2e-3, smoothstep(0.03, 0.15, lost));
    let mixed = mix(tap(t0, in.uv), tap(t1, in.uv), phase);
    return (colour_a * weight_a + colour_b * weight_b + mixed * weight_mix)
        / (weight_a + weight_b + weight_mix);
}

const CUT: f32 = 0.6;
// How steeply the weight of a guess falls with its cost.
const SURE: f32 = 8.0;

// t0..t4: pictures. a, b.x: their weights.
@fragment
fn fs_mean(in: VertexOut) -> @location(0) vec4<f32> {
    return tap(t0, in.uv) * params.a.x + tap(t1, in.uv) * params.a.y + tap(t2, in.uv) * params.a.z
        + tap(t3, in.uv) * params.a.w + tap(t4, in.uv) * params.b.x;
}

// ---- Motion blur ----

// t0, t1: grads. t2: the motion. t3: `fs_trust`. a.x: phase, a.y: exposure in frame gaps,
// a.z: longest distance as a fraction of the picture's width. xy: how far what shows here moves
// while the shutter is open.
@fragment
fn fs_velocity(in: VertexOut) -> @location(0) vec4<f32> {
    if textureLoad(t3, vec2<i32>(0, 0), 0).x > CUT {
        return vec4<f32>(0.0);
    }
    let from_a = guess(in.uv, params.a.x, true, t0, t1, t2);
    let from_b = guess(in.uv, params.a.x, false, t0, t1, t2);
    let flow = mix(from_b.flow, from_a.flow, 1.0 / (1.0 + exp(SURE * (from_a.cost - from_b.cost))));
    let velocity = flow * params.a.y;
    // Lengths count in widths.
    let distance = length(velocity * vec2<f32>(1.0, params.grid.x / params.grid.y));
    return vec4<f32>(velocity * min(1.0, params.a.z / max(distance, 1e-6)), 0.0, 1.0);
}

// xy: `v` times its weight, z: the weight, which grows steeply with the length in texels.
fn by_length(v: vec2<f32>) -> vec3<f32> {
    let texels = v / params.grid.xy;
    let weight = pow(dot(texels, texels) + 1e-4, 4.0);
    return vec3<f32>(v, 1.0) * weight;
}

// t0: velocity. The longest in each tile, 8x8 taps: a mean in which long ones count far more, so
// that a stray texel does not decide for the tile.
@fragment
fn fs_tile(in: VertexOut) -> @location(0) vec4<f32> {
    var sum = vec3<f32>(0.0);
    for (var y = 0; y < 8; y = y + 1) {
        for (var x = 0; x < 8; x = x + 1) {
            let offset = (vec2<f32>(f32(x), f32(y)) - 3.5) / 8.0 * params.target_size.zw;
            sum = sum + by_length(tap(t0, in.uv + offset).xy);
        }
    }
    return vec4<f32>(sum.xy / sum.z, 0.0, 1.0);
}

// t0: tiles. The longest in the tiles around.
@fragment
fn fs_around(in: VertexOut) -> @location(0) vec4<f32> {
    var sum = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let offset = vec2<f32>(f32(x), f32(y)) * params.target_size.zw;
            sum = sum + by_length(tap(t0, in.uv + offset).xy);
        }
    }
    return vec4<f32>(sum.xy / sum.z, 0.0, 1.0);
}

// t0: the picture. t1: velocity. t2: `fs_around`. Gathers along the longest motion near by what
// passes here while the shutter is open: things that move over this place, and what is behind
// when the thing here moves away (after McGuire et al., "A Reconstruction Filter for Plausible
// Motion Blur", without depth).
@fragment
fn fs_blur(in: VertexOut) -> @location(0) vec4<f32> {
    let size = params.target_size.xy;
    let path = tap(t2, in.uv).xy;
    let texels = length(path * size);
    let own = tap(t0, in.uv);
    if texels < 1.0 {
        return own;
    }
    let mine = length(tap(t1, in.uv).xy * size) * 0.5;
    // A fixed number: one more tap at some length would show as a jump.
    let taps = 24;
    var sum = own;
    for (var i = -taps; i <= taps; i = i + 1) {
        if i == 0 {
            continue;
        }
        let part = f32(i) / f32(taps) * 0.5;
        let at = in.uv + path * part;
        let distance = abs(part) * texels;
        let theirs = length(tap(t1, at).xy * size) * 0.5;
        let passes = max(clamp(mine - distance + 1.0, 0.0, 1.0),
            clamp(theirs - distance + 1.0, 0.0, 1.0));
        // For the rest of the time what is here shows.
        sum = sum + mix(own, tap(t0, at), passes);
    }
    return sum / f32(2 * taps + 1);
}

// ---- Noise reduction ----

// t0: a picture. A soft copy to compare places by, with most of the noise gone.
@fragment
fn fs_guide(in: VertexOut) -> @location(0) vec4<f32> {
    let d = params.target_size.zw * 0.75;
    let sum = tap(t0, in.uv + vec2<f32>(-d.x, -d.y)) + tap(t0, in.uv + vec2<f32>(d.x, -d.y))
        + tap(t0, in.uv + vec2<f32>(-d.x, d.y)) + tap(t0, in.uv + vec2<f32>(d.x, d.y));
    return sum * 0.2 + tap(t0, in.uv) * 0.2;
}

fn likeness(guide: texture_2d<f32>, at: vec2<f32>, like_this: vec3<f32>) -> f32 {
    let d = tap(guide, at).rgb - like_this;
    // Alike is alike: only differences above the noise that is left count.
    return exp(-dot(d, d) * params.a.x);
}

// t0: the picture. t1, t2: the frames before and after it (a.y, a.z: 1 when there is one).
// t3..t5: their guides. t6: the motion from the one before to this one, t7: from this one to the
// one after. a.x: 1 / (the difference that still counts as noise)^2.
@fragment
fn fs_denoise(in: VertexOut) -> @location(0) vec4<f32> {
    let texel = params.target_size.zw;
    let here = tap(t3, in.uv).rgb;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            let at = in.uv + vec2<f32>(f32(x), f32(y)) * texel;
            let weight = likeness(t3, at, here);
            sum = sum + tap(t0, at) * weight;
            total = total + weight;
        }
    }
    let before = in.uv + tap(t6, in.uv).zw;
    let after = in.uv + tap(t7, in.uv).xy;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let offset = vec2<f32>(f32(x), f32(y)) * texel;
            if params.a.y > 0.0 {
                let weight = likeness(t4, before + offset, here);
                sum = sum + tap(t1, before + offset) * weight;
                total = total + weight;
            }
            if params.a.z > 0.0 {
                let weight = likeness(t5, after + offset, here);
                sum = sum + tap(t2, after + offset) * weight;
                total = total + weight;
            }
        }
    }
    return sum / total;
}
