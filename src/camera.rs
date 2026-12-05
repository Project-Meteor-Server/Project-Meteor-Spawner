use glam::{Mat4, Vec3};

pub const SPEED_MIN: f32 = 1.0;
pub const SPEED_MAX: f32 = 300.0;

// A free fly camera. +Y is up; yaw 0 looks along +Z.
pub struct Camera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub speed: f32,
}

#[derive(Default, Clone, Copy)]
pub struct Move {
    pub forward: f32,
    pub right: f32,
    pub up: f32,
    pub boost: bool,
}

// Where the camera is and which way it looks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pose {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}

impl Pose {
    // Above `target`, looking down at it.
    pub fn above(target: Vec3, distance: f32) -> Pose {
        let pos = target + Vec3::new(0.0, distance * 0.8, distance * 0.6);
        let d = target - pos;
        Pose {
            pos,
            yaw: d.x.atan2(d.z),
            pitch: d.y.atan2(d.x.hypot(d.z)),
        }
    }

    // Part of the way to `to`, turning the short way round.
    pub fn toward(self, to: Pose, t: f32) -> Pose {
        use std::f32::consts::{PI, TAU};
        let turn = (to.yaw - self.yaw + PI).rem_euclid(TAU) - PI;
        Pose {
            pos: self.pos.lerp(to.pos, t),
            yaw: self.yaw + turn * t,
            pitch: self.pitch + (to.pitch - self.pitch) * t,
        }
    }
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            pos: Vec3::new(0.0, 50.0, 0.0),
            yaw: 0.0,
            pitch: -0.9,
            speed: 25.0,
        }
    }
}

impl Camera {
    pub fn look_dir(&self) -> Vec3 {
        let cp = self.pitch.cos();
        Vec3::new(cp * self.yaw.sin(), self.pitch.sin(), cp * self.yaw.cos())
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let proj = glam::camera::rh::proj::directx::perspective(
            45f32.to_radians(),
            aspect.max(0.01),
            (self.speed * 0.01).min(0.5),
            6000.0,
        );
        proj * glam::camera::rh::view::look_to_mat4(self.pos, self.look_dir(), Vec3::Y)
    }

    pub fn pose(&self) -> Pose {
        Pose {
            pos: self.pos,
            yaw: self.yaw,
            pitch: self.pitch,
        }
    }

    pub fn set_pose(&mut self, pose: Pose) {
        self.pos = pose.pos;
        self.yaw = pose.yaw;
        self.pitch = pose.pitch;
    }

    pub fn look_at(&mut self, target: Vec3, distance: f32) {
        self.set_pose(Pose::above(target, distance));
    }

    pub fn look(&mut self, dx: f32, dy: f32) {
        const SENSITIVITY: f32 = 0.0026;
        const LIMIT: f32 = 1.55;
        self.yaw -= dx * SENSITIVITY;
        self.pitch = (self.pitch - dy * SENSITIVITY).clamp(-LIMIT, LIMIT);
    }

    pub fn adjust_speed(&mut self, notches: f32) {
        self.speed = (self.speed * 1.15f32.powf(notches)).clamp(SPEED_MIN, SPEED_MAX);
    }

    pub fn fly(&mut self, dt: f32, m: Move) {
        let fwd = self.look_dir();
        let right = fwd.cross(Vec3::Y).normalize_or_zero();
        let dir = fwd * m.forward + right * m.right + Vec3::Y * m.up;
        if dir.length_squared() < 1e-8 {
            return;
        }
        self.pos += dir.normalize() * self.speed * if m.boost { 3.0 } else { 1.0 } * dt;
    }

    // World ray through a point of the view, given as fractions of its width and height from the
    // top left.
    pub fn ray(&self, fx: f32, fy: f32, aspect: f32) -> (Vec3, Vec3) {
        let inv = self.view_proj(aspect).inverse();
        let (nx, ny) = (fx * 2.0 - 1.0, 1.0 - fy * 2.0);
        let a = inv.project_point3(Vec3::new(nx, ny, 0.0));
        let b = inv.project_point3(Vec3::new(nx, ny, 1.0));
        (self.pos, (b - a).normalize())
    }

    // World point to fractions of the view from its top left, or None behind the camera.
    pub fn project(&self, p: Vec3, aspect: f32) -> Option<[f32; 2]> {
        let c = self.view_proj(aspect) * p.extend(1.0);
        (c.w > 0.01).then(|| [(c.x / c.w) * 0.5 + 0.5, 0.5 - (c.y / c.w) * 0.5])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flight_turns_the_short_way_and_ends_on_its_target() {
        let from = Pose {
            pos: Vec3::ZERO,
            yaw: 3.0,
            pitch: -0.2,
        };
        let to = Pose {
            pos: Vec3::new(10.0, 0.0, 0.0),
            yaw: -3.0,
            pitch: -1.0,
        };
        let mid = from.toward(to, 0.5);
        assert!(mid.yaw > 3.0, "through pi, not back through zero");
        assert!((mid.pos.x - 5.0).abs() < 1e-5);
        let end = from.toward(to, 1.0);
        assert!((end.yaw.sin() - to.yaw.sin()).abs() < 1e-5);
        assert!((end.yaw.cos() - to.yaw.cos()).abs() < 1e-5);
        assert!((end.pitch - to.pitch).abs() < 1e-6);
        assert_eq!(end.pos, to.pos);
    }

    #[test]
    fn a_projected_point_sits_on_its_own_ray() {
        let mut cam = Camera::default();
        cam.look_at(Vec3::new(100.0, 10.0, -40.0), 120.0);
        let [fx, fy] = cam.project(Vec3::new(110.0, 10.0, -35.0), 1.6).unwrap();
        let (o, d) = cam.ray(fx, fy, 1.6);
        let to = Vec3::new(110.0, 10.0, -35.0) - o;
        assert!(to.normalize().dot(d) > 0.99999);
        let [cx, cy] = cam.project(Vec3::new(100.0, 10.0, -40.0), 1.6).unwrap();
        assert!((cx - 0.5).abs() < 1e-4 && (cy - 0.5).abs() < 1e-4);
        assert!(cam.project(cam.pos - cam.look_dir() * 5.0, 1.6).is_none());
    }
}
