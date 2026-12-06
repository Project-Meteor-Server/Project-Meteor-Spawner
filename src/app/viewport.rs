// The 3D view: camera input and mouse editing. What floats over it is overlay.rs.

use super::{loading_card, App, Drag, LabelKind, Tool, HANDLE_PX};
use crate::camera::{Camera, Move};
use crate::gfx::{Draw, Globals};
use crate::ground::Ground;
use crate::regions::{closest_on_segment, point_in_polygon, round2, Num};
use crate::theme::{self, motion};
use crate::under::{self, Handle};
use eframe::egui_wgpu;
use egui::{CornerRadius, Key, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use glam::Vec3;

// Where the view sits in the window, for turning world points into window points and back.
#[derive(Clone, Copy)]
pub(super) struct View {
    pub(super) rect: Rect,
    aspect: f32,
}

impl View {
    pub(super) fn screen(self, camera: &Camera, p: Vec3) -> Option<Pos2> {
        let [x, y] = camera.project(p, self.aspect)?;
        Some(self.rect.min + Vec2::new(x * self.rect.width(), y * self.rect.height()))
    }

    fn fraction(self, p: Pos2) -> [f32; 2] {
        let d = p - self.rect.min;
        [d.x / self.rect.width(), d.y / self.rect.height()]
    }
}

fn wheel_steps(ui: &Ui) -> f32 {
    // Whole wheel steps from the events; the smoothed delta would count one step many times.
    ui.input(|i| {
        i.events
            .iter()
            .map(|e| match e {
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta,
                    ..
                } => delta.y / 40.0,
                egui::Event::MouseWheel { delta, .. } => delta.y,
                _ => 0.0,
            })
            .sum()
    })
}

impl App {
    pub(super) fn viewport(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let view = View {
            rect,
            aspect: rect.width() / rect.height().max(1.0),
        };

        self.advance_flight(ui.ctx());
        self.steer(ui, &response);
        let ground = self.ground.clone();
        match &ground {
            Some(ground) => self.sync_anchors(ground),
            None => self.anchors = None,
        }
        self.pointer(ui, &response, view);
        if self.scene_stale {
            self.scene_stale = false;
            self.sync_scene();
        }

        ui.painter().rect_filled(rect, 0.0, theme::SURFACE_2);
        if let Some(ground) = ground {
            // The press or drag just handled may have changed the region or its shape.
            self.sync_anchors(&ground);
            self.draw_scene(ui, &ground, view);
            self.paint_draft_preview(ui, view);
            self.paint_labels(ui, view);
            self.paint_handles(ui, view);
        }
        self.paint_speed(ui, rect);
        self.paint_readout(ui, rect);
        self.selection_bar(ui, rect);
        let loading = motion::toggle(
            ui.ctx(),
            ui.scope_id().with("loading-shown"),
            self.loading.is_some(),
            motion::STATE,
        );
        if loading > 0.0 {
            loading_card(ui, rect, &self.card, loading);
        }
    }

    fn advance_flight(&mut self, ctx: &egui::Context) {
        let Some(flight) = &mut self.flight else {
            return;
        };
        let secs = motion::time(ctx, motion::MOVE);
        let now = ctx.input(|i| i.time);
        let start = *flight.start.get_or_insert(now);
        let t = if secs > 0.0 {
            ((now - start) / f64::from(secs)).min(1.0) as f32
        } else {
            1.0
        };
        self.camera
            .set_pose(flight.from.toward(flight.to, motion::ease(t)));
        if t < 1.0 {
            ctx.request_repaint();
        } else {
            self.flight = None;
        }
    }

