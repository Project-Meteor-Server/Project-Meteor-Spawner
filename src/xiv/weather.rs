// The sky over a zone: which weather layout a zone uses, and the light, fog and environment map
// that layout's timeline sets at each hour.
//
// The region table (data/03/C0/00/00.DAT) has rows of 0x30 bytes from +0x10: u32 id, u32 flags,
// u32 layout id, u32 kind, name[32]. Each region lists its weather layouts, "wtr_fine" (clear)
// first, before the zone layouts that use them.
//
// A weather layout's "time_dwev_00" timeline drives the outdoor lights over one day. Its clips,
// from byte 8 of each clip:
//   DirectionalLight, AmbientLight  u16 at +0x12: the curve with the light's "Color"
//   FogParam                        u32 at +0x0c: the curve with "Fog" and "Color"
//   SunMoon                         f32 x, y, z at +0x0c: the path's turn, in degrees;
//                                   u32 at +0x1c: where on the path the light starts, in degrees
//   EnvMap                          name at +0x10, then u32 count and that many
//                                   { u32 frame, zero-ended environment map name }
// A day is 240 frames: frame 120 is noon.
//
// RaptureSunMoonClip::Move (ffxivgame.exe 0x8d37a0) places the light at angle 2π·(time of day)
// plus the start, on the circle (0, sin, -cos), turned by the path's angles about Z, then X,
// then Y.

use super::curve::Curve;
use super::timeline::Timeline;
use super::Bytes;
use glam::{Mat3, Vec3};

pub const REGION_TABLE: u32 = 0x03c0_0000;
pub const OUTDOOR: &str = "time_dwev_00";
const FRAMES_PER_DAY: f32 = 240.0;
const MAX_REGION_ROWS: usize = 65_536;
const MAX_ENV_KEYS: usize = 64;

// The clear-weather layout of the region a zone layout belongs to.
pub fn weather_layout(table: &[u8], zone_layout: u32) -> Option<u32> {
    let b = Bytes(table);
    if b.text(0, 0x10)? != "RegionResourceDa" {
        return None;
    }
    let mut fine = None;
    for i in 0..MAX_REGION_ROWS {
        let row = 0x10 + i * 0x30;
        let (Some(id), Some(name)) = (b.u32(row + 8), b.text(row + 16, 32)) else {
            break;
        };
        if name == "wtr_fine" {
            fine = Some(id);
        } else if id == zone_layout && fine.is_some() {
            return fine;
        }
    }
    None
}

// What the engine is told about light and air at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    // The way each of the two lights shines, and its colour. Colours go above 1.
    pub directions: [Vec3; 2],
    pub colors: [[f32; 3]; 2],
    pub ambient: [f32; 3],
    // Start, end and power of the distance fog.
    pub fog: [f32; 3],
    // Fog colour, and how much fog there is at most.
    pub fog_color: [f32; 4],
}

impl Default for Light {
    // A plain clear morning, for when the game's own can't be read.
    fn default() -> Light {
        Light {
            directions: [
                Vec3::new(-0.45, -0.80, -0.40).normalize(),
                Vec3::new(0.50, -0.30, 0.60).normalize(),
            ],
            colors: [[1.10, 1.04, 0.94], [0.22, 0.26, 0.32]],
            ambient: [0.40, 0.43, 0.48],
            fog: [150.0, 3000.0, 1.0],
            fog_color: [0.66, 0.74, 0.84, 0.55],
        }
    }
}

struct Path {
    turn: Mat3,
    start: f32,
}

impl Path {
    fn read(p: Bytes) -> Option<Path> {
        let angle = |at| Some(p.f32(at)?.to_radians()).filter(|a| a.is_finite());
        let (x, y, z) = (angle(0x0c)?, angle(0x10)?, angle(0x14)?);
        Some(Path {
            turn: Mat3::from_rotation_y(y) * Mat3::from_rotation_x(x) * Mat3::from_rotation_z(z),
            start: (p.u32(0x1c)? as f32).to_radians(),
        })
    }

