use glam::{Mat4, Vec2, Vec3};

/// A resolved camera for one frame. Renderer and UI share it so labels, picking
/// and pixels always agree.
#[derive(Clone, Copy, Debug)]
pub struct CameraFrame {
    pub eye: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub view_proj: Mat4,
    pub inv_view_proj: Mat4,
    pub fov_y: f32,
    pub near: f32,
    pub far: f32,
    pub aspect: f32,
}

/// Orbit camera with an optional detached free-flight mode.
#[derive(Clone, Debug)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
    pub free: bool,
    pub free_pos: Vec3,
    pub free_yaw: f32,
    pub free_pitch: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Vec3::new(0.0, 2.0, 0.0),
            distance: 380.0,
            yaw: 0.42,
            pitch: 0.36,
            fov_y: 48f32.to_radians(),
            free: false,
            free_pos: Vec3::new(0.0, 40.0, 380.0),
            free_yaw: 0.0,
            free_pitch: -0.1,
        }
    }
}

impl OrbitCamera {
    pub fn eye(&self) -> Vec3 {
        if self.free {
            self.free_pos
        } else {
            let cp = self.pitch.cos();
            self.target
                + Vec3::new(cp * self.yaw.sin(), self.pitch.sin(), cp * self.yaw.cos())
                    * self.distance
        }
    }

    pub fn forward(&self) -> Vec3 {
        if self.free {
            let cp = self.free_pitch.cos();
            Vec3::new(
                cp * self.free_yaw.sin(),
                self.free_pitch.sin(),
                cp * self.free_yaw.cos(),
            )
            .normalize_or_zero()
        } else {
            (self.target - self.eye()).normalize_or_zero()
        }
    }

    /// Detach into free-flight without changing the view direction.
    pub fn enter_free(&mut self) {
        if self.free {
            return;
        }
        let fwd = self.forward();
        self.free_pos = self.eye();
        self.free_pitch = fwd.y.clamp(-1.5, 1.5).asin();
        self.free_yaw = fwd.x.atan2(fwd.z);
        self.free = true;
    }

    /// Return to orbit mode around a target. `approach_from_current` keeps the
    /// current eye position as the starting point for an approach animation.
    pub fn leave_free(&mut self, target: Vec3, distance: f32) {
        if !self.free {
            return;
        }
        self.free = false;
        self.target = target;
        self.distance = distance.clamp(0.8, 1600.0);
        // Keep yaw/pitch as orbits. The app smooths toward these values.
        self.yaw = self.free_yaw + std::f32::consts::PI;
        self.pitch = (-self.free_pitch).clamp(-1.35, 1.35);
    }

    pub fn frame(&self, aspect: f32) -> CameraFrame {
        let aspect = aspect.max(0.05);
        let near = 0.08f32;
        let far = 9000.0f32;
        let proj = Mat4::perspective_rh(self.fov_y, aspect, near, far);
        let eye = self.eye();
        let forward = self.forward();
        let up_hint = if forward.y.abs() > 0.985 {
            Vec3::new(0.0, 0.0, 1.0)
        } else {
            Vec3::Y
        };
        let right = forward.cross(up_hint).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        let view = Mat4::look_at_rh(eye, eye + forward, up_hint);
        let view_proj = proj * view;
        let inv_view_proj = view_proj.inverse();
        CameraFrame {
            eye,
            forward,
            right,
            up,
            view_proj,
            inv_view_proj,
            fov_y: self.fov_y,
            near,
            far,
            aspect,
        }
    }
}

impl CameraFrame {
    /// Project a world position into viewport pixels. `viewport` is `(width, height)`
    /// in the same units (logical points for UI, physical pixels for shaders).
    /// Returns `(pixel_position, view_depth)` where depth is distance along the
    /// camera forward axis; points behind or too near the camera return `None`.
    pub fn project(&self, world: Vec3, viewport: (f32, f32)) -> Option<(Vec2, f32)> {
        let clip = self.view_proj * world.extend(1.0);
        if clip.w <= 0.0005 {
            return None;
        }
        let inv_w = 1.0 / clip.w;
        let ndc = clip.truncate() * inv_w;
        if ndc.z < -0.05 || ndc.z > 1.05 {
            return None;
        }
        let x = (ndc.x * 0.5 + 0.5) * viewport.0;
        let y = (0.5 - ndc.y * 0.5) * viewport.1;
        let depth = (world - self.eye).dot(self.forward);
        Some((Vec2::new(x, y), depth))
    }