    fn steer(&mut self, ui: &Ui, response: &egui::Response) {
        if response.dragged_by(egui::PointerButton::Secondary)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            let d = response.drag_delta();
            self.flight = None;
            self.camera.look(d.x, d.y);
        }
        if response.hovered() {
            let steps = wheel_steps(ui);
            if steps != 0.0 {
                self.camera.adjust_speed(steps.clamp(-3.0, 3.0));
                self.prefs.speed = self.camera.speed;
            }
        }
        if ui.ctx().text_edit_focused() || self.confirm.is_some() || self.picking() {
            return;
        }
        let stuck = &mut self.stuck_keys;
        let m = ui.input(|i| {
            if i.modifiers.command {
                stuck.extend(i.keys_down.iter().copied());
                return Move::default();
            }
            stuck.retain(|k| i.keys_down.contains(k) && !i.key_pressed(*k));
            let down = |k: Key| i.key_down(k) && !stuck.contains(&k);
            let axis = |pos: Key, neg: Key| (i32::from(down(pos)) - i32::from(down(neg))) as f32;
            Move {
                forward: axis(Key::W, Key::S),
                right: axis(Key::D, Key::A),
                up: axis(Key::E, Key::Q),
                boost: i.modifiers.shift,
            }
        });
        if m.forward != 0.0 || m.right != 0.0 || m.up != 0.0 {
            self.flight = None;
            self.camera.fly(ui.input(|i| i.stable_dt).min(0.1), m);
            ui.ctx().request_repaint();
        }
    }

    fn draw_scene(&self, ui: &Ui, ground: &Ground, view: View) {
        let look = self.camera.look_dir();
        let pixels = view.rect.size() * ui.ctx().pixels_per_point();
        let eye = self.camera.pos;
        let globals = Globals {
            view_proj: self.camera.view_proj(view.aspect).to_cols_array_2d(),
            eye: [eye.x, eye.y, eye.z, 0.0],
            light: [-look.x * 0.3 + 0.35, 1.0, -look.z * 0.3 + 0.25, 0.0],
            height: [ground.min[1], ground.max[1], 0.0, 0.0],
            viewport: [pixels.x, pixels.y, 0.0, 0.0],
        };
        let shown = motion::toggle(
            ui.ctx(),
            ui.scope_id().with("navmesh-shown"),
            self.prefs.navmesh && self.navmesh > 0,
            motion::STATE,
        );
        self.with_gfx(|g| {
            g.set_navmesh_shown(&self.rs.device, &self.rs.queue, shown);
            g.set_globals(&self.rs.queue, &globals);
            g.set_frame(&self.rs.queue, &self.camera, view.aspect, pixels.y);
        });
        ui.painter()
            .add(egui_wgpu::Callback::new_paint_callback(view.rect, Draw));
    }

    fn pointer(&mut self, ui: &Ui, response: &egui::Response, view: View) {
        let pos = response
            .hover_pos()
            .or_else(|| response.interact_pointer_pos());
        let (Some(ground), Some(pos)) = (self.ground.clone(), pos.filter(|_| self.doc.is_some()))
        else {
            self.hover = None;
            self.handle = None;
            self.read_under(None);
            return;
        };
        let [fx, fy] = view.fraction(pos);
        let (origin, dir) = self.camera.ray(fx, fy, view.aspect);
        let hit = ground.raycast(origin.into(), dir.into()).map(Vec3::from);
        self.hover = hit.filter(|_| self.tool == Tool::Draw);
        self.handle = self.handle_under(pos, view);
        self.read_under(hit);

        if response.dragged_by(egui::PointerButton::Primary) {
            if let Some(hit) = hit {
                self.drag_to(hit);
            }
        }
        if response.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            self.drag = None;
        }
        if response.double_clicked() && self.tool == Tool::Select {
            // On a handle the two presses have done their work already.
            if let Some(hit) = hit.filter(|_| self.handle.is_none()) {
                self.insert_point(hit, hit.distance(origin));
            }
            return;
        }
        if !(response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed())) {
            return;
        }
        match self.tool {
            Tool::Draw => self.press_draw(pos, hit, view),
            Tool::Select => {
                let modifiers = ui.input(|i| i.modifiers);
                if !self.press_handle(hit, modifiers) {
                    self.select_under(hit);
                }
            }
        }
    }

    fn drag_to(&mut self, hit: Vec3) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        let at = [f64::from(hit.x), f64::from(hit.z)];
        match &mut drag {
            Drag::Vertex { id, index } => {
                let index = *index;
                self.edit_region(id, false, |r| {
                    if let Some(p) = r.polygon.get_mut(index) {
                        *p = [Num(round2(at[0])), Num(round2(at[1]))];
                    }
                });
            }
            Drag::Move { id, last } => {
                let (dx, dz) = (at[0] - last[0], at[1] - last[1]);
                *last = at;
                self.edit_region(id, false, |r| {
                    for p in &mut r.polygon {
                        *p = [Num(round2(p[0].0 + dx)), Num(round2(p[1].0 + dz))];
                    }
                });
            }
        }
        self.drag = Some(drag);
    }

    // Adds a corner on the selected region's nearest edge, if the click was close to one.
    fn insert_point(&mut self, hit: Vec3, distance: f32) {
        let Some(r) = self.selected_region() else {
            return;
        };
        let (id, poly) = (r.id.clone(), r.points());
        let at = [f64::from(hit.x), f64::from(hit.z)];
        let nearest = (0..poly.len())
            .map(|i| {
                (
                    i,
                    closest_on_segment(at, poly[i], poly[(i + 1) % poly.len()]),
                )
            })
            .min_by(|a, b| a.1 .1.total_cmp(&b.1 .1));
        // Farther away, a click is less exact, so the edge may be farther from it.
        let reach = (f64::from(distance) * 0.02).max(2.0);
        if let Some((i, (point, d2))) = nearest {
            if d2 < reach * reach {
                let corner = [Num(round2(point[0])), Num(round2(point[1]))];
                self.edit_region(&id, true, |r| r.polygon.insert(i + 1, corner));
            }
        }
    }

    fn press_draw(&mut self, pos: Pos2, hit: Option<Vec3>, view: View) {
        if self.draft.len() >= 3 {
            let first = view.screen(&self.camera, self.draft[0]);
            if first.is_some_and(|p| p.distance(pos) < HANDLE_PX * 1.5) {
                self.finish_draft();
                return;
            }
        }
        if let Some(hit) = hit {
            self.draft.push(hit);
            self.scene_stale = true;
        }
    }

    // Starts a drag, adds a corner or removes one on the selected region. False if the press was
    // not on it.
    fn press_handle(&mut self, hit: Option<Vec3>, modifiers: egui::Modifiers) -> bool {
        let Some(r) = self.selected_region() else {
            return false;
        };
        let (id, poly) = (r.id.clone(), r.points());
        match self.handle {
            Some(Handle::Corner(index)) => {
                if !modifiers.alt {
                    self.record();
                    self.drag = Some(Drag::Vertex { id, index });
                } else if poly.len() > 3 {
                    self.edit_region(&id, true, |r| {
                        r.polygon.remove(index);
                    });
                    self.handle = None;
                }
                return true;
            }
            // The new corner is held at once, so the same press can drag it into place.
            Some(Handle::Edge(edge)) if !modifiers.alt && !modifiers.shift => {
                if let Some(middle) = under::edge_middle(&poly, edge) {
                    let corner = [Num(round2(middle[0])), Num(round2(middle[1]))];
                    let index = edge + 1;
                    self.edit_region(&id, true, |r| r.polygon.insert(index, corner));
                    self.drag = Some(Drag::Vertex { id, index });
                    self.handle = Some(Handle::Corner(index));
                    return true;
                }
            }
            _ => {}
        }
        let Some(hit) = hit.filter(|_| modifiers.shift) else {
            return false;
        };
        let last = [f64::from(hit.x), f64::from(hit.z)];
        if !point_in_polygon(last[0], last[1], &poly) {
            return false;
        }
        self.record();
        self.drag = Some(Drag::Move { id, last });
        true
    }

    fn select_under(&mut self, hit: Option<Vec3>) {
        let Some(hit) = hit else { return };
        let regions = self.doc.as_ref().map_or(&[][..], |d| &d.regions);
        let under = under::region_at(regions, f64::from(hit.x), f64::from(hit.z));
        self.select(under.map(|i| regions[i].id.clone()));
    }

    fn paint_draft_preview(&self, ui: &Ui, view: View) {
        let Some(hover) = self.hover else { return };
        let Some(at) = view.screen(&self.camera, hover) else {
            return;
        };
        let painter = ui.painter_at(view.rect);
        let stroke = Stroke::new(1.5, theme::MENTION.gamma_multiply(0.7));
        let ends = [
            self.draft.last(),
            self.draft.first().filter(|_| self.draft.len() >= 2),
        ];
        for end in ends.into_iter().flatten() {
            if let Some(from) = view.screen(&self.camera, *end) {
                painter.line_segment([from, at], stroke);
            }
        }
        painter.circle_filled(at, 3.0, theme::TEXT_STRONG.gamma_multiply(0.7));
    }

    fn paint_labels(&self, ui: &Ui, view: View) {
        let painter = ui.painter_at(view.rect);
        for label in &self.labels {
            if label.pos.distance(self.camera.pos) > label.range {
                continue;
            }
            let Some(at) = view.screen(&self.camera, label.pos) else {
                continue;
            };
            let (bg, fg) = match label.kind {
                LabelKind::Plain => (theme::LABEL_BG, theme::TEXT),
                LabelKind::Selected => (theme::ACCENT, theme::ACCENT_INK),
                LabelKind::Nm => (theme::LABEL_NM_BG, theme::MENTION),
                LabelKind::Legacy => (theme::LABEL_LEGACY_BG, theme::LINK),
                LabelKind::LegacyOwn => (theme::TEXT_STRONG, theme::ACCENT_INK),
            };
            let font = egui::FontId::proportional(theme::FS_XS);
            let galley = painter.layout_no_wrap(label.text.clone(), font, fg);
            let size = galley.size() + Vec2::new(12.0, 4.0);
            let bubble = Rect::from_min_size(egui::pos2(at.x - size.x / 2.0, at.y - size.y), size);
            painter.rect_filled(bubble, CornerRadius::same(4), bg);
            painter.galley(bubble.min + Vec2::new(6.0, 2.0), galley, fg);
        }
    }

    // The fly speed, which the wheel changes.
    fn paint_speed(&self, ui: &Ui, rect: Rect) {
        let painter = ui.painter_at(rect);
        let text = format!("speed {}", self.camera.speed.round());
        let galley = painter.layout_no_wrap(text, theme::mono(theme::FS_XS), theme::TEXT_MUTED);
        let size = galley.size() + Vec2::new(12.0, 6.0);
        let chip = Rect::from_min_size(rect.min + Vec2::splat(12.0), size);
        painter.rect_filled(chip, CornerRadius::same(4), theme::LABEL_BG);
        painter.galley(chip.min + Vec2::new(6.0, 3.0), galley, theme::TEXT_MUTED);
    }

    pub(super) fn set_tool(&mut self, tool: Tool) {
        if tool == Tool::Select {
            self.draft.clear();
        }
        self.tool = tool;
        self.scene_stale = true;
    }
}