    fn direction(&self, day: f32) -> Vec3 {
        let a = std::f32::consts::TAU * day + self.start;
        self.turn * Vec3::new(0.0, a.sin(), -a.cos())
    }
}

#[derive(Default)]
struct Lamp {
    color: Option<Curve>,
    path: Option<Path>,
}

#[derive(Default)]
pub struct Weather {
    lamps: [Lamp; 2],
    ambient: Option<Curve>,
    fog: Option<Curve>,
    env: Vec<(f32, String)>,
}

impl Weather {
    pub fn read(t: &Timeline) -> Weather {
        let curve = |i: Option<u32>| Curve::parse(t.curves.get(i? as usize)?);
        let mut w = Weather::default();
        for clip in &t.clips {
            let p = Bytes(clip.data.get(8..).unwrap_or_default());
            let lamp = if clip.actor.starts_with("main") {
                Some(0)
            } else if clip.actor.starts_with("sub") {
                Some(1)
            } else {
                None
            };
            let kind = clip
                .kind
                .trim_start_matches("LayRapture")
                .trim_start_matches("Lay");
            match (kind, lamp) {
                ("DirectionalLightClip", Some(i)) => {
                    w.lamps[i].color = curve(p.u16(0x12).map(u32::from));
                }
                ("SunMoonClip", Some(i)) => w.lamps[i].path = Path::read(p),
                ("AmbientLightClip", _) => w.ambient = curve(p.u16(0x12).map(u32::from)),
                ("FogParamClip", _) => w.fog = curve(p.u32(0x0c)),
                ("EnvMapClip", _) => w.env = env_keys(p).unwrap_or_default(),
                _ => {}
            }
        }
        w
    }

    // The light at `hour`, 0 to 24. What the weather doesn't say keeps its plain value.
    pub fn at(&self, hour: f32) -> Light {
        let day = (hour / 24.0).rem_euclid(1.0);
        let frame = day * FRAMES_PER_DAY;
        let mut light = Light::default();
        for (i, lamp) in self.lamps.iter().enumerate() {
            if let Some(path) = &lamp.path {
                light.directions[i] = path.direction(day);
            }
            if let Some(c) = lamp
                .color
                .as_ref()
                .and_then(|c| c.values("Color", 3, frame))
            {
                light.colors[i] = c;
            }
        }
        if let Some(c) = self
            .ambient
            .as_ref()
            .and_then(|c| c.values("Color", 3, frame))
        {
            light.ambient = c;
        }
        if let Some(fog) = &self.fog {
            if let Some(f) = fog.values("Fog", 0, frame) {
                light.fog = f;
            }
            if let Some([amount, r, g, b]) = fog.values("Color", 3, frame) {
                light.fog_color = [r, g, b, amount];
            }
        }
        light
    }

    // The environment map in use at `hour`: the last one keyed at or before it.
    pub fn env_map(&self, hour: f32) -> Option<&str> {
        let frame = (hour / 24.0).rem_euclid(1.0) * FRAMES_PER_DAY;
        self.env
            .iter()
            .take_while(|(f, _)| *f <= frame)
            .last()
            .or(self.env.first())
            .map(|(_, name)| name.as_str())
    }
}

