//! CPU-side GPU data layouts. Every struct here is `#[repr(C)]` + `Pod` and
//! mirrors a WGSL struct or vertex-attribute stream. Unit tests pin the sizes so
//! a field edit cannot silently break the shader interface.

use bytemuck::{Pod, Zeroable};

/// Scene-wide uniform block. Size is pinned to 496 bytes by a test.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Globals {
    pub view_proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    pub cam_pos: [f32; 4],
    pub cam_right: [f32; 4],
    pub cam_up: [f32; 4],
    pub cam_fwd: [f32; 4],
    pub resolution: [f32; 4],
    pub timing: [f32; 4],
    pub param_a: [f32; 4],
    pub param_b: [f32; 4],
    pub param_c: [f32; 4],
    pub audio_a: [f32; 4],
    pub audio_b: [f32; 4],
    pub accent: [f32; 4],
    pub ion: [f32; 4],
    pub violet: [f32; 4],
    pub space_tint: [f32; 4],
    pub spectrum: [[f32; 4]; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct StarInstance {
    pub position: [f32; 3],
    pub magnitude: f32,
    pub temperature: f32,
    pub phase: f32,
    pub tint: f32,
    pub kind: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct SphereVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct BodyInstance {
    pub center: [f32; 3],
    pub radius: f32,
    pub color: [f32; 3],
    pub emission: f32,
    pub seed: f32,
    pub style: f32,
    pub brightness: f32,
    pub pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct RingInstance {
    pub center: [f32; 3],
    pub inner: f32,
    pub outer: f32,
    pub tilt: f32,
    pub color: [f32; 3],
    pub opacity: f32,
    pub seed: f32,
    pub pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct OrbitInstance {
    pub center: [f32; 3],
    pub radius: f32,
    pub color: [f32; 3],
    pub alpha: f32,
    pub axis_u: [f32; 3],
    pub dash: f32,
    pub axis_v: [f32; 3],
    pub phase: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct SpriteInstance {
    pub center: [f32; 3],
    pub size: f32,
    pub color: [f32; 4],
    pub kind: f32,
    pub seed: f32,
    pub aux: f32,
    pub pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct LinkVertex {
    pub position: [f32; 3],
    pub alpha: f32,
    pub color: [f32; 3],
    pub pad: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn gpu_layout_sizes_match_shader_contracts() {
        assert_eq!(size_of::<Globals>(), 496);
        assert_eq!(size_of::<StarInstance>(), 32);
        assert_eq!(size_of::<SphereVertex>(), 24);
        assert_eq!(size_of::<BodyInstance>(), 48);
        assert_eq!(size_of::<RingInstance>(), 48);
        assert_eq!(size_of::<OrbitInstance>(), 64);
        assert_eq!(size_of::<SpriteInstance>(), 48);
        assert_eq!(size_of::<LinkVertex>(), 32);
    }

    #[test]
    fn all_structs_are_pod_castable() {
        let b = [BodyInstance::default(); 2];
        let bytes: &[u8] = bytemuck::cast_slice(&b);
        assert_eq!(bytes.len(), 96);
    }
}
