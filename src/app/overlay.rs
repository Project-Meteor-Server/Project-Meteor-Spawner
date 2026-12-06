// What floats over the 3D view: the selected region's edge dots and the tag of the corner under
// the pointer, the bar under the selection, and the Under cursor card. The handles and the card
// are painted flat over the view, so that a hover never rebuilds the scene.

use super::panels::{muted, swatch, whole};
use super::scene::level_range;
use super::viewport::View;
use super::{App, Drag, Tool, HANDLE_PX};
use crate::ground::Ground;
use crate::inspect::capital;
use crate::list;
use crate::navmesh::Footing;
use crate::regions::{Issue, Num, Region};
use crate::theme::{self, icon, motion};
use crate::under::{self, Handle, Spot};
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    pos2, Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Margin, Painter, Pos2, Rect,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};
use glam::Vec3;

// How far from the view's edges its cards and bars keep.
const EDGE: f32 = 12.0;

const READOUT_W: f32 = 300.0;
// The fly speed keeps this much of the view's top edge; a narrower view has no card.
const READOUT_ROOM: f32 = 120.0;
const READOUT_PAD: Vec2 = Vec2::new(12.0, 10.0);
const READOUT_HEAD: f32 = 14.0;
const READOUT_ROW: f32 = 18.0;
const READOUT_GAP: f32 = 5.0;
const READOUT_LABEL: f32 = 52.0;
// A value led by a small mark starts this much further in.
const READOUT_MARK: f32 = 14.0;

// How big a corner and an edge dot are drawn, before the pointer is on them.
const CORNER_R: f32 = 4.0;
const DOT_R: f32 = 3.0;

const BAR_H: f32 = 44.0;
// The view has to be this wide for the bar to fit, and this wide for the region's name too.
const BAR_FROM: f32 = 480.0;
const BAR_NAME_FROM: f32 = 700.0;
const BAR_NAME_W: f32 = 180.0;

// What the navmesh has under the pointer.
#[derive(Clone, Copy)]
enum Surface {
    // There is no navmesh to ask.
    Unknown,
    Off,
    On(Footing),
}

impl Surface {
    // The dot's color when it is filled, and the words beside it.
    fn said(self) -> (Option<Color32>, &'static str) {
        match self {
            Surface::Unknown => (None, "No navmesh yet"),
            Surface::Off => (None, "Off the navmesh"),
            Surface::On(Footing::Walkable) => (Some(theme::ACCENT), "Walkable navmesh"),
            Surface::On(Footing::Water) => (Some(theme::LINK), "Water"),
            Surface::On(Footing::Avoided) => (Some(theme::DANGER), "Ground monsters keep off"),
        }
    }
}

// What the Under cursor card says.
pub(super) struct Readout {
    at: Vec3,
    surface: Surface,
    // The region here: its class, its name, and the corner the pointer is on.
    region: Option<(u32, String, String)>,
    // The nearest legacy spawn: what it is, then how far off. None when the zone has none.
    legacy: Option<(String, String)>,
    // False once the pointer has left the ground.
    live: bool,
}

// Where the selected region's corners and the middles of its edges stand on the ground. Finding
// the ground under each is slow for a region of hundreds of corners, so it is done again only
// when the region's shape changes.
pub(super) struct Anchors {
    id: String,
    polygon: Vec<[Num; 2]>,
    hint: Option<f64>,
    corners: Vec<Vec3>,
    middles: Vec<Vec3>,
}

// The back of a card or tag over the view.
fn hud(painter: &Painter, rect: Rect, radius: u8) {
    painter.rect(
        rect,
        CornerRadius::same(radius),
        theme::HUD_BG,
        Stroke::new(1.0, theme::LINE_STRONG),
        StrokeKind::Inside,
    );
}

// Paints `text` from `at`, its middle at that height, cut short when it and `tail` are wider
// than `room`. The tail comes right after it and is never cut.
fn said(painter: &Painter, at: Pos2, room: f32, text: &str, tail: &str, color: Color32) {
    let font = FontId::proportional(theme::FS_SM);
    let tail = painter.layout_no_wrap(tail.to_owned(), font.clone(), color);
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width((room - tail.size().x).max(0.0));
    let text = painter.layout_job(job);
    let top = |height: f32| at.y - height / 2.0;
    let end = at.x + text.size().x;
    painter.galley(pos2(at.x, top(text.size().y)), text, color);
    painter.galley(pos2(end, top(tail.size().y)), tail, color);
}

