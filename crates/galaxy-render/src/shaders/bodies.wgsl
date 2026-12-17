// Instanced procedural spheres: artist stars, album planets and track moons.
// One unit-sphere mesh, one draw call, three shading families (planet, moon, star).

struct BodyIn {
    // unit-sphere mesh
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // per-instance data
    @location(2) center: vec3<f32>,
    @location(3) radius: f32,
    @location(4) color: vec3<f32>,
    @location(5) emission: f32,
    @location(6) seed: f32,
    @location(7) style: f32,
    @location(8) brightness: f32,
    @location(9) pad: f32,
};

struct BodyOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) local: vec3<f32>,
    @location(3) color: vec3<f32>,
    @location(4) params: vec4<f32>, // emission, seed, style, brightness
};

@vertex
fn vs_main(in: BodyIn) -> BodyOut {
    let world = in.center + in.position * in.radius;
    var out: BodyOut;
    out.pos = u.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.normal = in.normal;
    out.local = in.position;
    out.color = in.color;
    out.params = vec4<f32>(in.emission, in.seed, in.style, in.brightness);
    return out;
}

@fragment
fn fs_main(in: BodyOut) -> @location(0) vec4<f32> {
    let emission = in.params.x;
    let seed = in.params.y;
    let style = in.params.z;
    let brightness = in.params.w;

    let n = normalize(in.normal);
    let view_dir = normalize(u.cam_pos.xyz - in.world);
    let t = u.timing.z;
    let bass = u.audio_a.x * u.audio_b.z;

    // Rotate the procedural surface slowly around the local Y axis.
    let spin = t * (0.018 + 0.05 * fract(seed * 3.71 + 0.13));
    let cs = cos(spin);
    let sn = sin(spin);
    let lp = vec3<f32>(in.local.x * cs - in.local.z * sn, in.local.y, in.local.x * sn + in.local.z * cs);
    let sp = lp * (1.65 + seed * 1.35) + vec3<f32>(seed * 31.0, seed * 17.0, seed * 7.0);
    let lat = lp.y;

    let n1 = fbm3(sp);
    let n2 = fbm3(sp * 2.15 + vec3<f32>(4.2, 1.7, 9.1));

    var albedo = in.color;
    var emis = vec3<f32>(0.0);
    var atmo = 0.35;

    if (style > 1.5) {
        // ---- Artist star ----
        let cells = fbm3(sp * 2.2 + vec3<f32>(0.0, t * 0.10, 0.0));
        let fine_cells = fbm3(sp * 5.1 + vec3<f32>(4.0, -t * 0.06, 2.0));
        let surface = (0.46 + 0.58 * cells + 0.28 * fine_cells);
        let hot = mix(in.color, vec3<f32>(1.0, 0.93, 0.82), 0.22) * surface;
        emis = hot * (0.62 + 0.30 * emission) * (0.95 + 0.10 * emit_pulse());
        albedo = vec3<f32>(0.0);
        atmo = 0.0;
    } else if (style > 0.5) {
        // ---- Moon: rocky or icy ----
        let grain = fbm3(sp * 3.0);
        let fine = noise3(lp * 9.0 + vec3<f32>(seed * 41.0));
        let crater = smoothstep(0.56, 0.86, noise3(lp * 13.0 + vec3<f32>(seed * 3.0)));
        albedo = in.color * (0.55 + 0.52 * grain) * (0.82 + 0.34 * fine);
        albedo *= 1.0 - 0.30 * crater;
        atmo = 0.09;
    } else {
        // ---- Album planet: several style families chosen by seed ----
        let variant = fract(seed * 5.73 + 0.21);
        if (variant < 0.34) {
            // Gas giant: banded, swirling, bright belts
            let bands = smoothstep(0.22, 0.78, 0.5 + 0.5 * sin(lat * (8.5 + 11.0 * fract(seed * 11.0)) + n1 * 5.2));
            var base = mix(in.color * 0.44, in.color * 1.28 + vec3<f32>(0.07, 0.05, 0.03), bands);
            base = mix(base, vec3<f32>(1.0, 0.92, 0.82), 0.27 * smoothstep(0.58, 0.9, n2));
            albedo = base;
            atmo = 0.68;
        } else if (variant < 0.62) {
            // Ocean world: deep seas, warm land, polar ice and cloud bands
            let land = smoothstep(0.48, 0.57, n1 * 0.8 + n2 * 0.28);
            let ice = smoothstep(0.70, 0.93, abs(lat) + 0.09 * n2);
            let clouds = smoothstep(0.56, 0.78, fbm3(sp * 1.85 + vec3<f32>(t * 0.012, 0.0, 2.0)));
            let sea = in.color * 0.30 + vec3<f32>(0.008, 0.026, 0.072);
            let ground = mix(in.color * 0.98, vec3<f32>(0.93, 0.84, 0.64), 0.34);
            albedo = mix(sea, ground, land);
            albedo = mix(albedo, vec3<f32>(1.0, 0.98, 0.95), clamp(ice * 0.78 + clouds * 0.48, 0.0, 1.0));
            atmo = 0.62;
        } else if (variant < 0.83) {
            // Rocky or icy world: mottled highlands with bright polar caps
            let ice = smoothstep(0.72, 0.95, abs(lat) + 0.10 * n2);
            albedo = in.color * (0.50 + 0.66 * n1) * (0.80 + 0.38 * n2);
            albedo = mix(albedo, vec3<f32>(0.86, 0.94, 1.0), ice * 0.55);
            atmo = 0.26;
        } else {
            // Molten / exotic world: dark crust with glowing veins
            let veins = 1.0 - smoothstep(0.02, 0.15, abs(noise3(sp * 3.1 + vec3<f32>(3.0)) - 0.5));
            albedo = in.color * (0.33 + 0.34 * n1);
            emis = mix(in.color, vec3<f32>(1.0, 0.52, 0.20), 0.55) * veins * (1.25 + 0.6 * bass);
            atmo = 0.45;
        }
    }

    // Stylised lighting: a warm key light from the upper-left-front plus a cool
    // fresnel rim tinted by the active palette.
    let light_dir = normalize(vec3<f32>(-0.42, 0.58, 0.70));
    let wrap = clamp(dot(n, light_dir) * 0.62 + 0.38, 0.0, 1.0);
    let key = mix(vec3<f32>(0.085, 0.11, 0.20), vec3<f32>(1.12, 1.02, 0.90), wrap);
    let ndv = clamp(dot(n, view_dir), 0.0, 1.0);
    let fresnel = pow(1.0 - ndv, 2.7);
    let lit = albedo * key * (0.62 + 0.45 * brightness);
    let rim_col = mix(in.color * 1.45 + vec3<f32>(0.08, 0.12, 0.26), u.ion.rgb, 0.32);
    let rim = rim_col * fresnel * atmo * (0.80 + 0.30 * bass);
    var out_col = lit + emis + rim;

    // A faint warm limb on the lit side makes spheres feel volumetric.
    let limb = pow(1.0 - ndv, 3.5) * wrap * 0.16;
    out_col += vec3<f32>(1.0, 0.86, 0.68) * limb * (1.0 - step(1.5, style));
    return vec4<f32>(max(out_col, vec3<f32>(0.0)), 1.0);
}

fn emit_pulse() -> f32 {
    return u.audio_a.w * u.audio_b.z + 0.35 * u.audio_a.x * u.audio_b.z;
}
