// Post-processing: HDR bright extraction, separable gaussian blur, downsample
// and final composite (bloom, ACES tonemap, palette grade, vignette, grain).

@group(1) @binding(0) var tex0: texture_2d<f32>;
@group(1) @binding(1) var tex1: texture_2d<f32>;
@group(1) @binding(2) var tex2: texture_2d<f32>;
@group(1) @binding(3) var smp: sampler;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> FsOut {
    return fs_vertex(vi);
}

// ------------------------- bright extraction -------------------------

@fragment
fn fs_bright(in: FsOut) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(tex0));
    let px = 1.0 / dims;
    var c = textureSample(tex0, smp, in.uv + vec2<f32>(-0.5, -0.5) * px).rgb;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(0.5, -0.5) * px).rgb;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(-0.5, 0.5) * px).rgb;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(0.5, 0.5) * px).rgb;
    c *= 0.25;

    let lum = max(c.r, max(c.g, c.b));
    let threshold = 0.86;
    let soft_knee = 0.26;
    let soft = clamp((lum - threshold + soft_knee) / (2.0 * soft_knee), 0.0, 1.0);
    let contribution = max(lum - threshold, 0.0) + soft * soft * soft_knee * 0.35;
    let factor = contribution / max(lum, 0.0001);
    let bright = c * factor;
    // Soft limit fireflies so a single hot pixel does not dominate the bloom.
    let cap = 5.0;
    let mx = max(bright.r, max(bright.g, bright.b));
    let lim = min(1.0, cap / max(mx, 0.0001));
    return vec4<f32>(bright * lim, 1.0);
}

// ------------------------------ downsample ------------------------------

@fragment
fn fs_down(in: FsOut) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(tex0));
    let px = 1.0 / dims;
    var c = textureSample(tex0, smp, in.uv).rgb * 0.25;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(1.0, 1.0) * px).rgb * 0.125;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(-1.0, 1.0) * px).rgb * 0.125;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(1.0, -1.0) * px).rgb * 0.125;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(-1.0, -1.0) * px).rgb * 0.125;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(2.0, 0.0) * px).rgb * 0.0625;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(-2.0, 0.0) * px).rgb * 0.0625;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(0.0, 2.0) * px).rgb * 0.0625;
    c += textureSample(tex0, smp, in.uv + vec2<f32>(0.0, -2.0) * px).rgb * 0.0625;
    return vec4<f32>(c, 1.0);
}

// ------------------------------ gaussian blur ------------------------------

@fragment
fn fs_blur_h(in: FsOut) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(tex0));
    let px = 1.0 / dims;
    var sum = textureSample(tex0, smp, in.uv).rgb * 0.227027;
    let o1 = vec2<f32>(1.384615, 0.0) * px;
    let o2 = vec2<f32>(3.230769, 0.0) * px;
    sum += (textureSample(tex0, smp, in.uv + o1).rgb + textureSample(tex0, smp, in.uv - o1).rgb) * 0.316216;
    sum += (textureSample(tex0, smp, in.uv + o2).rgb + textureSample(tex0, smp, in.uv - o2).rgb) * 0.070270;
    return vec4<f32>(sum, 1.0);
}

@fragment
fn fs_blur_v(in: FsOut) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(tex0));
    let px = 1.0 / dims;
    var sum = textureSample(tex0, smp, in.uv).rgb * 0.227027;
    let o1 = vec2<f32>(0.0, 1.384615) * px;
    let o2 = vec2<f32>(0.0, 3.230769) * px;
    sum += (textureSample(tex0, smp, in.uv + o1).rgb + textureSample(tex0, smp, in.uv - o1).rgb) * 0.316216;
    sum += (textureSample(tex0, smp, in.uv + o2).rgb + textureSample(tex0, smp, in.uv - o2).rgb) * 0.070270;
    return vec4<f32>(sum, 1.0);
}

// ------------------------------- composite -------------------------------

@fragment
fn fs_composite(in: FsOut) -> @location(0) vec4<f32> {
    let scene = textureSample(tex0, smp, in.uv).rgb;
    let bloom_near = textureSample(tex1, smp, in.uv).rgb;
    let bloom_wide = textureSample(tex2, smp, in.uv).rgb;

    let bloom_strength = u.param_a.z;
    let glow = u.param_a.y;
    var col = scene + bloom_near * bloom_strength * 0.34 * glow + bloom_wide * bloom_strength * 0.44 * glow;

    // Exposure and ACES tone mapping.
    col *= u.param_a.w;
    col = aces_filmic(col * 1.04);

    // Subtle palette grade: lift luminance contrast a touch, tint shadows with
    // the active palette and warm the highlights very slightly.
    let l = luma(col);
    col = mix(vec3<f32>(l), col, 1.07);
    col += u.space_tint.rgb * 0.20 * (1.0 - smoothstep(0.0, 0.32, l));
    col += u.accent.rgb * 0.022 * smoothstep(0.45, 0.95, l);

    // Vignette keeps focus on the centre and the interface corners stay readable.
    let vuv = (in.uv - vec2<f32>(0.5, 0.48)) * vec2<f32>(1.08, 0.94);
    let v = length(vuv);
    let vignette = 1.0 - smoothstep(0.34, 0.86, v) * 0.46;
    col *= vignette;

    // Fine film grain scaled by luminance so deep space stays clean enough.
    let grain = hash21(in.uv * u.resolution.xy + vec2<f32>(u.timing.z * 61.0, u.timing.z * 17.0)) - 0.5;
    col += vec3<f32>(grain) * 0.020 * u.param_b.z * (0.45 + 0.55 * (1.0 - l));

    // Linear output; the target is Rgba8UnormSrgb and converts to sRGB on store.
    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