// Names the corner at `at`: which one it is, and where it stands.
fn corner_tag(painter: &Painter, view: Rect, at: Pos2, shown: f32, which: &str, place: &str) {
    const PAD: f32 = 8.0;
    let which = painter.layout_no_wrap(
        which.to_owned(),
        FontId::proportional(theme::FS_XS),
        theme::TEXT_STRONG,
    );
    let place = painter.layout_no_wrap(
        place.to_owned(),
        theme::mono(theme::FS_XS),
        theme::TEXT_MUTED,
    );
    let size = Vec2::new(PAD * 3.0 + which.size().x + place.size().x, 22.0);
    // Over the corner, or under it at the top of the view, and inside the view's sides.
    let rise = (1.0 - shown) * motion::RISE;
    let over = at.y - 16.0 - size.y;
    let top = if over < view.top() + 4.0 {
        at.y + 16.0
    } else {
        over
    };
    let half = size.x / 2.0;
    let (left, right) = (view.left() + 4.0 + half, view.right() - 4.0 - half);
    let middle = if left < right {
        at.x.clamp(left, right)
    } else {
        at.x
    };
    let tag = Rect::from_min_size(pos2(middle - half, top + rise), size);
    hud(painter, tag, 4);
    let top = |height: f32| tag.center().y - height / 2.0;
    let end = tag.right() - PAD - place.size().x;
    painter.galley(
        pos2(tag.left() + PAD, top(which.size().y)),
        which,
        theme::TEXT_STRONG,
    );
    painter.galley(pos2(end, top(place.size().y)), place, theme::TEXT_MUTED);
}

// The region's name in the bar, its number after it as the list has it.
fn bar_name(ui: &mut Ui, name: &str, number: Option<&str>) {
    let format = |color| TextFormat {
        font_id: FontId::proportional(theme::FS_NAV),
        color,
        ..Default::default()
    };
    let mut job = LayoutJob::default();
    job.append(name, 0.0, format(theme::TEXT_STRONG));
    if let Some(number) = number {
        job.append(number, 4.0, format(theme::TEXT_FAINT));
    }
    job.wrap = TextWrapping::truncate_at_width(BAR_NAME_W);
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, theme::TEXT_STRONG);
}

// What was asked for in the bar.
#[derive(Default)]
struct Asked {
    frame: bool,
    delete: bool,
}

// The bar's parts, left to right. `named` is false when the view has no room for the name.
fn bar_parts(ui: &mut Ui, edited: &mut Region, number: Option<&str>, named: bool) -> Asked {
    let issues = edited.issues();
    let mut asked = Asked::default();
    ui.spacing_mut().item_spacing.x = 6.0;
    if named {
        swatch(ui, edited.actor_class_id);
        bar_name(ui, &edited.name, number);
        ui.add_space(6.0);
        theme::rule(ui);
        ui.add_space(6.0);
    }
    muted(ui, "Max up");
    let bad = issues.contains(&Issue::NoMaxUp);
    whole(ui, &mut edited.max_up, (1, 99), 40.0, bad);
    ui.add_space(6.0);
    muted(ui, "Lv");
    let bad = issues.contains(&Issue::LevelsCrossed);
    whole(ui, &mut edited.min_level, (1, 99), 36.0, bad);
    muted(ui, "to");
    whole(ui, &mut edited.max_level, (1, 99), 36.0, bad);
    ui.add_space(6.0);
    theme::rule(ui);
    ui.spacing_mut().item_spacing.x = 2.0;
    asked.frame = theme::bar_button(ui, icon::FRAME, "Frame", Some("F"), false).clicked();
    asked.delete = theme::bar_button(ui, icon::TRASH, "Delete", None, true).clicked();
    asked
}

