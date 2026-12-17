// Constellation links: CPU-built line list, additive blend. The pulsing alpha
// gives the figure a quiet "breathing" quality without distracting motion.

struct LinkIn {
    @location(0) position: vec3<f32>,
    @location(1) alpha: f32,
    @location(2) color: vec3<f32>,
    @location(3) pad: f32,
};

struct LinkOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) alpha: f32,
};

@vertex
fn vs_main(in: LinkIn) -> LinkOut {
    var out: LinkOut;
    out.pos = u.view_proj * vec4<f32>(in.position, 1.0);
    out.color = in.color;
    out.alpha = in.alpha;
    return out;
}

@fragment
fn fs_main(in: LinkOut) -> @location(0) vec4<f32> {
    let t = u.timing.z;
    let pulse = 0.78 + 0.22 * sin(t * 1.7 + in.pos.x * 0.01);
    let a = in.alpha * pulse;
    return vec4<f32>(in.color * a, a);
}
