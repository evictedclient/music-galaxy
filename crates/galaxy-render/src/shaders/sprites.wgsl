// Instanced additive billboards. One pipeline covers:
//   kind 0 = soft glow          kind 1 = nebula puff (fbm cloud)
//   kind 2 = selection ring     kind 3 = dust / twinkle particle
//   kind 4 = star flare (diffraction spikes)

struct SpriteIn {
    @location(0) center: vec3<f32>,
    @location(1) size: f32,
    @location(2) color: vec4<f32>,
    @location(3) kind: f32,
    @location(4) seed: f32,
    @location(5) aux: f32,
    @location(6) pad: f32,
};

struct SpriteOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) kind: f32,
    @location(3) seed: f32,
    @location(4) px: f32,
    @location(5) aux: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, s: SpriteIn) -> SpriteOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0)
    );
    let corner = corners[vi];

    var out: SpriteOut;
    out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    out.uv = vec2<f32>(0.0);
    out.color = vec4<f32>(0.0);
    out.kind = s.kind;
    out.seed = s.seed;
    out.px = 0.0;
    out.aux = s.aux;

    let clip = u.view_proj * vec4<f32>(s.center, 1.0);
    if (clip.w <= 0.03) {
        return out;
    }
    // Skip sprites far outside the viewport (generous margin so large puffs and
    // glows that still overlap the screen are kept).
    let inv_w = 1.0 / clip.w;
    let ndc = clip.xy * inv_w;
    if (abs(ndc.x) > 1.6 || abs(ndc.y) > 1.6) {
        return out;
    }

    var size_px = s.size * u.resolution.w * inv_w;
    let rs = max(0.7, u.resolution.y / 1080.0);
    // Clamp runaway sprites when the camera passes right next to a puff, and
    // keep dust as crisp sub-pixel/point sparkles up close instead of blobs.
    if (s.kind > 0.5 && s.kind < 1.5) {
        size_px = min(size_px, 560.0 * rs);
    }
    if (s.kind > 2.5 && s.kind < 3.5) {
        size_px = clamp(size_px, 1.15 * rs, 3.4 * rs);
    }
    if (s.kind > 1.5 && s.kind < 2.5) {
        size_px = max(size_px, 7.0);
    }

    out.pos = clip;
    out.pos.x += corner.x * size_px * 2.0 / u.resolution.x * clip.w;
    out.pos.y -= corner.y * size_px * 2.0 / u.resolution.y * clip.w;
    out.uv = corner;
    out.color = s.color;
    out.px = size_px;
    return out;
}