impl App {
    // Keeps the anchors in step with the selected region. Costs next to nothing while its shape
    // stays as it was.
    pub(super) fn sync_anchors(&mut self, ground: &Ground) {
        let Some(r) = self.selected_region().filter(|_| self.tool == Tool::Select) else {
            self.anchors = None;
            return;
        };
        let hint = r.y_hint();
        let kept = self
            .anchors
            .as_ref()
            .is_some_and(|a| a.id == r.id && a.polygon == r.polygon && a.hint == hint);
        if kept {
            return;
        }
        let poly = r.points();
        let stand = |p: [f64; 2]| Self::vertex_pos(ground, r, p);
        let anchors = Anchors {
            id: r.id.clone(),
            polygon: r.polygon.clone(),
            hint,
            corners: poly.iter().map(|&p| stand(p)).collect(),
            middles: (0..poly.len())
                .filter_map(|i| under::edge_middle(&poly, i))
                .map(stand)
                .collect(),
        };
        self.anchors = Some(anchors);
    }

    // Where the selected region's corners and edge dots are in the view.
    fn handle_spots(&self, view: View) -> (Vec<Spot>, Vec<Spot>) {
        let Some(anchors) = &self.anchors else {
            return (Vec::new(), Vec::new());
        };
        let spot = |p: Vec3| view.screen(&self.camera, p).map(|at| [at.x, at.y]);
        let corners: Vec<Spot> = anchors.corners.iter().map(|&p| spot(p)).collect();
        let dots = (0..corners.len())
            .map(|i| {
                let next = corners[(i + 1) % corners.len()];
                let middle = anchors.middles.get(i).copied();
                middle
                    .filter(|_| under::dotted(corners[i], next))
                    .and_then(spot)
            })
            .collect();
        (corners, dots)
    }

    // The corner or edge dot of the selected region under the pointer. A corner being dragged
    // stays the one, wherever the pointer has got to.
    pub(super) fn handle_under(&self, pos: Pos2, view: View) -> Option<Handle> {
        match &self.drag {
            // An undo in the middle of a drag can leave it holding a corner that is gone.
            Some(Drag::Vertex { index, .. }) => {
                let corners = self.anchors.as_ref().map_or(0, |a| a.corners.len());
                return (*index < corners).then_some(Handle::Corner(*index));
            }
            Some(Drag::Move { .. }) => return None,
            None => {}
        }
        let (corners, dots) = self.handle_spots(view);
        under::handle_at([pos.x, pos.y], &corners, &dots, HANDLE_PX)
    }

    // Fills in the Under cursor card for the ground the pointer is on, or lets it go when the
    // pointer is on none.
    pub(super) fn read_under(&mut self, hit: Option<Vec3>) {
        let Some(hit) = hit else {
            if let Some(readout) = &mut self.readout {
                readout.live = false;
            }
            return;
        };
        let surface = match &self.floor {
            None => Surface::Unknown,
            Some(floor) => floor.at(hit.into()).map_or(Surface::Off, Surface::On),
        };
        let regions = self.doc.as_ref().map_or(&[][..], |d| &d.regions);
        // A handle is on the selected region's outline, which the point may be just outside.
        let region = match self.handle.zip(self.selected_region()) {
            Some((Handle::Corner(i), r)) => {
                Some((r, format!(", {}", under::corner_of(i, r.polygon.len()))))
            }
            Some((Handle::Edge(_), r)) => Some((r, String::new())),
            None => under::region_at(regions, f64::from(hit.x), f64::from(hit.z))
                .map(|i| (&regions[i], String::new())),
        };
        let region = region.map(|(r, corner)| {
            let name = match self.listed_number(r) {
                Some(number) => format!("{} {number}", r.name),
                None => r.name.clone(),
            };
            (r.actor_class_id, name, corner)
        });
        let spawns = self.catalog.legacy.get(&self.zone_id);
        let nearest = spawns.and_then(|s| under::nearest_legacy(s, hit.x, hit.z));
        let legacy = nearest.map(|(spawn, away)| {
            let name = self.catalog.class(spawn.c).map_or("", |c| c.name.as_str());
            let name = list::class_label(spawn.c, name);
            let levels = level_range(spawn.lv[0], spawn.lv[1]);
            (
                format!("{name} Lv {levels}"),
                format!(", {} away", under::metres(away)),
            )
        });
        self.readout = Some(Readout {
            at: hit,
            surface,
            region,
            legacy,
            live: true,
        });
    }

