// Shared uniform block and small math helpers for every universe shader.

struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_fwd: vec4<f32>,
    // xy = target pixels, z = time (seconds), w = focal length in pixels
    resolution: vec4<f32>,
    // x = aspect, y = frame index, z/w reserved
    timing: vec4<f32>,
    // x = reactivity, y = glow, z = bloom strength, w = exposure
    param_a: vec4<f32>,
    // x = star density, y = nebula amount, z = film grain, w = orbit visibility
    param_b: vec4<f32>,
    // x = palette accent mix, y = selection strength, z/w reserved
    param_c: vec4<f32>,
    // bass, mid, treble, beat
    audio_a: vec4<f32>,
    // rms, onset, reactivity, reserved
    audio_b: vec4<f32>,
    accent: vec4<f32>,
    ion: vec4<f32>,
    violet: vec4<f32>,
    space_tint: vec4<f32>,
    // 32 spectrum bands packed four per vec4
    spectrum: array<vec4<f32>, 8>,
};

@group(0) @binding(0) var<uniform> u: Globals;

const PI: f32 = 3.14159265359;
const TAU: f32 = 6.28318530718;

struct FsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// Fullscreen triangle. uv is top-left based: (0,0) = top-left, (1,1) = bottom-right.
fn fs_vertex(vi: u32) -> FsOut {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var out: FsOut;
    out.pos = vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, 1.0 - y);
    return out;
}

fn hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn hash31(p: vec3<f32>) -> f32 {
    var p3 = fract(p * 0.1031);
    p3 += dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn noise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

// Four octaves of value noise, normalised to roughly 0..1 (mean 0.5).
fn fbm2(p0: vec2<f32>) -> f32 {
    var p = p0;
    var amp = 0.5;
    var sum = 0.0;
    for (var i = 0; i < 4; i = i + 1) {
        sum += amp * noise2(p);
        p = p * 2.03 + vec2<f32>(17.1, 9.2);
        amp *= 0.5;
    }
    return sum / 0.9375;
}

fn noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let w = f * f * (3.0 - 2.0 * f);
    let n000 = hash31(i);
    let n100 = hash31(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash31(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash31(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash31(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash31(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash31(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash31(i + vec3<f32>(1.0, 1.0, 1.0));
    let x00 = mix(n000, n100, w.x);
    let x10 = mix(n010, n110, w.x);
    let x01 = mix(n001, n101, w.x);
    let x11 = mix(n011, n111, w.x);
    let y0 = mix(x00, x10, w.y);
    let y1 = mix(x01, x11, w.y);
    return mix(y0, y1, w.z);
}

// Three octaves of 3D value noise, normalised to 0..1 (mean 0.5).
fn fbm3(p0: vec3<f32>) -> f32 {
    var p = p0;
    var amp = 0.5;
    var sum = 0.0;
    for (var i = 0; i < 3; i = i + 1) {
        sum += amp * noise3(p);
        p = p * 2.07 + vec3<f32>(13.7, 7.3, 5.1);
        amp *= 0.5;
    }
    return sum / 0.875;
}

fn rot2(p: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
}

fn band_at(i: u32) -> f32 {
    let c = u.spectrum[(i >> 2u) & 7u];
    let k = i & 3u;
    if (k == 0u) { return c.x; }
    if (k == 1u) { return c.y; }
    if (k == 2u) { return c.z; }
    return c.w;
}

fn aces_filmic(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + vec3<f32>(b))) / (x * (c * x + vec3<f32>(d)) + vec3<f32>(e)), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Cheap perceptual luma.
fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}