    /// Build a world-space ray through a viewport pixel.
    pub fn ray_from_screen(&self, pixel: Vec2, viewport: (f32, f32)) -> (Vec3, Vec3) {
        let nx = (pixel.x / viewport.0.max(1.0)) * 2.0 - 1.0;
        let ny = 1.0 - (pixel.y / viewport.1.max(1.0)) * 2.0;
        // Unproject near and far points. With reverse-Z off, near maps to 0.0
        // and far to 1.0 in wgpu's 0..1 depth range.
        let near_clip = self.inv_view_proj * glam::Vec4::new(nx, ny, 0.0, 1.0);
        let far_clip = self.inv_view_proj * glam::Vec4::new(nx, ny, 1.0, 1.0);
        let near_w = near_clip.w.abs().max(1e-6);
        let far_w = far_clip.w.abs().max(1e-6);
        let near_point = near_clip.truncate() / near_w;
        let far_point = far_clip.truncate() / far_w;
        let dir = (far_point - near_point).normalize_or_zero();
        (self.eye, dir)
    }

    /// Approximate on-screen pixel radius of a sphere or a soft object.
    pub fn angular_size_px(&self, radius: f32, depth: f32, viewport_h: f32) -> f32 {
        if depth <= 0.001 {
            return 0.0;
        }
        let focal = viewport_h * 0.5 / (self.fov_y * 0.5).tan();
        (radius / depth) * focal
    }
}

/// Ray–sphere intersection. Returns distance along `dir` if in front of the ray.
pub fn ray_sphere(origin: Vec3, dir: Vec3, center: Vec3, radius: f32) -> Option<f32> {
    let oc = origin - center;
    let b = oc.dot(dir);
    let c = oc.dot(oc) - radius * radius;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sq = disc.sqrt();
    let t0 = -b - sq;
    let t1 = -b + sq;
    if t0 > 0.001 {
        Some(t0)
    } else if t1 > 0.001 {
        Some(t1)
    } else {
        None
    }
}

pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Frame-rate independent exponential smoothing.
pub fn damp(current: f32, goal: f32, lambda: f32, dt: f32) -> f32 {
    current + (goal - current) * (1.0 - (-lambda * dt).exp())
}

pub fn damp_vec3(current: Vec3, goal: Vec3, lambda: f32, dt: f32) -> Vec3 {
    current + (goal - current) * (1.0 - (-lambda * dt).exp())
}

/// Shortest signed angular difference in radians.
pub fn angle_delta(from: f32, to: f32) -> f32 {
    (to - from + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_round_trip_matches_ray() {
        let cam = OrbitCamera {
            target: Vec3::new(10.0, 2.0, -5.0),
            distance: 60.0,
            yaw: 0.7,
            pitch: 0.3,
            ..Default::default()
        };
        let frame = cam.frame(16.0 / 9.0);
        let viewport = (1600.0, 900.0);
        let world = Vec3::new(14.0, 5.0, 0.0);
        let (pixel, depth) = frame
            .project(world, viewport)
            .expect("point should be visible");
        assert!(depth > 0.0);
        let (origin, dir) = frame.ray_from_screen(pixel, viewport);
        assert!((origin - frame.eye).length() < 0.5);
        let t = ray_sphere(origin, dir, world, 0.05).expect("ray should hit the projected point");
        let hit = origin + dir * t;
        assert!((hit - world).length() < 0.2);
    }

    #[test]
    fn points_behind_camera_do_not_project() {
        let cam = OrbitCamera::default();
        let frame = cam.frame(1.5);
        let behind = frame.eye - frame.forward * 30.0;
        assert!(frame.project(behind, (1000.0, 700.0)).is_none());
    }

    #[test]
    fn free_mode_keeps_view_direction() {
        let mut cam = OrbitCamera::default();
        let before = cam.forward();
        cam.enter_free();
        let after = cam.forward();
        assert!(before.dot(after) > 0.999);
        assert!(cam.free);
    }
}
