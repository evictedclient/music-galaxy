//! Procedural universe data for Music Galaxy.
//!
//! Everything in this crate is pure and deterministic: it never reads the clock,
//! never uses thread-local randomness and never performs I/O. The renderer turns
//! these compact CPU-side descriptions into GPU instances.
//!
//! * [`starfield`] builds the distant background sky (140k stars by default).
//! * [`galaxy_dust`] distributes star dust on two logarithmic spiral arms plus a
//!   central bulge inside every galaxy of a [`UniverseLayout`].
//! * [`galaxy_nebulae`] creates large colour-varied gas puffs for each galaxy.
//! * [`surface_params`] describes procedural planet/moon/star surfaces.
//! * [`planet_ring`] decides which album planets carry rings.

use std::f32::consts::{PI, TAU};

use galaxy_core::genres::hsv_to_rgb;
use galaxy_core::{hash01, str_seed, LayoutNode, NodeKind, Rng, UniverseLayout};
use glam::Vec3;

/// Number of background stars rendered by default (one instanced draw call).
pub const DEFAULT_STAR_COUNT: usize = 140_000;

/// Radius of the distant star sphere in world units. It is far outside the
/// music map (which spans a few hundred units) but inside the camera far plane.
pub const STAR_SPHERE_RADIUS: f32 = 2400.0;

/// Angular speed of the spiral arms per unit of radial progress, in radians.
/// Exposed so tests (and anyone tuning the shader) can unwind the arms.
pub const ARM_WIND: f32 = 5.0;

/// Number of large nebula puffs generated per galaxy.
pub const NEBULA_PUFFS_PER_GALAXY: usize = 9;

/// One distant field star. `magnitude` is brightness-like (`0` dim, `1` very
/// bright), `temperature` runs from blue-white (`0`) to warm orange (`1`),
/// `tint` is a small palette variation seed, `phase` is the twinkle offset in
/// radians and `kind` is `0` for field stars or `1` for a bright feature star.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackgroundStar {
    pub position: [f32; 3],
    pub magnitude: f32,
    pub temperature: f32,
    pub phase: f32,
    pub tint: f32,
    pub kind: f32,
}

/// A single star-dust particle. `size` is a world-space half-extent; `phase` is
/// a twinkle/drift offset in radians; `kind` is `0` for spiral-arm dust and `1`
/// for central-bulge dust.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DustParticle {
    pub position: [f32; 3],
    pub color: [f32; 3],
    pub size: f32,
    pub phase: f32,
    pub kind: f32,
}

/// A large soft nebula cloud puff. `size` is a half-extent in world units and
/// lies between `0.45` and `1.1` times the galaxy radius. `seed` is in
/// `[0, 1000)` and `kind` selects one of three shader shapes (`0`, `1`, `2`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NebulaPuff {
    pub position: [f32; 3],
    pub size: f32,
    pub color: [f32; 3],
    pub seed: f32,
    pub kind: f32,
}

/// Procedural surface archetype used by the planet/sphere shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceStyle {
    Rocky,
    GasGiant,
    Ocean,
    Ice,
    Molten,
    Banded,
    Star,
}

/// Parameters for the procedural sphere shader. Every numeric field is finite
/// and clamped to `[0, 1]`. `spin` is a positive relative rotation speed.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceParams {
    pub style: SurfaceStyle,
    pub bands: f32,
    pub contrast: f32,
    pub cloud_cover: f32,
    pub roughness: f32,
    pub spin: f32,
    pub atmosphere: f32,
    pub emissive: f32,
    pub seed: f32,
}

/// A ring system for an album planet. `inner_ratio` and `outer_ratio` are
/// multiples of the planet's body radius; `tilt` is the X-axis inclination in
/// radians; `opacity` is the target ring alpha.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanetRing {
    pub inner_ratio: f32,
    pub outer_ratio: f32,
    pub tilt: f32,
    pub opacity: f32,
    pub seed: f32,
    pub color: [f32; 3],
}

// ---------------------------------------------------------------------------
// Small finite/clamp helpers
// ---------------------------------------------------------------------------

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn clamp01(v: f32) -> f32 {
    finite_or(v, 0.0).clamp(0.0, 1.0)
}

fn finite3(c: [f32; 3]) -> [f32; 3] {
    [clamp01(c[0]), clamp01(c[1]), clamp01(c[2])]
}