@fragment
fn fs_main(in: SpriteOut) -> @location(0) vec4<f32> {
    if (in.pos.x < 0.0) {
        discard;
    }
    let p = in.uv;
    let r = length(p);
    let c = in.color;
    let t = u.timing.z;
    let bass = u.audio_a.x * u.audio_b.z;
    let mid = u.audio_a.y * u.audio_b.z;
    let treble = u.audio_a.z * u.audio_b.z;
    let beat = u.audio_a.w * u.audio_b.z;
    var col = vec3<f32>(0.0);

    if (in.kind < 0.5) {
        // ---- Soft glow ----
        if (r > 1.0) {
            discard;
        }
        let edge = 1.0 - smoothstep(0.62, 1.0, r);
        let inner = exp(-r * r * 5.2);
        let halo = exp(-r * 3.4) * 0.18;
        col = c.rgb * c.a * (inner * 0.92 + halo) * edge;
    } else if (in.kind < 1.5) {
        // ---- Nebula puff ----
        if (r > 1.0) {
            discard;
        }
        let seed = in.seed;
        let ang = seed * 2.37 + t * 0.011;
        let scale = 1.25 + fract(seed * 0.317) * 0.65;
        let q = rot2(p, ang) * scale + vec2<f32>(seed * 1.7, seed * 0.9);
        let warp = vec2<f32>(noise2(q * 1.25 + vec2<f32>(1.7, 9.2)), noise2(q * 1.25 + vec2<f32>(8.3, 2.8))) - vec2<f32>(0.5);
        let q2 = q * 1.45 + warp * 1.35 + vec2<f32>(0.0, t * 0.008);
        let d = fbm2(q2);
        let detail = fbm2(q2 * 2.35 + vec2<f32>(4.0, -2.0));
        let cloud = smoothstep(0.37, 0.86, d);
        let falloff = pow(max(0.0, 1.0 - r * r), 1.7) * (1.0 - smoothstep(0.66, 1.0, r));
        let wisps = 0.66 + 0.44 * detail;
        let base = c.rgb * c.a * cloud * falloff * wisps;
        // A brighter ion-tinted heart gives the cloud depth without hard shapes.
        let heart = pow(clamp(cloud, 0.0, 1.0), 2.4) * falloff;
        let hot = mix(c.rgb, u.ion.rgb, 0.18) * 1.12;
        col = base * (0.78 + 0.46 * heart) + hot * heart * 0.10 * c.a;
        col *= 1.0 + 0.20 * bass + 0.08 * mid;
    } else if (in.kind < 2.5) {
        // ---- Selection ring with instrument ticks ----
        if (r > 1.06) {
            discard;
        }
        let ang = atan2(p.y, p.x);
        let main = 1.0 - smoothstep(0.0, 0.0085, abs(r - 0.86));
        let inner = (1.0 - smoothstep(0.0, 0.0045, abs(r - 0.812))) * 0.18;
        let outer = (1.0 - smoothstep(0.0, 0.004, abs(r - 0.918))) * 0.22;
        let tick_a = abs(fract(ang / TAU * 72.0 + 0.5) - 0.5) * 2.0;
        let ticks = step(0.86, r) * step(r, 0.878) * smoothstep(0.90, 0.97, tick_a);
        let big_a = abs(fract(ang / TAU * 12.0) - 0.5) * 2.0;
        let bigticks = step(0.86, r) * step(r, 0.896) * smoothstep(0.94, 0.985, big_a);
        let glow = (1.0 - smoothstep(0.0, 0.055, abs(r - 0.86))) * 0.07;
        let pulse = 0.86 + 0.14 * sin(t * 2.1 + in.seed * 5.0 + ang * 2.0);
        let a = (main + inner + outer + ticks * 0.34 + bigticks * 0.55 + glow) * c.a * pulse;
        let warm = mix(c.rgb, vec3<f32>(1.0, 0.95, 0.86), 0.22);
        col = warm * a;
    } else if (in.kind < 3.5) {
        // ---- Dust / twinkle particle ----
        if (r > 1.0) {
            discard;
        }
        let tw = 0.60 + 0.40 * sin(t * (0.7 + fract(in.seed * 0.71) * 2.6) + in.seed * 21.0);
        let f = exp(-r * r * 3.8);
        col = c.rgb * c.a * f * (0.52 + 0.48 * tw) * (0.95 + 0.42 * beat + 0.16 * treble);
    } else if (in.kind < 4.5) {
        // ---- Star flare: halo + four spikes + faint diagonals ----
        if (r > 1.08) {
            discard;
        }
        let halo = exp(-r * r * 8.5) * 0.86 + exp(-r * 4.2) * 0.17;
        let sx = exp(-abs(p.y) * 25.0) * exp(-abs(p.x) * 2.5) * (1.0 - smoothstep(0.40, 1.0, abs(p.x)));
        let sy = exp(-abs(p.x) * 25.0) * exp(-abs(p.y) * 2.5) * (1.0 - smoothstep(0.40, 1.0, abs(p.y)));
        let d1 = abs(p.x - p.y);
        let d2 = abs(p.x + p.y);
        let diag = (exp(-d1 * 30.0) * exp(-abs(p.x + p.y) * 0.5 - 3.2) + exp(-d2 * 30.0) * exp(-abs(p.x - p.y) * 0.5 - 3.2)) * 0.0;
        let fade = 1.0 - smoothstep(0.74, 1.0, r);
        let pulse = 1.0 + 0.22 * treble + 0.18 * beat;
        col = c.rgb * c.a * ((halo + (sx + sy) * 0.92 + diag) * fade * pulse);
    } else {
        discard;
    }

    if (any(col != col)) {
        discard;
    }
    return vec4<f32>(max(col, vec3<f32>(0.0)), 1.0);
}
