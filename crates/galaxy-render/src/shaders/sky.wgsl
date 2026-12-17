// Deep-space background: a dark navy gradient, a soft galactic band and
// palette-tinted fbm clouds that breathe slowly with the bass.

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> FsOut {
    return fs_vertex(vi);
}

@fragment
fn fs_main(in: FsOut) -> @location(0) vec4<f32> {
    let ndc = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);
    let far_clip = u.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let world = far_clip.xyz / far_clip.w;
    let dir = normalize(world - u.cam_pos.xyz);
    let t = u.timing.z;
    let bass = u.audio_a.x * u.audio_b.z;

    let deep = u.space_tint.rgb;
    let low = vec3<f32>(0.0012, 0.0017, 0.0060);
    let high = deep * 0.46 + vec3<f32>(0.0026, 0.0038, 0.0090);
    var col = mix(low, high, smoothstep(-0.85, 0.9, dir.y));

    // A tilted galactic band crossing the sky. In normalised device space the
    // camera looks roughly along -Z at start, so the band stays behind the map.
    let band_n = normalize(vec3<f32>(0.34, 0.80, -0.49));
    let bd = dot(dir, band_n);
    let band = exp(-bd * bd * 6.5);

    let q = dir * 2.55 + vec3<f32>(0.0, t * 0.0035, 0.0);
    let n1 = fbm3(q);
    let n2 = fbm3(q * 1.85 + vec3<f32>(11.0, -4.0, 6.0));
    let wisps = fbm3(q * 4.2 + vec3<f32>(-3.0, 5.0, 9.0));

    let cloud = smoothstep(0.46, 0.80, n1 * 0.64 + n2 * 0.54);
    let fine = smoothstep(0.50, 0.85, wisps);
    let band_mask = 0.22 + 0.78 * band;

    // Palette-driven colour. Violet and ion alternate across the cloud field.
    let palette_mix = smoothstep(0.30, 0.74, n2);
    var nebula = mix(u.violet.rgb, u.ion.rgb, palette_mix) * 0.42;
    nebula = mix(nebula, u.accent.rgb * 0.45, 0.10 + 0.10 * smoothstep(0.55, 0.85, n1));
    col += nebula * cloud * band_mask * (0.115 + 0.04 * fine) * (1.0 + 0.26 * bass);

    // Dark dust lanes carved out of the band.
    let lane = smoothstep(0.42, 0.72, fbm3(q * 2.9 + vec3<f32>(7.0, 2.0, -5.0)));
    col *= 1.0 - 0.26 * lane * band;

    // Soft glow toward the galactic plane and a faint ambient lift.
    let glow = pow(max(0.0, 1.0 - abs(bd) * 1.45), 5.0);
    col += (deep * 1.3 + u.violet.rgb * 0.08) * glow * 0.26 * (1.0 + 0.18 * u.audio_a.x);
    col += u.ion.rgb * 0.006 * (1.0 - band) * smoothstep(-0.2, 0.8, dir.y);

    // Dither to prevent 8-bit banding in the final target.
    let dither = (hash21(in.pos.xy + vec2<f32>(t * 37.0, t * 17.0)) - 0.5) / 300.0;
    col = max(col + vec3<f32>(dither), vec3<f32>(0.0));
    return vec4<f32>(col, 1.0);
}
