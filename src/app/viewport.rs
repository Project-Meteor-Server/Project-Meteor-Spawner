// The 3D view: camera input, mouse editing, and what floats over it.

use super::{floating, loading_card, App, Drag, LabelKind, Tool, HANDLE_PX, MOD};
use crate::camera::{Camera, Move};
use crate::gfx::{Draw, Globals};
use crate::ground::Ground;
use crate::regions::{closest_on_segment, point_in_polygon, polygon_area, round2, Num};
use crate::theme::{self, icon, motion};
use eframe::egui_wgpu;
use egui::{Align2, CornerRadius, Key, Margin, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use glam::Vec3;

const SELECT_TIP: &str = "Select: click a region. Drag a handle to move a point, Shift-drag to \
                          move the region, double-click an edge to add a point, Alt-click a \
                          handle to remove it.";
const DRAW_NEEDS_CLASS: &str = "Pick an actor class to draw a region";
const DRAW_KEYS: &str = "Click to add · Enter or first point closes · Backspace undoes a point · \
                         Esc cancels";

// Where the view sits in the window, for turning world points into window points and back.
#[derive(Clone, Copy)]
struct View {
    rect: Rect,
    aspect: f32,
}

impl View {
    fn screen(self, camera: &Camera, p: Vec3) -> Option<Pos2> {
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
        self.pointer(ui, &response, view);
        if self.scene_stale {
            self.scene_stale = false;
            self.sync_scene();
        }

        ui.painter().rect_filled(rect, 0.0, theme::SURFACE_2);
        if let Some(ground) = self.ground.clone() {
            self.draw_scene(ui, &ground, view);
            self.paint_draft_preview(ui, view);
            self.paint_labels(ui, view);
        }
        self.toolbar(ui, rect);
        let ctx = ui.ctx().clone();
        let drawing = motion::toggle(
            &ctx,
            ui.scope_id().with("drawing"),
            self.tool == Tool::Draw,
            motion::STATE,
        );
        if drawing > 0.0 {
            self.draw_hint(ui, rect, drawing);
        }
        let loading = motion::toggle(
            &ctx,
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
        if ui.ctx().text_edit_focused() || self.confirm.is_some() {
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
        let Some(ground) = self.ground.clone() else {
            return;
        };
        let pos = response
            .hover_pos()
            .or_else(|| response.interact_pointer_pos());
        let Some(pos) = pos.filter(|_| self.doc.is_some()) else {
            self.hover = None;
            return;
        };
        let [fx, fy] = view.fraction(pos);
        let (origin, dir) = self.camera.ray(fx, fy, view.aspect);
        let hit = ground.raycast(origin.into(), dir.into()).map(Vec3::from);
        self.hover = hit.filter(|_| self.tool == Tool::Draw);

        if response.dragged_by(egui::PointerButton::Primary) {
            if let Some(hit) = hit {
                self.drag_to(hit);
            }
        }
        if response.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            self.drag = None;
        }
        if response.double_clicked() && self.tool == Tool::Select {
            if let Some(hit) = hit {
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
                if !self.press_handle(&ground, pos, hit, view, modifiers) {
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

    // Starts a drag or removes a corner on the selected region. False if the press was not on it.
    fn press_handle(
        &mut self,
        ground: &Ground,
        pos: Pos2,
        hit: Option<Vec3>,
        view: View,
        modifiers: egui::Modifiers,
    ) -> bool {
        let Some(r) = self.selected_region() else {
            return false;
        };
        let (id, poly) = (r.id.clone(), r.points());
        let handle = poly
            .iter()
            .enumerate()
            .filter_map(|(i, &p)| {
                let at = view.screen(&self.camera, Self::vertex_pos(ground, r, p))?;
                Some((i, at.distance(pos)))
            })
            .filter(|(_, d)| *d < HANDLE_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((index, _)) = handle {
            if !modifiers.alt {
                self.record();
                self.drag = Some(Drag::Vertex { id, index });
            } else if poly.len() > 3 {
                self.edit_region(&id, true, |r| {
                    r.polygon.remove(index);
                });
            }
            return true;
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

    // Where regions overlap, the smallest one under the click wins.
    fn select_under(&mut self, hit: Option<Vec3>) {
        let Some(hit) = hit else { return };
        let (x, z) = (f64::from(hit.x), f64::from(hit.z));
        let under = self.doc.as_ref().and_then(|d| {
            d.regions
                .iter()
                .map(|r| (r, r.points()))
                .filter(|(_, poly)| point_in_polygon(x, z, poly))
                .min_by(|a, b| polygon_area(&a.1).total_cmp(&polygon_area(&b.1)))
                .map(|(r, _)| r.id.clone())
        });
        self.select(under);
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

    fn toolbar(&mut self, ui: &Ui, rect: Rect) {
        egui::Area::new(ui.scope_id().with("toolbar"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(egui::pos2(rect.center().x, rect.top() + 12.0))
            .show(ui.ctx(), |ui| {
                floating().inner_margin(Margin::same(4)).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.horizontal(|ui| self.toolbar_buttons(ui));
                });
            });
    }

    fn toolbar_buttons(&mut self, ui: &mut Ui) {
        let divider = |ui: &mut Ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 28.0), Sense::hover());
            let stroke = Stroke::new(1.0, theme::LINE_STRONG);
            ui.painter()
                .vline(r.center().x, r.y_range().shrink(6.0), stroke);
        };
        let picked = self.picked_class().map(|c| c.name.clone());

        if theme::icon_button(ui, icon::SELECT, self.tool == Tool::Select, true)
            .on_hover_text(SELECT_TIP)
            .clicked()
        {
            self.set_tool(Tool::Select);
        }
        let tip = picked.as_ref().map_or_else(
            || DRAW_NEEDS_CLASS.to_owned(),
            |name| format!("Draw a {name} region (R)"),
        );
        if theme::icon_button(ui, icon::DRAW, self.tool == Tool::Draw, picked.is_some())
            .on_hover_text(tip)
            .on_disabled_hover_text(DRAW_NEEDS_CLASS)
            .clicked()
        {
            self.set_tool(Tool::Draw);
        }
        divider(ui);
        if theme::icon_button(ui, icon::UNDO, false, !self.history.is_empty())
            .on_hover_text(format!("Undo ({MOD}Z)"))
            .clicked()
        {
            self.undo();
        }
        if theme::icon_button(ui, icon::FRAME, false, self.selected.is_some())
            .on_hover_text("Frame selected region (F)")
            .clicked()
        {
            if let Some(id) = self.selected.clone() {
                self.frame_region(&id);
            }
        }
        divider(ui);
        let legacy = self.catalog.legacy.get(&self.zone_id).map_or(0, Vec::len);
        let tip = format!(
            "Legacy spawn points ({legacy} in this zone; the selected region's own are white)"
        );
        if theme::icon_button(ui, icon::LEGACY, self.prefs.legacy, legacy > 0)
            .on_hover_text(tip)
            .on_disabled_hover_text("No legacy spawn points in this zone")
            .clicked()
        {
            self.prefs.legacy = !self.prefs.legacy;
            self.scene_stale = true;
        }
        let tip = format!(
            "Where monsters can reach ({} triangles). Water is blue; red is ground the game \
             would draw a monster off, so monsters keep off it",
            self.navmesh
        );
        if theme::icon_button(ui, icon::NAVMESH, self.prefs.navmesh, self.navmesh > 0)
            .on_hover_text(tip)
            .on_disabled_hover_text("No navmesh for this zone yet")
            .clicked()
        {
            self.prefs.navmesh = !self.prefs.navmesh;
        }
        divider(ui);
        ui.label(
            RichText::new(format!("speed {}", self.camera.speed.round()))
                .font(theme::mono(theme::FS_XS))
                .color(theme::TEXT_FAINT),
        );
        ui.add_space(4.0);
    }

    pub(super) fn set_tool(&mut self, tool: Tool) {
        if tool == Tool::Select {
            self.draft.clear();
        }
        self.tool = tool;
        self.scene_stale = true;
    }

    fn draw_hint(&self, ui: &Ui, rect: Rect, shown: f32) {
        let name = self.picked_class().map_or("", |c| c.name.as_str());
        let n = self.draft.len();
        let plural = if n == 1 { "" } else { "s" };
        let styled = |t: String, color| RichText::new(t).size(theme::FS_SM).color(color);
        egui::Area::new(ui.scope_id().with("draw-hint"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(
                rect.center().x,
                rect.bottom() - 12.0 + (1.0 - shown) * motion::RISE,
            ))
            .show(ui.ctx(), |ui| {
                ui.multiply_opacity(shown);
                let frame = floating().inner_margin(Margin::symmetric(12, 6));
                frame.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(styled("Drawing".into(), theme::TEXT_MUTED));
                        ui.label(styled(name.into(), theme::MENTION));
                        let keys = format!(": {n} point{plural}. {DRAW_KEYS}");
                        ui.label(styled(keys, theme::TEXT_MUTED));
                    });
                });
            });
    }
}