fn finite_vec3(v: [f32; 3]) -> Vec3 {
    let c = finite3(v);
    Vec3::new(c[0], c[1], c[2])
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = clamp01(t);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn rgb_to_hsv(c: [f32; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (clamp01(c[0]), clamp01(c[1]), clamp01(c[2]));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        ((g - b) / d).rem_euclid(6.0)
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let s = if max <= 1e-6 { 0.0 } else { d / max };
    ((h / 6.0).rem_euclid(1.0), clamp01(s), clamp01(max))
}

// ---------------------------------------------------------------------------
// Background star field
// ---------------------------------------------------------------------------

/// Generate `count` deterministic background stars uniformly distributed on a
/// sphere of radius [`STAR_SPHERE_RADIUS`] around the origin.
///
/// Brightness is heavily skewed to dim stars (`magnitude = 0.06 + 0.94*u^3.4`):
/// most stars sit below `0.3`, and only a few percent are bright enough to be
/// flagged as `kind == 1.0` feature stars.
pub fn starfield(count: usize, seed: u64) -> Vec<BackgroundStar> {
    let mut rng = Rng::new(seed ^ 0x5354_4152_4649_454C);
    let mut stars = Vec::with_capacity(count);
    for _ in 0..count {
        // Uniform on a sphere: z uniform in [-1, 1], azimuth uniform in [0, 2pi).
        let z = rng.range(-1.0, 1.0);
        let azimuth = rng.unit() * TAU;
        let ring = (1.0 - z * z).max(0.0).sqrt();
        let position = [
            ring * azimuth.cos() * STAR_SPHERE_RADIUS,
            z * STAR_SPHERE_RADIUS,
            ring * azimuth.sin() * STAR_SPHERE_RADIUS,
        ];

        let brightness_u = rng.unit();
        let magnitude = (0.06 + 0.94 * brightness_u.powf(3.4)).clamp(0.0, 1.0);

        // Triangular distribution around 0.52: most stars are white-ish, with
        // occasional blue-white and warm-orange extremes.
        let temperature = (0.52 + (rng.unit() + rng.unit() - 1.0) * 0.62).clamp(0.0, 1.0);
        let phase = rng.unit() * TAU;
        let tint = rng.unit();

        // Small fraction of the brightest stars become feature stars with
        // spikes / extra glow in the renderer.
        let is_feature = magnitude > 0.62 && rng.unit() < 0.32;
        let kind = if is_feature { 1.0 } else { 0.0 };

        stars.push(BackgroundStar {
            position,
            magnitude,
            temperature,
            phase,
            tint,
            kind,
        });
    }
    stars
}

// ---------------------------------------------------------------------------
// Galaxy dust
// ---------------------------------------------------------------------------

/// Generate `per_galaxy` deterministic star-dust particles for every galaxy in
/// `layout` (in `layout.galaxies()` order).
///
/// About 24% of the particles fill a compact central bulge; the rest follow two
/// logarithmic spiral arms with a soft gaussian-ish angular scatter. The disc is
/// flattened in Y, every particle stays inside its galaxy's visual radius, and
/// colours mix the galaxy tint with warm white or pale blue. Dim (historical-era)
/// galaxies still get dust, scaled down in brightness.
pub fn galaxy_dust(layout: &UniverseLayout, per_galaxy: usize) -> Vec<DustParticle> {
    let galaxy_count = layout.galaxies().count();
    let mut dust = Vec::with_capacity(galaxy_count.saturating_mul(per_galaxy));
    if per_galaxy == 0 {
        return dust;
    }

    for (_, galaxy) in layout.galaxies() {
        let node_seed = str_seed(&galaxy.id);
        let mut rng = Rng::new(node_seed ^ 0x4455_5354_4C41_4D31);
        let base = finite_vec3(galaxy.color);
        let center = galaxy.position;
        let radius = galaxy.radius.max(0.5);
        let brightness = finite_or(galaxy.brightness, 0.6).clamp(0.15, 1.35);
        let brightness_01 = (brightness / 1.2).clamp(0.0, 1.0);
        // A fixed starting rotation per galaxy keeps the layout deterministic
        // while giving every galaxy its own orientation.
        let rotation = hash01(node_seed, 0xD051) * TAU;
        let size_scale = (radius / 22.0).clamp(0.55, 1.7);

        for _ in 0..per_galaxy {
            let phase = rng.unit() * TAU;
            if rng.unit() < 0.24 {
                // ----- central bulge -----
                let rr = 0.34 * rng.unit().powf(1.7);
                let angle = rng.unit() * TAU;
                let thickness = 0.075 * (1.0 - rr / 0.5).max(0.35);
                let y = (rng.unit() + rng.unit() - 1.0) * thickness;
                let position = center
                    + Vec3::new(
                        angle.cos() * rr * radius,
                        y * radius,
                        angle.sin() * rr * radius,
                    );
                let core = [
                    base.x * (0.78 + 0.22 * brightness_01),
                    base.y * (0.78 + 0.22 * brightness_01),
                    base.z * (0.78 + 0.22 * brightness_01),
                ];
                let warm = [1.0, 0.86, 0.66];
                let color = clamp_color(mix3(core, warm, 0.35 + 0.32 * rng.unit()));
                let size = ((0.16 + 0.32 * rng.unit().powf(1.7))
                    * size_scale
                    * (0.70 + 0.30 * brightness_01))
                    .clamp(0.06, 2.2);
                dust.push(DustParticle {
                    position: position.to_array(),
                    color,
                    size,
                    phase,
                    kind: 1.0,
                });
            } else {
                // ----- two spiral arms -----
                let arm = if rng.unit() < 0.5 { 0.0 } else { 1.0 };
                let t = rng.unit();
                let mut rf = 0.12 + 0.80 * t.powf(0.9);
                rf = (rf + rng.signed() * 0.025 * (0.6 + t)).clamp(0.05, 0.955);
                let scatter = (rng.unit() + rng.unit() + rng.unit() - 1.5) * (0.22 + 0.20 * t);
                let angle = rotation + arm * PI + ARM_WIND * t + scatter;
                let y = (rng.unit() + rng.unit() - 1.0) * 0.052 * (1.0 - 0.55 * t);
                let position = center
                    + Vec3::new(
                        angle.cos() * rf * radius,
                        y * radius,
                        angle.sin() * rf * radius,
                    );

                let core = base * (0.72 + 0.34 * brightness_01);
                let flavor = rng.unit();
                let mixed = if flavor < 0.46 {
                    // Warm young stars along the arms.
                    mix3(core.to_array(), [1.0, 0.94, 0.84], 0.20 + 0.42 * rng.unit())
                } else if flavor < 0.72 {
                    // Cool blue-white star clusters.
                    mix3(core.to_array(), [0.58, 0.74, 1.0], 0.18 + 0.36 * rng.unit())
                } else {
                    core.to_array()
                };
                let color = clamp_color(mixed);
                let outer_gain = 0.62 + 0.58 * t;
                let size = ((0.18 + 0.50 * rng.unit().powf(1.6))
                    * outer_gain
                    * size_scale
                    * (0.72 + 0.32 * brightness_01))
                    .clamp(0.05, 2.4);
                dust.push(DustParticle {
                    position: position.to_array(),
                    color,
                    size,
                    phase,
                    kind: 0.0,
                });
            }
        }
    }
    dust
}

fn clamp_color(c: [f32; 3]) -> [f32; 3] {
    finite3(c)
}

// ---------------------------------------------------------------------------
// Nebulae
// ---------------------------------------------------------------------------

/// Generate nine deterministic nebula puffs per galaxy: one large core cloud at
/// the centre and four pairs of arm clouds following the galaxy rotation.
///
/// Puff positions stay well inside the galaxy radius; puff sizes range from
/// `0.45` to `1.1` times the galaxy radius; colours are hue/value variations of
/// the galaxy colour, damped for dim historical galaxies.
pub fn galaxy_nebulae(layout: &UniverseLayout) -> Vec<NebulaPuff> {
    let count = layout.galaxies().count() * NEBULA_PUFFS_PER_GALAXY;
    let mut puffs = Vec::with_capacity(count);
    for (_, galaxy) in layout.galaxies() {
        let node_seed = str_seed(&galaxy.id);
        let mut rng = Rng::new(node_seed ^ 0x4E45_4255_4C41_3031);
        let base = clamp_color(galaxy.color);
        let (base_h, base_s, base_v) = rgb_to_hsv(base);
        let center = galaxy.position;
        let radius = galaxy.radius.max(0.5);
        let brightness = finite_or(galaxy.brightness, 0.6).clamp(0.15, 1.35);
        let bright_factor = 0.74 + 0.26 * brightness.min(1.0);
        let rotation = hash01(node_seed, 0x4E01) * TAU;

        for i in 0..NEBULA_PUFFS_PER_GALAXY {
            let (rf, theta, yfrac, size_ratio, warm_mix) = if i == 0 {
                // Bright core cloud.
                (0.0, 0.0, 0.0, 0.98, 0.18)
            } else {
                let arm = ((i - 1) % 2) as f32;
                let step = ((i - 1) / 2) as f32;
                let t = (step + 0.55) / 4.0;
                let rf = (0.12 + 0.36 * t + rng.signed() * 0.025).clamp(0.08, 0.50);
                let theta = rotation + arm * PI + 4.1 * t + rng.signed() * 0.16;
                let yfrac = rng.signed() * (0.045 + 0.02 * t);
                let size_ratio = ((0.48 + 0.52 * rng.unit()) * (0.95 - 0.12 * t)).clamp(0.45, 1.10);
                (rf, theta, yfrac, size_ratio, 0.06)
            };

            let position = center
                + Vec3::new(
                    rf * radius * theta.cos(),
                    yfrac * radius,
                    rf * radius * theta.sin(),
                );

            let hue = (base_h + rng.signed() * 0.065).rem_euclid(1.0);
            let sat = (base_s * (0.78 + 0.35 * rng.unit())).clamp(0.30, 0.82);
            let val = (base_v * (0.64 + 0.30 * rng.unit()) * bright_factor).clamp(0.32, 1.0);
            let varied = hsv_to_rgb(hue, sat, val);
            let warm = [1.0, 0.90, 0.78];
            let color = clamp_color(mix3(varied, warm, warm_mix * rng.unit()));
            let puff_seed = rng.unit() * 1000.0;

            puffs.push(NebulaPuff {
                position: position.to_array(),
                size: (size_ratio * radius).clamp(0.45 * radius, 1.10 * radius),
                color,
                seed: puff_seed,
                kind: (i % 3) as f32,
            });
        }
    }
    puffs
}

// ---------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------

/// Deterministic surface parameters for a seed.
///
/// * `is_star`: always [`SurfaceStyle::Star`], fully emissive, no atmosphere.
/// * `is_moon`: only [`SurfaceStyle::Rocky`] or [`SurfaceStyle::Ice`], never a
///   gas giant, with zero self-emission.
/// * otherwise (an album planet): varies across `GasGiant`, `Ocean`, `Rocky`,
///   `Ice`, `Banded` and `Molten`.
///
/// `seed` may be any finite or non-finite float; it is reduced into `[0, 1)` so
/// outputs are always finite and clamped.
pub fn surface_params(seed: f32, is_star: bool, is_moon: bool) -> SurfaceParams {
    let base = if seed.is_finite() {
        seed.rem_euclid(1.0)
    } else {
        0.0
    };
    let bits = base.to_bits() as u64;
    let mut rng = Rng::new(bits.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5355_5246_4143_4531);

    if is_star {
        return SurfaceParams {
            style: SurfaceStyle::Star,
            bands: 0.0,
            contrast: rng.range(0.72, 1.0),
            cloud_cover: 0.0,
            roughness: rng.range(0.15, 0.35),
            spin: rng.range(0.02, 0.08),
            atmosphere: 0.0,
            emissive: 1.0,
            seed: base,
        };
    }

    if is_moon {
        let style = if rng.unit() < 0.32 {
            SurfaceStyle::Ice
        } else {
            SurfaceStyle::Rocky
        };
        let (roughness, spin, atmosphere) = match style {
            SurfaceStyle::Ice => (
                rng.range(0.35, 0.60),
                rng.range(0.05, 0.16),
                rng.range(0.18, 0.36),
            ),
            _ => (
                rng.range(0.62, 0.90),
                rng.range(0.04, 0.16),
                rng.range(0.0, 0.10),
            ),
        };
        return clamp_surface(SurfaceParams {
            style,
            bands: 0.0,
            contrast: match style {
                SurfaceStyle::Ice => rng.range(0.30, 0.58),
                _ => rng.range(0.42, 0.72),
            },
            cloud_cover: 0.0,
            roughness,
            spin,
            atmosphere,
            emissive: 0.0,
            seed: base,
        });
    }

    let pick = rng.unit();
    let style = if pick < 0.20 {
        SurfaceStyle::GasGiant
    } else if pick < 0.38 {
        SurfaceStyle::Ocean
    } else if pick < 0.60 {
        SurfaceStyle::Rocky
    } else if pick < 0.74 {
        SurfaceStyle::Ice
    } else if pick < 0.91 {
        SurfaceStyle::Banded
    } else {
        SurfaceStyle::Molten
    };

    let params = match style {
        SurfaceStyle::GasGiant => SurfaceParams {
            style,
            bands: rng.range(0.55, 1.0),
            contrast: rng.range(0.35, 0.70),
            cloud_cover: rng.range(0.50, 0.90),
            roughness: rng.range(0.10, 0.25),
            spin: rng.range(0.12, 0.35),
            atmosphere: rng.range(0.50, 0.85),
            emissive: 0.0,
            seed: base,
        },
        SurfaceStyle::Ocean => SurfaceParams {
            style,
            bands: rng.range(0.0, 0.15),
            contrast: rng.range(0.25, 0.50),
            cloud_cover: rng.range(0.35, 0.75),
            roughness: rng.range(0.25, 0.45),
            spin: rng.range(0.10, 0.30),
            atmosphere: rng.range(0.55, 0.90),
            emissive: 0.0,
            seed: base,
        },
        SurfaceStyle::Rocky => SurfaceParams {
            style,
            bands: rng.range(0.0, 0.20),
            contrast: rng.range(0.40, 0.75),
            cloud_cover: rng.range(0.0, 0.15),
            roughness: rng.range(0.60, 0.90),
            spin: rng.range(0.04, 0.18),
            atmosphere: rng.range(0.0, 0.22),
            emissive: 0.0,
            seed: base,
        },
        SurfaceStyle::Ice => SurfaceParams {
            style,
            bands: rng.range(0.10, 0.35),
            contrast: rng.range(0.30, 0.60),
            cloud_cover: rng.range(0.10, 0.35),
            roughness: rng.range(0.35, 0.60),
            spin: rng.range(0.05, 0.16),
            atmosphere: rng.range(0.25, 0.55),
            emissive: 0.0,
            seed: base,
        },
        SurfaceStyle::Banded => SurfaceParams {
            style,
            bands: rng.range(0.65, 1.0),
            contrast: rng.range(0.45, 0.80),
            cloud_cover: rng.range(0.05, 0.25),
            roughness: rng.range(0.20, 0.40),
            spin: rng.range(0.10, 0.28),
            atmosphere: rng.range(0.30, 0.65),
            emissive: 0.0,
            seed: base,
        },
        SurfaceStyle::Molten => SurfaceParams {
            style,
            bands: rng.range(0.15, 0.45),
            contrast: rng.range(0.60, 0.95),
            cloud_cover: rng.range(0.0, 0.10),
            roughness: rng.range(0.50, 0.85),
            spin: rng.range(0.06, 0.20),
            atmosphere: rng.range(0.30, 0.60),
            emissive: rng.range(0.40, 0.85),
            seed: base,
        },
        // Handled above; this arm keeps the match total.
        SurfaceStyle::Star => SurfaceParams {
            style: SurfaceStyle::Star,
            bands: 0.0,
            contrast: 0.85,
            cloud_cover: 0.0,
            roughness: 0.2,
            spin: 0.05,
            atmosphere: 0.0,
            emissive: 1.0,
            seed: base,
        },
    };
    clamp_surface(params)
}

fn clamp_surface(p: SurfaceParams) -> SurfaceParams {
    SurfaceParams {
        style: p.style,
        bands: clamp01(p.bands),
        contrast: clamp01(p.contrast),
        cloud_cover: clamp01(p.cloud_cover),
        roughness: clamp01(p.roughness),
        spin: clamp01(p.spin),
        atmosphere: clamp01(p.atmosphere),
        emissive: clamp01(p.emissive),
        seed: clamp01(p.seed),
    }
}

// ---------------------------------------------------------------------------
// Rings
// ---------------------------------------------------------------------------

/// Deterministic ring decision for an album planet.
///
/// Returns `None` for every non-album node and for about 65% of albums; the
/// remaining ~35% get a ring system with `inner_ratio` in `1.35..=1.8`,
/// `outer_ratio` in `2.0..=2.8`, a symmetric X-axis tilt in `±(0.12..0.70)` rad,
/// opacity in `0.38..=0.80`, and a colour pulled from the planet toward warm
/// white.
pub fn planet_ring(node: &LayoutNode) -> Option<PlanetRing> {
    if node.kind != NodeKind::Album {
        return None;
    }
    let seed = str_seed(&node.id);
    let mut rng = Rng::new(seed ^ 0x5249_4E47_5F31);
    if rng.unit() >= 0.35 {
        return None;
    }
    let inner_ratio = rng.range(1.35, 1.80);
    let outer_ratio = rng.range(2.00, 2.80);
    let sign = if rng.unit() < 0.5 { -1.0 } else { 1.0 };
    let tilt = sign * rng.range(0.12, 0.70);
    let opacity = rng.range(0.38, 0.80);
    let ring_seed = rng.unit();
    let warm = [1.0, 0.94, 0.84];
    let mix = 0.25 + 0.35 * rng.unit();
    let color = clamp_color(mix3(finite3(node.color), warm, mix));
    Some(PlanetRing {
        inner_ratio,
        outer_ratio,
        tilt,
        opacity,
        seed: ring_seed,
        color,
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use galaxy_core::demo::demo_library;
    use galaxy_core::VisualSettings;

    use super::*;

    fn demo_layout() -> UniverseLayout {
        let lib = demo_library(1_797_000_000);
        UniverseLayout::build(&lib, &VisualSettings::default(), None)
    }

    fn finite_color(c: [f32; 3]) -> bool {
        c.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v))
    }

    #[test]
    fn starfield_is_deterministic_uniform_on_sphere_and_dim() {
        assert_eq!(DEFAULT_STAR_COUNT, 140_000);
        assert!(starfield(0, 7).is_empty());
        let a = starfield(4096, 42);
        let b = starfield(4096, 42);
        assert_eq!(a.len(), 4096);
        assert_eq!(a, b);

        let mut dim = 0usize;
        let mut very_bright = 0usize;
        let mut feature = 0usize;
        let mut octants = [0usize; 8];
        for s in &a {
            let r = Vec3::from_array(s.position).length();
            assert!(r.is_finite());
            assert!((r - STAR_SPHERE_RADIUS).abs() < 0.5, "radius {r}");
            assert!((0.06..=1.0).contains(&s.magnitude));
            assert!((0.0..=1.0).contains(&s.temperature));
            assert!(s.phase.is_finite() && (0.0..TAU).contains(&s.phase));
            assert!(s.tint.is_finite() && (0.0..=1.0).contains(&s.tint));
            assert!(s.kind == 0.0 || s.kind == 1.0);
            if s.magnitude < 0.35 {
                dim += 1;
            }
            if s.magnitude > 0.70 {
                very_bright += 1;
            }
            if s.kind == 1.0 {
                feature += 1;
                assert!(s.magnitude > 0.62);
            }
            let mut oct = 0;
            if s.position[0] >= 0.0 {
                oct |= 1;
            }
            if s.position[1] >= 0.0 {
                oct |= 2;
            }
            if s.position[2] >= 0.0 {
                oct |= 4;
            }
            octants[oct] += 1;
        }
        // Heavily skewed to dim stars.
        assert!(dim as f32 / 4096.0 > 0.62, "only {dim} dim stars");
        assert!(
            very_bright as f32 / 4096.0 < 0.16,
            "{very_bright} very bright"
        );
        // A small but real feature-star population.
        assert!((15..500).contains(&feature), "feature count {feature}");
        // Uniform on the sphere: every octant gets a healthy share.
        assert!(octants.iter().all(|&n| n > 380), "octants {octants:?}");
        assert_ne!(a, starfield(4096, 43));
    }

    #[test]
    fn dust_counts_bounds_and_determinism() {
        let layout = demo_layout();
        assert!(galaxy_dust(&layout, 0).is_empty());
        let galaxies: Vec<&LayoutNode> = layout.galaxies().map(|(_, g)| g).collect();
        assert_eq!(galaxies.len(), 14);

        let per = 160;
        let dust = galaxy_dust(&layout, per);
        assert_eq!(dust.len(), galaxies.len() * per);
        let again = galaxy_dust(&layout, per);
        assert_eq!(dust, again);

        for (gi, galaxy) in galaxies.iter().enumerate() {
            let mut arm = 0usize;
            let mut bulge = 0usize;
            let mut abs_y = 0.0f64;
            for p in &dust[gi * per..(gi + 1) * per] {
                let pos = Vec3::from_array(p.position);
                let d = pos.distance(galaxy.position);
                assert!(pos.is_finite(), "non-finite dust position");
                assert!(
                    d <= galaxy.radius * 1.001,
                    "dust escaped galaxy: {d} > {}",
                    galaxy.radius
                );
                assert!(finite_color(p.color), "bad dust color {:?}", p.color);
                assert!(p.size.is_finite() && p.size > 0.0 && p.size <= 2.4);
                assert!(p.phase.is_finite());
                if p.kind == 1.0 {
                    bulge += 1;
                } else {
                    arm += 1;
                    assert_eq!(p.kind, 0.0);
                }
                abs_y += (pos.y - galaxy.position.y).abs() as f64 / galaxy.radius as f64;
            }
            assert!(arm > 0 && bulge > 0);
            // Flattened disc: mean |y| is a small fraction of the radius.
            assert!(
                abs_y / per as f64 <= 0.055,
                "disc too thick: {}",
                abs_y / per as f64
            );
        }
        // per_galaxy = 4000 stays fast and bounded.
        let big = galaxy_dust(&layout, 4000);
        assert_eq!(big.len(), galaxies.len() * 4000);
        assert!(big.iter().all(|p| p.position.iter().all(|v| v.is_finite())));
    }

    #[test]
    fn dust_follows_two_spiral_arms_with_a_bulge() {
        let layout = demo_layout();
        let per = 4000;
        let dust = galaxy_dust(&layout, per);
        let galaxy = layout.galaxies().next().unwrap().1;
        let center = galaxy.position;
        let radius = galaxy.radius;
        let slice = &dust[0..per];

        let bulge = slice.iter().filter(|p| p.kind == 1.0).count();
        let bulge_frac = bulge as f32 / per as f32;
        assert!(
            (0.19..=0.29).contains(&bulge_frac),
            "bulge fraction {bulge_frac}"
        );

        // Unwind the logarithmic arms and fold them together with a doubled
        // angle. Concentrated arms give a long resultant vector; a uniform disc
        // would give a value near zero.
        let mut sx = 0.0f64;
        let mut sy = 0.0f64;
        let mut n = 0usize;
        let mut rmin = f32::INFINITY;
        let mut rmax = 0.0f32;
        for p in slice.iter().filter(|p| p.kind == 0.0) {
            let pos = Vec3::from_array(p.position);
            let dx = pos.x - center.x;
            let dz = pos.z - center.z;
            let theta = dz.atan2(dx);
            let rf = (dx * dx + dz * dz).sqrt() / radius;
            rmin = rmin.min(rf);
            rmax = rmax.max(rf);
            let u = ((rf - 0.12) / 0.80).clamp(0.0, 1.0);
            let t = u.powf(1.0 / 0.9);
            let folded = 2.0 * (theta - ARM_WIND * t);
            sx += folded.cos() as f64;
            sy += folded.sin() as f64;
            n += 1;
        }
        assert!(n > 2500);
        let concentration = ((sx * sx + sy * sy).sqrt() / n as f64) as f32;
        assert!(
            concentration > 0.55,
            "arms are not concentrated: {concentration}"
        );
        assert!(
            rmax - rmin > 0.6,
            "arms do not span the disc: {rmin}..{rmax}"
        );
    }

    #[test]
    fn nebulae_are_bounded_varied_and_deterministic() {
        let layout = demo_layout();
        let puffs = galaxy_nebulae(&layout);
        let galaxies: Vec<&LayoutNode> = layout.galaxies().map(|(_, g)| g).collect();
        assert_eq!(puffs.len(), galaxies.len() * NEBULA_PUFFS_PER_GALAXY);
        assert_eq!(puffs, galaxy_nebulae(&layout));

        for (gi, galaxy) in galaxies.iter().enumerate() {
            let slice = &puffs[gi * NEBULA_PUFFS_PER_GALAXY..(gi + 1) * NEBULA_PUFFS_PER_GALAXY];
            let mut kinds = HashSet::new();
            let mut colors = HashSet::new();
            for p in slice {
                let pos = Vec3::from_array(p.position);
                assert!(pos.is_finite());
                let d = pos.distance(galaxy.position);
                assert!(d <= galaxy.radius * 0.6, "nebula puff outside centre: {d}");
                assert!(p.size >= 0.45 * galaxy.radius - 1e-3);
                assert!(p.size <= 1.10 * galaxy.radius + 1e-3);
                assert!(finite_color(p.color), "bad nebula color {:?}", p.color);
                assert!(p.seed.is_finite() && (0.0..1000.0).contains(&p.seed));
                kinds.insert(p.kind as i32);
                colors.insert(p.color.map(|v| v.to_bits()));
            }
            assert_eq!(kinds, HashSet::from([0, 1, 2]));
            assert!(colors.len() >= 4, "nebula colours lack variation");
        }
    }

    #[test]
    fn stars_and_moons_follow_surface_rules() {
        for i in 0..300 {
            let seed = i as f32 / 300.0;
            let star = surface_params(seed, true, false);
            assert_eq!(star.style, SurfaceStyle::Star);
            assert_eq!(star.emissive, 1.0);
            assert_eq!(star.atmosphere, 0.0);
            assert_eq!(star.seed, seed);
            assert!(star.spin > 0.0 && star.spin <= 0.08);

            let moon = surface_params(seed, false, true);
            assert!(
                moon.style == SurfaceStyle::Rocky || moon.style == SurfaceStyle::Ice,
                "unexpected moon style {:?}",
                moon.style
            );
            assert_eq!(moon.emissive, 0.0);
            assert!(moon.cloud_cover <= 1.0);
            for field in [
                moon.bands,
                moon.contrast,
                moon.cloud_cover,
                moon.roughness,
                moon.spin,
                moon.atmosphere,
                moon.emissive,
                moon.seed,
            ] {
                assert!(field.is_finite() && (0.0..=1.0).contains(&field));
            }
        }
        let a = surface_params(0.371, false, false);
        let b = surface_params(0.371, false, false);
        assert_eq!(a, b);
    }

    #[test]
    fn planets_cover_every_non_star_style_with_plausible_ranges() {
        let mut styles = HashSet::new();
        let mut n_giant = 0;
        for i in 0..600 {
            let seed = i as f32 / 601.0;
            let p = surface_params(seed, false, false);
            styles.insert(p.style);
            assert_ne!(p.style, SurfaceStyle::Star);
            for field in [
                p.bands,
                p.contrast,
                p.cloud_cover,
                p.roughness,
                p.spin,
                p.atmosphere,
                p.emissive,
                p.seed,
            ] {
                assert!(
                    field.is_finite() && (0.0..=1.0).contains(&field),
                    "bad {field}"
                );
            }
            assert!(p.seed >= 0.0);
            match p.style {
                SurfaceStyle::GasGiant => {
                    n_giant += 1;
                    assert!(p.bands >= 0.55 && p.cloud_cover >= 0.5 && p.atmosphere >= 0.5);
                    assert_eq!(p.emissive, 0.0);
                }
                SurfaceStyle::Molten => {
                    assert!(p.emissive >= 0.40, "molten planet should glow");
                    assert!(p.contrast >= 0.60);
                }
                SurfaceStyle::Ocean => {
                    assert!(p.atmosphere >= 0.55 && p.cloud_cover >= 0.35);
                }
                SurfaceStyle::Banded => {
                    assert!(p.bands >= 0.65);
                }
                SurfaceStyle::Rocky | SurfaceStyle::Ice => {}
                SurfaceStyle::Star => unreachable!(),
            }
        }
        let expected = [
            SurfaceStyle::GasGiant,
            SurfaceStyle::Ocean,
            SurfaceStyle::Rocky,
            SurfaceStyle::Ice,
            SurfaceStyle::Banded,
            SurfaceStyle::Molten,
        ];
        for style in expected {
            assert!(styles.contains(&style), "style {style:?} never generated");
        }
        assert!(n_giant > 50);
    }

    #[test]
    fn non_finite_seeds_still_produce_safe_surface_params() {
        for seed in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.25, 7.75] {
            for &(is_star, is_moon) in &[(false, false), (false, true), (true, false)] {
                let p = surface_params(seed, is_star, is_moon);
                for field in [
                    p.bands,
                    p.contrast,
                    p.cloud_cover,
                    p.roughness,
                    p.spin,
                    p.atmosphere,
                    p.emissive,
                    p.seed,
                ] {
                    assert!(field.is_finite() && (0.0..=1.0).contains(&field));
                }
                if seed.is_finite() {
                    let expected = seed.rem_euclid(1.0);
                    assert!((p.seed - expected).abs() < 1e-6);
                } else {
                    assert_eq!(p.seed, 0.0);
                }
            }
        }
    }

    #[test]
    fn rings_only_apply_to_albums_with_expected_ranges() {
        let layout = demo_layout();
        for (_, node) in layout
            .galaxies()
            .chain(layout.artists())
            .chain(layout.tracks())
        {
            assert!(
                planet_ring(node).is_none(),
                "non-album {} got a ring",
                node.id
            );
        }
        let albums: Vec<&LayoutNode> = layout.albums().map(|(_, n)| n).collect();
        let mut ringed = 0usize;
        for node in &albums {
            let ring = planet_ring(node);
            if let Some(r) = ring {
                ringed += 1;
                assert_eq!(planet_ring(node), Some(r), "ring is not deterministic");
                assert!((1.35..=1.80).contains(&r.inner_ratio));
                assert!((2.00..=2.80).contains(&r.outer_ratio));
                assert!(r.outer_ratio > r.inner_ratio + 0.2);
                assert!(r.tilt.is_finite() && (0.12..=0.70).contains(&r.tilt.abs()));
                assert!((0.38..=0.80).contains(&r.opacity));
                assert!((0.0..=1.0).contains(&r.seed));
                assert!(finite_color(r.color));
                // Ring colour is a mix of the planet colour and warm white, so
                // each channel must move from the base toward [1.0, 0.94, 0.84].
                let base = finite3(node.color);
                let warm = [1.0f32, 0.94, 0.84];
                for ch in 0..3 {
                    let lo = base[ch].min(warm[ch]) - 1e-4;
                    let hi = base[ch].max(warm[ch]) + 1e-4;
                    assert!(
                        (lo..=hi).contains(&r.color[ch]),
                        "ring channel {ch}={} not between base {} and warm {} for {}",
                        r.color[ch],
                        base[ch],
                        warm[ch],
                        node.id
                    );
                }
                let dist_to_warm = |c: [f32; 3]| -> f32 {
                    ((c[0] - warm[0]).powi(2) + (c[1] - warm[1]).powi(2) + (c[2] - warm[2]).powi(2))
                        .sqrt()
                };
                assert!(dist_to_warm(r.color) <= dist_to_warm(base) + 1e-4);
            }
        }
        let fraction = ringed as f32 / albums.len() as f32;
        assert!(
            (0.22..=0.50).contains(&fraction),
            "ring fraction {fraction} ({ringed}/{})",
            albums.len()
        );
        assert!(ringed > 0);
    }
}