fn env_keys(p: Bytes) -> Option<Vec<(f32, String)>> {
    let name = p.text(0x10, 32)?;
    let mut at = 0x10 + name.len() + 1;
    let count = (p.u32(at)? as usize).min(MAX_ENV_KEYS);
    at += 4;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let frame = p.u32(at)? as f32;
        let name = p.text(at + 4, 32)?;
        at += 4 + name.len() + 1;
        out.push((frame, name));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xiv::{curve, timeline};

    fn region_row(id: u32, name: &str) -> Vec<u8> {
        let mut row = vec![0u8; 0x30];
        row[8..12].copy_from_slice(&id.to_le_bytes());
        row[16..16 + name.len()].copy_from_slice(name.as_bytes());
        row
    }

    #[test]
    fn a_zone_uses_its_regions_clear_weather() {
        let mut table = b"RegionResourceData\0".to_vec();
        table.resize(0x10, 0);
        for (id, name) in [
            (1, "sea_s0"),
            (0x10, "wtr_fine"),
            (0x11, "wtr_rain"),
            (0x20, "sea_s0_fld01"),
            (0x30, "wtr_fine"),
            (0x40, "roc_r0_fld01"),
        ] {
            table.extend(region_row(id, name));
        }
        assert_eq!(weather_layout(&table, 0x20), Some(0x10));
        assert_eq!(weather_layout(&table, 0x40), Some(0x30));
        assert_eq!(weather_layout(&table, 0x99), None);
        assert_eq!(weather_layout(b"Nonsense", 0x20), None);
    }

    fn clip(words: &[u32], tail: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; 4];
        for w in words {
            out.extend(w.to_le_bytes());
        }
        out.extend(tail);
        out
    }

    fn sun(start: u32) -> Vec<u8> {
        let deg = |d: f32| d.to_bits();
        clip(
            &[0, 0, 2, deg(90.0), deg(225.0), deg(90.0), deg(10.0), start],
            &[],
        )
    }

    #[test]
    fn the_sun_is_overhead_at_noon_and_low_at_six() {
        let data = timeline::tests::file("LayRaptureSunMoonClip", "main_lght_00", &[sun(0)], &[]);
        let w = Weather::read(&timeline::parse(&data).unwrap());
        let noon = w.at(12.0).directions[0];
        assert!(noon.abs_diff_eq(Vec3::NEG_Y, 1e-4), "{noon}");
        let six = w.at(6.0).directions[0];
        assert!(six.y.abs() < 1e-4, "{six}");
        // The other light was not in the file, so it keeps its plain direction.
        assert_eq!(w.at(12.0).directions[1], Light::default().directions[1]);
    }

    #[test]
    fn light_colours_come_from_their_curve() {
        let color = curve::tests::file(&[
            &curve::tests::constant(0.5),
            &curve::tests::constant(0.5),
            &curve::tests::constant(0.5),
            &curve::tests::keys(&[[0.0, 0.0, 0.0, 0.0], [240.0, 2.4, 0.0, 0.0]]),
            &curve::tests::constant(1.0),
            &curve::tests::constant(2.0),
        ]);
        let light = clip(&[0, 0, 0, 0, 1 << 16], &[]);
        let data = timeline::tests::file(
            "LayRaptureDirectionalLightClip",
            "main_lght_00",
            &[light],
            &[Vec::new(), color],
        );
        let w = Weather::read(&timeline::parse(&data).unwrap());
        let [r, g, b] = w.at(12.0).colors[0];
        assert!(
            (r - 1.2).abs() < 1e-4 && (g - 1.0).abs() < 1e-6 && (b - 2.0).abs() < 1e-6,
            "{r} {g} {b}"
        );
    }

    #[test]
    fn the_environment_map_is_the_last_one_keyed() {
        let mut tail = b"envmap_00\0".to_vec();
        tail.extend(3u32.to_le_bytes());
        for (frame, name) in [(0u32, "night"), (60, "dawn"), (100, "day")] {
            tail.extend(frame.to_le_bytes());
            tail.extend(name.as_bytes());
            tail.push(0);
        }
        let env = clip(&[0, 0, 0, 0], &tail);
        let data = timeline::tests::file("LayEnvMapClip", "envmap_00", &[env], &[]);
        let w = Weather::read(&timeline::parse(&data).unwrap());
        assert_eq!(w.env_map(3.0), Some("night"));
        assert_eq!(w.env_map(9.0), Some("dawn"));
        assert_eq!(w.env_map(12.0), Some("day"));
    }
}
