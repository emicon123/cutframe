// Blend pass (design `compositing.md` §1): one full-screen triangle that combines a layer drawn
// on its own (`layer`, premultiplied) with a copy of the canvas below it (`backdrop`,
// premultiplied) and writes the result over the whole canvas (no hardware blending). The
// separable blend functions of W3C Compositing Level 1 act on un-premultiplied colour:
// result = (1 - ab) Cs + (1 - as) Cb + as ab f(cb, cs), alpha = as + ab (1 - as).
// `add` is the clamped sum of the premultiplied colours, with the same alpha.
//
// `MODE` is the `BlendMode` index (`compositor::blend_index`), set per pipeline.

override MODE: u32 = 0u;

@group(0) @binding(0) var layer: texture_2d<f32>;
@group(0) @binding(1) var backdrop: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

fn burn(b: f32, s: f32) -> f32 {
    if b >= 1.0 {
        return 1.0;
    }
    if s <= 0.0 {
        return 0.0;
    }
    return 1.0 - min(1.0, (1.0 - b) / s);
}

fn dodge(b: f32, s: f32) -> f32 {
    if b <= 0.0 {
        return 0.0;
    }
    if s >= 1.0 {
        return 1.0;
    }
    return min(1.0, b / (1.0 - s));
}

fn hard_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        return b * 2.0 * s;
    }
    let t = 2.0 * s - 1.0;
    return b + t - b * t;
}

fn soft_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        return b - (1.0 - 2.0 * s) * b * (1.0 - b);
    }
    var d: f32;
    if b <= 0.25 {
        d = ((16.0 * b - 12.0) * b + 4.0) * b;
    } else {
        d = sqrt(b);
    }
    return b + (2.0 * s - 1.0) * (d - b);
}

fn channel(b: f32, s: f32) -> f32 {
    switch MODE {
        case 1u: { return min(b, s); }
        case 2u: { return b * s; }
        case 3u: { return burn(b, s); }
        case 4u: { return max(b, s); }
        case 5u: { return b + s - b * s; }
        case 6u: { return dodge(b, s); }
        case 8u: { return hard_light(s, b); }
        case 9u: { return soft_light(b, s); }
        case 10u: { return hard_light(b, s); }
        case 11u: { return abs(b - s); }
        case 12u: { return b + s - 2.0 * b * s; }
        default: { return s; }
    }
}

fn unpremultiply(c: vec4<f32>) -> vec3<f32> {
    if c.a <= 0.0 {
        return vec3<f32>(0.0);
    }
    return clamp(c.rgb / c.a, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(position.xy);
    let src = textureLoad(layer, pixel, 0);
    let dst = textureLoad(backdrop, pixel, 0);
    let alpha = src.a + dst.a * (1.0 - src.a);
    if MODE == 7u {
        return vec4<f32>(min(src.rgb + dst.rgb, vec3<f32>(1.0)), alpha);
    }
    let cs = unpremultiply(src);
    let cb = unpremultiply(dst);
    let f = vec3<f32>(channel(cb.r, cs.r), channel(cb.g, cs.g), channel(cb.b, cs.b));
    let rgb = (1.0 - dst.a) * src.rgb + (1.0 - src.a) * dst.rgb + src.a * dst.a * f;
    return vec4<f32>(rgb, alpha);
}