    // The selected region's corners and edge dots, with the corner under the pointer made bright
    // and named.
    pub(super) fn paint_handles(&self, ui: &Ui, view: View) {
        let Some(anchors) = &self.anchors else {
            return;
        };
        let (corners, dots) = self.handle_spots(view);
        let painter = ui.painter_at(view.rect);
        let id = Id::unique("handles");
        // A dot is hollow until the pointer is on it: a corner that is not there yet.
        for (i, dot) in dots.iter().enumerate() {
            let on = self.handle == Some(Handle::Edge(i));
            let lift = motion::toggle(ui.ctx(), id.with(("edge", i)), on, motion::FAST);
            if let Some([x, y]) = *dot {
                painter.circle(
                    pos2(x, y),
                    DOT_R + lift,
                    theme::mix(theme::ACCENT_INK, theme::ACCENT, lift),
                    Stroke::new(1.25, theme::mix(theme::ACCENT, theme::ACCENT_INK, lift)),
                );
            }
        }
        for (i, corner) in corners.iter().enumerate() {
            let on = self.handle == Some(Handle::Corner(i));
            let hot = motion::toggle(ui.ctx(), id.with(("corner", i)), on, motion::FAST);
            let (Some([x, y]), Some(p)) = (*corner, anchors.polygon.get(i)) else {
                continue;
            };
            let at = pos2(x, y);
            if hot > 0.0 {
                painter.circle(
                    at,
                    CORNER_R + 6.0,
                    theme::ACCENT.gamma_multiply(0.18 * hot),
                    Stroke::new(1.0, theme::ACCENT.gamma_multiply(hot)),
                );
            }
            painter.circle(
                at,
                CORNER_R + hot,
                theme::mix(theme::ACCENT, theme::TEXT_STRONG, hot),
                Stroke::new(1.5, theme::ACCENT_INK),
            );
            if hot > 0.0 {
                let which = capital(&under::corner_of(i, corners.len()));
                let place = format!(
                    "x {}  z {}",
                    under::coordinate(p[0].0 as f32),
                    under::coordinate(p[1].0 as f32)
                );
                let mut painter = painter.clone();
                painter.set_opacity(hot);
                corner_tag(&painter, view.rect, at, hot, &which, &place);
            }
        }
    }

