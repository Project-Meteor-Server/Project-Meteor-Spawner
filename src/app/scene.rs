// Turns the open zone's regions into what the 3D view draws: fill, outlines, dots and labels.

use super::{App, Draped, Label, LabelKind, Tool, HANDLE_PX};
use crate::drape;
use crate::gfx::{Fill, PointInstance, Segment};
use crate::ground::Ground;
use crate::regions::{self, centroid, Region};
use crate::theme;
use eframe::egui_wgpu::wgpu;
use glam::Vec3;
use std::collections::HashMap;

const MAX_PREVIEW_PER_REGION: usize = 12;
const LEGACY_LABEL_HEIGHT: f32 = 10.0;
// Lines and handles sit a little above the ground so it doesn't swallow them.
const LIFT: f32 = 0.35;

#[derive(Default)]
struct Shapes {
    fills: Vec<Fill>,
    fill_colors: Vec<[f32; 4]>,
    lines: Vec<Segment>,
    points: Vec<PointInstance>,
    labels: Vec<Label>,
}

fn rgba(c: [f32; 3], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], a]
}

fn level_range(lo: u32, hi: u32) -> String {
    if lo == hi {
        lo.to_string()
    } else {
        format!("{lo}–{hi}")
    }
}

fn ground_y(ground: &Ground, x: f32, z: f32, hint: Option<f32>) -> f32 {
    ground.height_at(x, z, hint).or(hint).unwrap_or(0.0)
}

fn push_path(
    out: &mut Vec<Segment>,
    path: &[[f32; 3]],
    width: f32,
    color: [f32; 4],
    dash: Option<(f32, f32)>,
) {
    let (on, off) = dash.unwrap_or((1.0, 0.0));
    let mut along = 0.0;
    for pair in path.windows(2) {
        let length = Vec3::from(pair[0]).distance(Vec3::from(pair[1]));
        out.push(Segment {
            a: pair[0],
            width,
            b: pair[1],
            along,
            color,
            dash: [on, off, length, 0.0],
        });
        along += length;
    }
}

fn drape_region(device: &wgpu::Device, ground: &Ground, r: &Region, poly: &[[f64; 2]]) -> Draped {
    let band = r.band();
    let corners: Vec<[f32; 3]> = poly
        .iter()
        .map(|&p| App::vertex_pos(ground, r, p).into())
        .collect();
    let triangles = drape::fill(ground, poly, band.map(|b| [b[0] as f32, b[1] as f32]));
    Draped {
        fill: Fill::new(device, &triangles),
        outline: drape::path(ground, &corners, true),
        polygon: poly.to_vec(),
        band,
    }
}

fn region_shapes(r: &Region, draped: &Draped, on: bool, out: &mut Shapes) {
    if let Some(fill) = &draped.fill {
        let tint = theme::class_rgb(r.actor_class_id, 0.55);
        out.fills.push(fill.clone());
        out.fill_colors.push(rgba(tint, if on { 0.5 } else { 0.3 }));
    }
    let (width, edge) = if on {
        (2.5, theme::rgb(theme::ACCENT))
    } else {
        (1.75, theme::class_rgb(r.actor_class_id, 0.75))
    };
    push_path(
        &mut out.lines,
        &draped.outline,
        width,
        rgba(edge, 1.0),
        None,
    );
    if !r.nm.is_empty() {
        let gold = rgba(theme::rgb(theme::MENTION), 1.0);
        push_path(&mut out.lines, &draped.outline, 2.0, gold, Some((1.6, 1.2)));
    }
}

// Dots where mobs could stand, and the region's name tag.
fn region_markers(ground: &Ground, r: &Region, poly: &[[f64; 2]], on: bool, out: &mut Shapes) {
    let hint = r.y_hint().map(|y| y as f32);
    let dot = rgba(theme::class_rgb(r.actor_class_id, 0.7), 1.0);
    let count = (r.max_up.max(1) as usize).min(MAX_PREVIEW_PER_REGION);
    for s in regions::sample_points(r, count) {
        let (x, z) = (s.x as f32, s.z as f32);
        out.points.push(PointInstance {
            pos: [x, ground_y(ground, x, z, hint) + 0.5, z],
            size: 3.5,
            color: dot,
        });
    }
    let c = centroid(poly);
    let (x, z) = (c[0] as f32, c[1] as f32);
    let nm = if r.nm.is_empty() {
        String::new()
    } else {
        format!(" · {} NM", r.nm.len())
    };
    out.labels.push(Label {
        text: format!(
            "{} ×{} · Lv {}{nm}",
            r.name,
            r.max_up,
            level_range(r.min_level, r.max_level)
        ),
        pos: Vec3::new(x, ground_y(ground, x, z, hint) + 5.0, z),
        kind: if on {
            LabelKind::Selected
        } else {
            LabelKind::Plain
        },
        range: if on { 5000.0 } else { 700.0 },
    });
}

