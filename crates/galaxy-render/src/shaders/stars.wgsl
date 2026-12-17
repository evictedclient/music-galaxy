// One instanced draw for the whole background star field (210k instances).
// Each instance is a camera-facing quad; LOD is handled in the vertex shader
// through the star-density uniform.

struct StarIn {
    @location(0) position: vec3<f32>,
    @location(1) magnitude: f32,
    @location(2) temperature: f32,
    @location(3) phase: f32,
    @location(4) tint: f32,
    @location(5) kind: f32,
};

struct StarOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) bright: f32,
    @location(3) kind: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, star: StarIn) -> StarOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0)
    );
    let corner = corners[vi];

    var out: StarOut;
    out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    out.uv = vec2<f32>(0.0);
    out.color = vec3<f32>(0.0);
    out.bright = 0.0;
    out.kind = 0.0;

    let density = clamp(u.param_b.x, 0.25, 1.5);
    let clip = u.view_proj * vec4<f32>(star.position, 1.0);
    if (clip.w <= 0.05) {
        return out;
    }

    // LOD by density: at low density only brighter stars survive.
    let cutoff = (1.0 - density / 1.5) * 0.58 * (0.45 + 0.55 * star.tint);
    if (star.magnitude < cutoff) {
        return out;
    }

    let t = u.timing.z;
    let treble = u.audio_a.z * u.audio_b.z;
    let twinkle = 0.80 + 0.20 * sin(t * (0.55 + 1.7 * star.tint) + star.phase)
        + treble * 0.16 * sin(t * 3.1 + star.phase * 2.0);

    let res_scale = max(0.65, u.resolution.y / 1080.0);
    let density_gain = 0.72 + 0.28 * clamp(density, 0.25, 1.0);
    let size_px = (1.12 + 2.05 * star.magnitude + 1.6 * star.kind) * res_scale * density_gain
        * (0.82 + 0.24 * twinkle);

    out.pos = clip;
    out.pos.x += corner.x * size_px * 2.0 / u.resolution.x * clip.w;
    out.pos.y -= corner.y * size_px * 2.0 / u.resolution.y * clip.w;
    out.uv = corner;

    let cool = vec3<f32>(0.64, 0.79, 1.0);
    let neutral = vec3<f32>(1.0, 0.96, 0.90);
    let warm = vec3<f32>(1.0, 0.68, 0.38);
    var col: vec3<f32>;
    if (star.temperature < 0.5) {
        col = mix(cool, neutral, star.temperature * 2.0);
    } else {
        col = mix(neutral, warm, (star.temperature - 0.5) * 2.0);
    }
    // A breath of the active palette keeps the sky tied to the instrument.
    col = mix(col, u.accent.rgb, 0.07 * star.tint);
    out.color = col;
    out.bright = (0.15 + 0.58 * star.magnitude + 0.08 * star.kind) * twinkle * density_gain;
    out.kind = star.kind;
    return out;
}

@fragment
fn fs_main(in: StarOut) -> @location(0) vec4<f32> {
    if (in.bright <= 0.001) {
        discard;
    }
    let r = length(in.uv);
    if (r > 1.0) {
        discard;
    }
    let core = exp(-r * r * 26.0);
    let halo = exp(-r * 4.5) * 0.20 * (1.0 - smoothstep(0.55, 1.0, r));
    var spikes = 0.0;
    if (in.kind > 0.5) {
        let px = in.uv.x;
        let py = in.uv.y;
        let sx = exp(-abs(py) * 26.0) * exp(-abs(px) * 3.1) * (1.0 - smoothstep(0.45, 1.0, abs(px)));
        let sy = exp(-abs(px) * 26.0) * exp(-abs(py) * 3.1) * (1.0 - smoothstep(0.45, 1.0, abs(py)));
        spikes = (sx + sy) * 0.62;
    }
    let brightness = core + halo + spikes;
    return vec4<f32>(in.color * brightness * in.bright * 1.65, 1.0);
}