    // The Under cursor card, in the view's top right corner. It is only painted, so the pointer
    // goes through it to the ground.
    pub(super) fn paint_readout(&self, ui: &Ui, view: Rect) {
        let fits = view.width() >= READOUT_W + READOUT_ROOM;
        let live = fits && self.readout.as_ref().is_some_and(|r| r.live);
        let shown = motion::toggle(ui.ctx(), Id::unique("under-cursor"), live, motion::STATE);
        let Some(readout) = self.readout.as_ref().filter(|_| shown > 0.0) else {
            return;
        };
        let mut painter = ui.painter_at(view);
        painter.set_opacity(shown);
        let height =
            READOUT_PAD.y * 2.0 + READOUT_HEAD + 8.0 + READOUT_ROW * 4.0 + READOUT_GAP * 3.0;
        let rise = (1.0 - shown) * motion::RISE;
        let min = pos2(view.right() - EDGE - READOUT_W, view.top() + EDGE + rise);
        let card = Rect::from_min_size(min, Vec2::new(READOUT_W, height));
        hud(&painter, card, 8);
        let inner = card.shrink2(READOUT_PAD);

        painter.text(
            pos2(inner.left(), inner.top() + READOUT_HEAD / 2.0),
            Align2::LEFT_CENTER,
            "Under cursor",
            FontId::proportional(theme::FS_XS),
            theme::TEXT_MUTED,
        );

        // Paints a row's label and gives back where its value starts and how much room it has.
        let row = |n: f32, label: &str| {
            let y = inner.top() + READOUT_HEAD + 8.0 + n * (READOUT_ROW + READOUT_GAP);
            let at = pos2(inner.left(), y + READOUT_ROW / 2.0);
            let font = FontId::proportional(theme::FS_SM);
            painter.text(at, Align2::LEFT_CENTER, label, font, theme::TEXT_MUTED);
            (
                pos2(inner.left() + READOUT_LABEL, at.y),
                inner.width() - READOUT_LABEL,
            )
        };
        let (at, _) = row(0.0, "Place");
        painter.text(
            at,
            Align2::LEFT_CENTER,
            under::place(readout.at.into()),
            theme::mono(theme::FS_XS),
            theme::TEXT,
        );

        let (at, room) = row(1.0, "Ground");
        let (dot, words) = readout.surface.said();
        let center = pos2(at.x + 4.0, at.y);
        match dot {
            Some(color) => painter.circle_filled(center, 3.5, color),
            None => painter.circle_stroke(center, 3.0, Stroke::new(1.0, theme::TEXT_FAINT)),
        };
        let ink = match readout.surface {
            Surface::Unknown => theme::TEXT_MUTED,
            _ => theme::TEXT,
        };
        let from = pos2(at.x + READOUT_MARK, at.y);
        said(&painter, from, room - READOUT_MARK, words, "", ink);

        let (at, room) = row(2.0, "Region");
        match &readout.region {
            Some((class, name, corner)) => {
                let mark = Rect::from_center_size(pos2(at.x + 4.0, at.y), Vec2::splat(8.0));
                painter.rect_filled(mark, CornerRadius::same(2), theme::class_color(*class));
                let from = pos2(at.x + READOUT_MARK, at.y);
                said(
                    &painter,
                    from,
                    room - READOUT_MARK,
                    name,
                    corner,
                    theme::TEXT,
                );
            }
            None => said(&painter, at, room, "None here", "", theme::TEXT_MUTED),
        }

        let (at, room) = row(3.0, "Legacy");
        match &readout.legacy {
            Some((what, away)) => said(&painter, at, room, what, away, theme::TEXT),
            None => said(
                &painter,
                at,
                room,
                "None in this zone",
                "",
                theme::TEXT_MUTED,
            ),
        }
    }

    // The bar under the view for the selected region: its numbers to change in place, and what
    // can be done to it. Every change is one the right panel makes too.
    pub(super) fn selection_bar(&mut self, ui: &Ui, view: Rect) {
        let now = self
            .selected_region()
            .filter(|_| self.tool == Tool::Select && view.width() >= BAR_FROM)
            .cloned();
        let id = Id::unique("selection-bar");
        let shown = motion::toggle(ui.ctx(), id, now.is_some(), motion::STATE);
        if now.is_some() {
            self.bar.clone_from(&now);
        } else if shown <= 0.0 {
            self.bar = None;
        }
        let Some(region) = self.bar.clone() else {
            return;
        };
        let number = self.listed_number(&region);
        let named = view.width() >= BAR_NAME_FROM;
        let mut edited = region.clone();
        let mut asked = Asked::default();
        let rise = (1.0 - shown) * motion::RISE;
        let frame = egui::Frame::new()
            .fill(theme::HUD_BG)
            .stroke(Stroke::new(1.0, theme::LINE_STRONG))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin {
                left: 14,
                right: 6,
                top: 0,
                bottom: 0,
            });
        egui::Area::new(id)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos2(view.center().x, view.bottom() - EDGE + rise))
            .interactable(now.is_some())
            .show(ui.ctx(), |ui| {
                ui.multiply_opacity(shown);
                frame.show(ui, |ui| {
                    let row = Layout::left_to_right(Align::Center);
                    ui.allocate_ui_with_layout(Vec2::new(0.0, BAR_H), row, |ui| {
                        ui.set_min_height(BAR_H);
                        asked = bar_parts(ui, &mut edited, number.as_deref(), named);
                    });
                });
            });
        // A bar on its way out takes no orders.
        if now.is_none() {
            return;
        }
        if asked.frame {
            self.frame_region(&region.id);
        }
        if asked.delete {
            self.delete_region(&region.id);
        } else if edited != region {
            let fresh = self.editing.as_deref() != Some(region.id.as_str());
            self.edit_region(&region.id, fresh, |r| *r = edited);
            self.editing = Some(region.id);
        }
    }
}
