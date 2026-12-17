// Instanced orbit ellipses. Each instance is a full circle in the plane
// spanned by axis_u and axis_v, drawn as 128 line-list segments generated from
// vertex_index. Selected orbits use short instrument-like dashes.

struct OrbitIn {
    @location(0) center: vec3<f32>,
    @location(1) radius: f32,
    @location(2) color: vec3<f32>,
    @location(3) alpha: f32,
    @location(4) axis_u: vec3<f32>,
    @location(5) dash: f32,
    @location(6) axis_v: vec3<f32>,
    @location(7) phase: f32,
};

struct OrbitOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) alpha: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, orbit: OrbitIn) -> OrbitOut {
    let segments = 128.0;
    let seg = f32(vi / 2u);
    let end = f32(vi & 1u);
    let a = (seg + end) / segments * TAU + orbit.phase;
    let world = orbit.center + (orbit.axis_u * cos(a) + orbit.axis_v * sin(a)) * orbit.radius;
    var out: OrbitOut;
    out.pos = u.view_proj * vec4<f32>(world, 1.0);
    var fade = 1.0;
    if (orbit.dash > 0.5) {
        let u = fract((seg + end) / segments * 24.0);
        fade = 0.25 + 0.75 * smoothstep(0.30, 0.48, u) * (1.0 - smoothstep(0.74, 0.92, u));
    }
    // Fade the back side of each orbit slightly so front/back read clearly.
    let depth = dot(world - u.cam_pos.xyz, u.cam_fwd.xyz);
    let near_fade = smoothstep(0.4, 2.4, depth);
    let pulse = 0.86 + 0.14 * sin(u.timing.z * 1.8 + orbit.phase * 3.0);
    out.color = orbit.color;
    out.alpha = orbit.alpha * fade * near_fade * pulse;
    return out;
}

@fragment
fn fs_main(in: OrbitOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color * in.alpha, in.alpha);
}
