// Instanced planetary rings: an annulus built from 72 radial quads, tilted
// around X, with fine procedural banding and gaps. Additive, depth-tested.

struct RingIn {
    @location(0) center: vec3<f32>,
    @location(1) inner: f32,
    @location(2) outer: f32,
    @location(3) tilt: f32,
    @location(4) color: vec3<f32>,
    @location(5) opacity: f32,
    @location(6) seed: f32,
    @location(7) pad: f32,
};

struct RingOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) radial: f32,
    @location(1) color: vec3<f32>,
    @location(2) opacity: f32,
    @location(3) seed: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, ring: RingIn) -> RingOut {
    var rc = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0)
    );
    let quad = vi / 6u;
    let c = rc[vi % 6u];
    let segments = 72.0;
    let angle = (f32(quad) + c.y) / segments * TAU;
    let rr = mix(ring.inner, ring.outer, c.x);
    var local = vec3<f32>(cos(angle) * rr, 0.0, sin(angle) * rr);
    let ct = cos(ring.tilt);
    let st = sin(ring.tilt);
    local = vec3<f32>(local.x, local.y * ct - local.z * st, local.y * st + local.z * ct);
    let world = ring.center + local;

    var out: RingOut;
    out.pos = u.view_proj * vec4<f32>(world, 1.0);
    out.radial = c.x;
    out.color = ring.color;
    out.opacity = ring.opacity;
    out.seed = ring.seed;
    return out;
}

@fragment
fn fs_main(in: RingOut) -> @location(0) vec4<f32> {
    let t = in.radial;
    let s = in.seed;
    let bands = 0.55 + 0.45 * sin(t * 34.0 + s * 38.0) * sin(t * 11.0 + s * 17.0);
    let gap_pos = 0.42 + 0.12 * fract(s * 3.3);
    let gap = mix(0.28, 1.0, smoothstep(0.025, 0.075, abs(t - gap_pos)));
    let edge = smoothstep(0.0, 0.14, t) * (1.0 - smoothstep(0.86, 1.0, t));
    let alpha = in.opacity * edge * (0.50 + 0.50 * bands) * gap;
    let lit = in.color * (0.82 + 0.48 * bands) + vec3<f32>(0.07, 0.06, 0.05);
    return vec4<f32>(lit * alpha, alpha);
}