// The selected region's corner handles and its NM lottery, set out in a ring at the middle.
fn selected_markers(ground: &Ground, r: &Region, poly: &[[f64; 2]], out: &mut Shapes) {
    let hint = r.y_hint().map(|y| y as f32);
    let c = centroid(poly);
    let gold = rgba(theme::rgb(theme::MENTION), 1.0);
    for (i, n) in r.nm.iter().enumerate() {
        let turn = i as f32 / r.nm.len() as f32 * std::f32::consts::TAU;
        let (x, z) = (
            c[0] as f32 + turn.cos() * 3.0,
            c[1] as f32 + turn.sin() * 3.0,
        );
        let y = ground_y(ground, x, z, hint);
        out.points.push(PointInstance {
            pos: [x, y + 0.5, z],
            size: 5.5,
            color: gold,
        });
        out.labels.push(Label {
            text: format!("{} {}%", n.name, (n.chance.0 * 1000.0).round() / 10.0),
            pos: Vec3::new(x, y + 3.0, z),
            kind: LabelKind::Nm,
            range: 5000.0,
        });
    }
    let accent = rgba(theme::rgb(theme::ACCENT), 1.0);
    out.points.extend(poly.iter().map(|&p| PointInstance {
        pos: App::vertex_pos(ground, r, p).into(),
        size: HANDLE_PX / 2.0,
        color: accent,
    }));
}

impl App {
    pub(super) fn vertex_pos(ground: &Ground, r: &Region, p: [f64; 2]) -> Vec3 {
        let (x, z) = (p[0] as f32, p[1] as f32);
        let hint = r.y_hint().map(|y| y as f32);
        Vec3::new(x, ground_y(ground, x, z, hint) + LIFT, z)
    }

    pub(super) fn sync_scene(&mut self) {
        let mut shapes = Shapes::default();
        let mut draped: HashMap<String, Draped> = std::mem::take(&mut self.draped);
        let device = &self.rs.device;
        if let (Some(ground), Some(doc)) = (&self.ground, &self.doc) {
            draped.retain(|id, _| doc.regions.iter().any(|r| &r.id == id));
            for r in &doc.regions {
                let poly = r.points();
                if poly.len() < 3 {
                    continue;
                }
                let on = self.selected.as_deref() == Some(r.id.as_str());
                let entry = draped
                    .entry(r.id.clone())
                    .or_insert_with(|| drape_region(device, ground, r, &poly));
                if entry.polygon != poly || entry.band != r.band() {
                    *entry = drape_region(device, ground, r, &poly);
                }
                region_shapes(r, entry, on, &mut shapes);
                region_markers(ground, r, &poly, on, &mut shapes);
                if on {
                    selected_markers(ground, r, &poly, &mut shapes);
                }
            }
            if self.prefs.legacy {
                self.legacy_markers(ground, &mut shapes);
            }
            if self.tool == Tool::Draw {
                self.draft_shapes(ground, &mut shapes);
            }
        }
        self.draped = draped;
        let Shapes {
            fills,
            fill_colors,
            lines,
            points,
            labels,
        } = shapes;
        self.labels = labels;
        self.with_gfx(|g| {
            g.set_fills(&self.rs.device, &self.rs.queue, fills, &fill_colors);
            g.set_segments(&self.rs.device, &self.rs.queue, &lines);
            g.set_points(&self.rs.device, &self.rs.queue, &points);
        });
    }

    fn legacy_markers(&self, ground: &Ground, out: &mut Shapes) {
        let own = self
            .selected_region()
            .map(Region::source_bnpc_ids)
            .unwrap_or_default();
        let spawns = self.catalog.legacy.get(&self.zone_id);
        for sp in spawns.map(Vec::as_slice).unwrap_or_default() {
            let hot = own.contains(&sp.b);
            let [x, sy, z] = sp.p;
            // Rows placed from map spots have y = 0; the server snaps those to the navmesh.
            let known = sy != 0.0;
            let y = ground.height_at(x, z, known.then_some(sy)).unwrap_or(sy);
            out.points.push(PointInstance {
                pos: [x, y + 0.3, z],
                size: if hot { 6.0 } else { 4.0 },
                color: if hot {
                    rgba(theme::rgb(theme::TEXT_STRONG), 1.0)
                } else {
                    rgba(theme::rgb(theme::LINK), 0.95)
                },
            });
            let name = self
                .catalog
                .class(sp.c)
                .map_or_else(|| sp.c.to_string(), |c| c.name.clone());
            out.labels.push(Label {
                text: format!(
                    "{name} Lv {} · #{}{}",
                    level_range(sp.lv[0], sp.lv[1]),
                    sp.b,
                    if known { "" } else { " · y?" }
                ),
                pos: Vec3::new(x, y + LEGACY_LABEL_HEIGHT, z),
                kind: if hot {
                    LabelKind::LegacyOwn
                } else {
                    LabelKind::Legacy
                },
                range: if hot { 900.0 } else { 300.0 },
            });
        }
    }

    // The points placed so far. The stretch to the pointer is drawn flat over the view instead,
    // so moving the mouse doesn't rebuild the scene.
    fn draft_shapes(&self, ground: &Ground, out: &mut Shapes) {
        let lift = Vec3::new(0.0, LIFT, 0.0);
        let path: Vec<[f32; 3]> = self.draft.iter().map(|p| (*p + lift).into()).collect();
        let gold = rgba(theme::rgb(theme::MENTION), 1.0);
        for (i, &pos) in path.iter().enumerate() {
            out.points.push(PointInstance {
                pos,
                size: HANDLE_PX / 2.0,
                color: if i == 0 {
                    rgba(theme::rgb(theme::SUCCESS), 1.0)
                } else {
                    gold
                },
            });
        }
        push_path(
            &mut out.lines,
            &drape::path(ground, &path, false),
            2.0,
            gold,
            None,
        );
    }
}
