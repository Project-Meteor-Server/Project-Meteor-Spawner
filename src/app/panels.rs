// The header, the two side panels and the status bar.

use super::{App, LeftTab, Scope, Tool, MOD};
use crate::data::{ActorClass, Zone};
use crate::list::{self, Line, Order, Query, Show};
use crate::regions::{polygon_area, Nm, Num, Region};
use crate::theme::motion;
use crate::theme::number::Bounds;
use crate::theme::{self, icon, Mark};
use egui::{
    Align, Color32, CornerRadius, FontId, Layout, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};
use std::path::Path;

impl App {
    pub(super) fn header(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // The header stands in for the title bar: a double-click on its empty space zooms the
        // window. Widgets added after this take their own clicks first.
        let bar = ui.interact(
            ui.max_rect(),
            ui.make_persistent_id("title bar"),
            Sense::click(),
        );
        if bar.double_clicked() {
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            // Room for the window buttons, which sit on top of the header on macOS.
            ui.add_space(if cfg!(target_os = "macos") {
                84.0
            } else {
                16.0
            });
            ui.label(
                RichText::new("Meteor Spawner")
                    .size(theme::FS_LG)
                    .color(theme::TEXT_STRONG)
                    .strong(),
            );

            let title = |z: &Zone| {
                let spawns = if z.spawns > 0 {
                    format!(" · {} spawns", z.spawns)
                } else {
                    String::new()
                };
                format!("{} · {} ({}){spawns}", z.id, z.title(), z.name)
            };
            let current = self.zone().map(title).unwrap_or_default();
            let mut pick = None;
            egui::ComboBox::from_id_salt("zone")
                .selected_text(current)
                .width(340.0)
                .height(480.0)
                .show_ui(ui, |ui| {
                    for z in &self.catalog.zones {
                        if ui
                            .selectable_label(z.id == self.zone_id, title(z))
                            .clicked()
                        {
                            pick = Some(z.id);
                        }
                    }
                });
            if let Some(id) = pick {
                self.ask_zone(&ctx, id);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                if theme::icon_button(ui, icon::SETTINGS, false, true)
                    .on_hover_text("Settings")
                    .clicked()
                {
                    self.settings_draft = Some(self.settings.clone());
                    self.settings_error.clear();
                }
                let can_save = self.doc.is_some() && self.dirty;
                let tip = format!("Save this zone's region file ({MOD}S)");
                let save = if self.dirty {
                    theme::primary(ui, "Save", can_save)
                } else {
                    theme::ghost(ui, "Save", can_save)
                };
                if save.on_hover_text(tip).clicked() {
                    self.save();
                }
                if theme::icon_button(ui, icon::UNDO, false, !self.history.is_empty())
                    .on_hover_text(format!("Undo ({MOD}Z)"))
                    .clicked()
                {
                    self.undo();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.target(ui));
            });
        });
    }

    // Says where edits go: the file being written, and what is being drawn into it.
    fn target(&self, ui: &mut Ui) {
        let Some(zone) = self.zone() else { return };
        let ctx = ui.ctx().clone();
        let id = ui.scope_id().with("target");
        let drawing = self.tool == Tool::Draw;
        ui.multiply_opacity(motion::appear(&ctx, id, drawing, motion::STATE));
        ui.spacing_mut().item_spacing.x = 6.0;
        let class = self.picked_class().filter(|_| drawing);
        if let Some(class) = class {
            let (swatch, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            let color = theme::class_color(class.id);
            ui.painter()
                .rect_filled(swatch, CornerRadius::same(2), color);
        }
        // It ends the line, so it can fade out without anything else moving.
        let unsaved = motion::toggle(&ctx, id.with("unsaved"), self.dirty, motion::STATE);
        let file = (!self.settings.regions_dir.is_empty()).then(|| zone.region_file());
        let line = target_line(&Target {
            file: file.as_deref(),
            drawing: drawing.then(|| (class.map(|c| c.name.as_str()), self.draft.len())),
            unsaved: unsaved > 0.0,
        });
        let mut job = egui::text::LayoutJob::default();
        for (ink, text) in &line {
            let plain = FontId::proportional(theme::FS_SM);
            let (font_id, color) = match ink {
                Ink::Quiet => (plain, theme::TEXT_MUTED),
                Ink::Strong => (plain, theme::TEXT_STRONG),
                Ink::File => (theme::mono(theme::FS_SM), theme::TEXT_STRONG),
                Ink::Warn => (plain, theme::MENTION),
                Ink::Unsaved => (plain, theme::MENTION.gamma_multiply(unsaved)),
            };
            let format = egui::TextFormat {
                font_id,
                color,
                ..Default::default()
            };
            job.append(text, 0.0, format);
        }
        let hover = match &file {
            Some(file) => Path::new(&self.settings.regions_dir)
                .join(file)
                .display()
                .to_string(),
            None => "Set it in Settings to save this zone's regions".to_owned(),
        };
        // The label's own hover text for cut-off text is off, so this one shows instead.
        ui.add(
            egui::Label::new(job)
                .truncate()
                .show_tooltip_when_elided(false),
        )
        .on_hover_text(hover);
    }

    // Tools on top, what the view shows at the bottom.
    pub(super) fn rail(&mut self, ui: &mut Ui) {
        let picked = self.picked_class().map(|c| c.name.clone());
        let legacy = self.catalog.legacy.get(&self.zone_id).map_or(0, Vec::len);
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let select = theme::RailButton {
                glyph: icon::SELECT,
                name: "Select",
                key: "",
                on: self.tool == Tool::Select,
                enabled: true,
                layer: false,
            };
            if theme::rail_button(ui, &select)
                .on_hover_text("Select and edit regions")
                .clicked()
            {
                self.set_tool(Tool::Select);
            }
            let draw = theme::RailButton {
                glyph: icon::DRAW,
                name: "Draw",
                key: "R",
                on: self.tool == Tool::Draw,
                enabled: picked.is_some(),
                layer: false,
            };
            let tip = picked.as_ref().map_or_else(
                || DRAW_NEEDS_CLASS.to_owned(),
                |name| format!("Draw a {name} region (R)"),
            );
            if theme::rail_button(ui, &draw).on_hover_text(tip).clicked() {
                self.set_tool(Tool::Draw);
            }
            ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                ui.add_space(8.0);
                self.layers(ui, legacy);
                theme::label(ui, "Show");
            });
        });
    }

    // Bottom up, so the last one added is on top.
    fn layers(&mut self, ui: &mut Ui, legacy: usize) {
        let button = theme::RailButton {
            glyph: icon::LEGACY,
            name: "Legacy",
            key: "",
            on: self.prefs.legacy && legacy > 0,
            enabled: legacy > 0,
            layer: true,
        };
        let tip = if legacy > 0 {
            format!(
                "Legacy spawn points ({legacy} in this zone; the selected region's own are white)"
            )
        } else {
            "No legacy spawn points in this zone".to_owned()
        };
        if theme::rail_button(ui, &button).on_hover_text(tip).clicked() {
            self.prefs.legacy = !self.prefs.legacy;
            self.scene_stale = true;
        }
        let button = theme::RailButton {
            glyph: icon::NAVMESH,
            name: "Navmesh",
            key: "",
            on: self.prefs.navmesh && self.navmesh > 0,
            enabled: self.navmesh > 0,
            layer: true,
        };
        let tip = if self.navmesh > 0 {
            format!(
                "Where monsters can reach ({} triangles). Water is blue; red is ground the game \
                 would draw a monster off, so monsters keep off it",
                self.navmesh
            )
        } else {
            "No navmesh for this zone yet".to_owned()
        };
        if theme::rail_button(ui, &button).on_hover_text(tip).clicked() {
            self.prefs.navmesh = !self.prefs.navmesh;
        }
    }

    pub(super) fn left_panel(&mut self, ui: &mut Ui) {
        let count = self.doc.as_ref().map(|d| d.regions.len());
        egui::Frame::new()
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                let regions = count.map_or_else(|| "Regions".into(), |n| format!("Regions {n}"));
                theme::segmented(
                    ui,
                    &mut self.left_tab,
                    &[
                        (LeftTab::Regions, regions),
                        (LeftTab::Classes, "Actor classes".into()),
                    ],
                );
            });
        theme::hairline(ui);
        match self.left_tab {
            LeftTab::Regions => self.region_list(ui),
            LeftTab::Classes => self.class_list(ui),
        }
    }

    pub(super) fn region_list(&mut self, ui: &mut Ui) {
        let pad = egui::Frame::new().inner_margin(Margin::same(8));
        let Some(doc) = &self.doc else { return };
        if doc.regions.is_empty() {
            pad.show(ui, |ui| {
                theme::hint(ui, "No regions yet. Pick an actor class, then draw (R).");
            });
            return;
        }
        let (nm, problems) = list::marks(&doc.regions);
        pad.show(ui, |ui| self.list_controls(ui, nm, problems));
        theme::hairline(ui);
        let mut picked = Picked::default();
        pad.show(ui, |ui| picked = self.list_rows(ui));

        if let Some(class) = picked.fold {
            if !self.folded.remove(&class) {
                self.folded.insert(class);
            }
        }
        if let Some(id) = picked.frame {
            self.select(Some(id.clone()));
            self.frame_region(&id);
        } else if picked.select.is_some() {
            self.select(picked.select);
        }
    }

    // The filter, the chips that narrow the list, and the switch between its two orders.
    fn list_controls(&mut self, ui: &mut Ui, nm: usize, problems: usize) {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 8.0);
        filter_field(ui, &mut self.region_filter);
        ui.horizontal(|ui| {
            let chips = [
                (Show::Nm, Mark::Star, "NM", nm, NM_TIP),
                (
                    Show::Problems,
                    Mark::Dot,
                    "Problems",
                    problems,
                    PROBLEMS_TIP,
                ),
            ];
            for (show, mark, text, count, tip) in chips {
                let chip = theme::Chip {
                    mark,
                    text,
                    count,
                    on: self.region_show == show,
                };
                if theme::chip(ui, &chip).on_hover_text(tip).clicked() {
                    self.region_show = self.region_show.toggled(show);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (text, tip, other) = match self.prefs.order {
                    Order::ByClass => ("By class", BY_CLASS_TIP, Order::File),
                    Order::File => ("File order", FILE_ORDER_TIP, Order::ByClass),
                };
                if theme::quiet(ui, text).on_hover_text(tip).clicked() {
                    self.prefs.order = other;
                }
            });
        });
    }

    fn list_rows(&self, ui: &mut Ui) -> Picked {
        let mut picked = Picked::default();
        let Some(doc) = &self.doc else { return picked };
        let numbers = list::numbers(&doc.regions);
        let query = Query::new(&self.region_filter);
        let view = list::View {
            query: &query,
            show: self.region_show,
            order: self.prefs.order,
            folded: &self.folded,
        };
        let class_name = |id| self.catalog.class(id).map_or("", |c| c.name.as_str());
        let lines = list::lines(&doc.regions, &numbers, &view, class_name);
        if lines.is_empty() {
            theme::hint(ui, nothing_listed(&query, self.region_show));
            return picked;
        }
        let selected = self.selected_region();
        ui.spacing_mut().item_spacing.y = 0.0;
        let rows = egui::ScrollArea::vertical().auto_shrink(false);
        rows.show_rows(ui, 28.0, lines.len(), |ui, range| {
            for line in &lines[range] {
                match *line {
                    Line::Group { class, count, open } => {
                        let name = list::class_label(class, class_name(class));
                        let heading = theme::Heading {
                            key: egui::Id::unique(("group", class)),
                            swatch: theme::class_color(class),
                            name: &name,
                            count,
                            open,
                            on: !open && selected.is_some_and(|r| r.actor_class_id == class),
                        };
                        if theme::heading(ui, &heading).clicked() {
                            picked.fold = Some(class);
                        }
                    }
                    Line::Region(i) => {
                        let r = &doc.regions[i];
                        let on = selected.is_some_and(|s| s.id == r.id);
                        let row = region_row(ui, r, numbers[i], view.order, on);
                        if row.double_clicked() {
                            picked.frame = Some(r.id.clone());
                        } else if row.clicked() {
                            picked.select = Some(r.id.clone());
                        }
                    }
                }
            }
        });
        picked
    }

    // The region's name as the list shows it: numbered when other regions share the name.
    fn listed_name(&self, region: &Region) -> String {
        let regions = self.doc.as_ref().map_or(&[][..], |d| &d.regions);
        let at = regions.iter().position(|r| r.id == region.id);
        let number = at.and_then(|i| list::numbers(regions).get(i).copied());
        list::shown_name(region, number.unwrap_or(1))
    }

    pub(super) fn class_list(&mut self, ui: &mut Ui) {
        egui::Frame::new()
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.class_filter)
                        .hint_text("Name, id, model, genus")
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(8, 5)),
                );
                theme::segmented(
                    ui,
                    &mut self.class_scope,
                    &[
                        (Scope::Pools, "In pools".into()),
                        (Scope::Nm, "NMs".into()),
                        (Scope::All, "All".into()),
                    ],
                );
                ui.add_space(2.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let q = self.class_filter.trim().to_lowercase();
                let scope = self.class_scope;
                let shown: Vec<&ActorClass> = self
                    .catalog
                    .classes
                    .iter()
                    .filter(|c| match scope {
                        Scope::Pools => !c.pools.is_empty(),
                        Scope::Nm => c.nm,
                        Scope::All => true,
                    })
                    .filter(|c| {
                        q.is_empty()
                            || c.name.to_lowercase().contains(&q)
                            || c.id.to_string().contains(&q)
                            || c.model.contains(&q)
                            || c.genus.to_lowercase().contains(&q)
                    })
                    .collect();
                let mut pick = None;
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                    ui,
                    28.0,
                    shown.len(),
                    |ui, range| {
                        for c in &shown[range] {
                            let meta = format!("{} · {}", c.id, c.model);
                            let row = theme::row(
                                ui,
                                &theme::Row {
                                    key: egui::Id::unique(("class", c.id)),
                                    swatch: Some(theme::class_color(c.id)),
                                    star: c.nm,
                                    problem: false,
                                    name: &c.name,
                                    meta: &meta,
                                    on: self.class_id == Some(c.id),
                                },
                            );
                            let pools = if c.pools.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    "\npools {}",
                                    c.pools
                                        .iter()
                                        .map(u32::to_string)
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                )
                            };
                            let path = if c.class_path.is_empty() {
                                "(no class path)"
                            } else {
                                &c.class_path
                            };
                            if row
                                .on_hover_text(format!("{path}\n{}/{}{pools}", c.model, c.variant))
                                .clicked()
                            {
                                pick = Some(c.id);
                            }
                        }
                    },
                );
                if pick.is_some() {
                    self.class_id = pick;
                }
            });
    }

    pub(super) fn right_panel(&mut self, ui: &mut Ui) {
        // One undo step per run of typing or dragging in the fields, not one per keystroke.
        if !ui.ctx().text_edit_focused() && !ui.input(|i| i.pointer.any_down()) {
            self.editing = None;
        }
        let Some(region) = self.selected_region().cloned() else {
            self.help(ui);
            return;
        };
        let picked = self.picked_class().cloned();
        let mut edited = region.clone();
        let mut delete = false;

        let shown = motion::appear(
            ui.ctx(),
            ui.scope_id().with("region-shown"),
            &region.id,
            motion::STATE,
        );
        ui.multiply_opacity(shown);
        if region_title(ui, &region, &self.listed_name(&region)) {
            self.frame_region(&region.id);
        }
        theme::hairline(ui);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                section(ui, |ui| self.basics(ui, &mut edited, picked.as_ref()));
                section(ui, |ui| lottery(ui, &mut edited, picked.as_ref()));
                section(ui, |ui| delete = summary(ui, &region));
            });

        if delete {
            self.delete_region(&region.id);
        } else if edited != region {
            let fresh = self.editing.as_deref() != Some(region.id.as_str());
            self.edit_region(&region.id, fresh, |r| *r = edited);
            self.editing = Some(region.id);
        }
    }

    fn help(&self, ui: &mut Ui) {
        let picked = self.picked_class().map_or_else(
            || "none".to_owned(),
            |c| format!("{} ({}, {})", c.name, c.id, c.model),
        );
        let lines = [
            ("Camera", HELP_CAMERA.to_owned()),
            ("Regions", HELP_REGIONS.to_owned()),
            ("Picked class", picked),
        ];
        let frame = egui::Frame::new().inner_margin(Margin::same(12));
        frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            for (head, body) in lines {
                let format = |color| egui::TextFormat {
                    font_id: egui::FontId::proportional(theme::FS_SM),
                    color,
                    ..Default::default()
                };
                let mut job = egui::text::LayoutJob::default();
                job.append(head, 0.0, format(theme::TEXT_MUTED));
                job.append(&format!(": {body}"), 0.0, format(theme::TEXT_FAINT));
                ui.label(job);
            }
            let keys = format!("{MOD}S saves the zone's region file. {MOD}Z undoes.");
            theme::hint(ui, keys);
        });
    }

    fn basics(&self, ui: &mut Ui, edited: &mut Region, picked: Option<&ActorClass>) {
        theme::label(ui, "Name");
        ui.add(
            egui::TextEdit::singleline(&mut edited.name)
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(8, 5)),
        );
        ui.add_space(6.0);
        theme::label(ui, "Actor class");
        let class = self.catalog.class(edited.actor_class_id);
        let model = class.map_or("?", |c| c.model.as_str());
        ui.label(
            RichText::new(format!("{} · {model}", edited.actor_class_id))
                .font(theme::mono(theme::FS_SM))
                .color(theme::TEXT_MUTED),
        );
        let other = picked.filter(|c| c.id != edited.actor_class_id);
        let text = format!("Use {}", picked.map_or("picked class", |c| c.name.as_str()));
        let button = egui::Button::new(text).min_size(Vec2::new(ui.available_width(), 28.0));
        if ui.add_enabled(other.is_some(), button).clicked() {
            if let Some(c) = other {
                edited.actor_class_id = c.id;
                edited.pool_id = c.pools.first().copied();
                edited.name = c.name.clone();
            }
        }
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            number(&mut cols[0], "Max up", &mut edited.max_up, 1, 99);
            number(&mut cols[1], "Respawn (s)", &mut edited.respawn, 0, 86400);
        });
        ui.columns(2, |cols| {
            number(&mut cols[0], "Min level", &mut edited.min_level, 1, 99);
            number(&mut cols[1], "Max level", &mut edited.max_level, 1, 99);
        });
    }

    // Key hints on the left, what last happened on the right.
    pub(super) fn statusbar(&self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.x = 16.0;
            let now = Now {
                loaded: self.doc.is_some(),
                tool: self.tool,
                draft_points: self.draft.len(),
                selected_corners: self.selected_region().map(|r| r.polygon.len()),
                class_picked: self.class_id.is_some(),
            };
            let room = ui.available_width() - STATUS_MIN;
            key_hints(ui, &hints(&now), room);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                if let Some(h) = self.hover.filter(|_| self.tool == Tool::Draw) {
                    ui.label(
                        RichText::new(format!("{:.1}, {:.1}, {:.1}", h.x, h.y, h.z))
                            .font(theme::mono(theme::FS_XS))
                            .color(theme::TEXT_FAINT),
                    );
                }
                let status = if self.status.is_empty() {
                    "Ready"
                } else {
                    &self.status
                };
                // New text arrives bright, then settles.
                let settled =
                    motion::appear(ui.ctx(), ui.scope_id().with("status"), status, motion::MOVE);
                let color = theme::mix(theme::TEXT, theme::TEXT_FAINT, settled);
                let text = RichText::new(status).size(theme::FS_XS).color(color);
                ui.add(egui::Label::new(text).truncate());
            });
        });
    }
}

// The status text keeps this much of the footer when the window is narrow.
const STATUS_MIN: f32 = 260.0;
const DRAW_NEEDS_CLASS: &str = "Pick an actor class to draw a region";

// What a key or a mouse gesture does right now.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Hint {
    keys: &'static str,
    does: &'static str,
}

const SELECT: Hint = Hint {
    keys: "Click",
    does: "selects a region",
};
const MOVE_CORNER: Hint = Hint {
    keys: "Drag",
    does: "moves a corner",
};
const MOVE_REGION: Hint = Hint {
    keys: "Shift-drag",
    does: "moves the region",
};
const ADD_CORNER: Hint = Hint {
    keys: "Double-click",
    does: "an edge to add a corner",
};
const REMOVE_CORNER: Hint = Hint {
    keys: "Alt-click",
    does: "removes a corner",
};
const FRAME: Hint = Hint {
    keys: "F",
    does: "frames the region",
};
const DESELECT: Hint = Hint {
    keys: "Esc",
    does: "deselects",
};
const DRAW: Hint = Hint {
    keys: "R",
    does: "draws a region",
};
const ADD_POINT: Hint = Hint {
    keys: "Click",
    does: "adds a point",
};
const CLOSE: Hint = Hint {
    keys: "Enter",
    does: "or the first point closes the region",
};
const TAKE_BACK: Hint = Hint {
    keys: "Backspace",
    does: "takes back the last point",
};
const START_OVER: Hint = Hint {
    keys: "Esc",
    does: "clears the points",
};
const STOP_DRAWING: Hint = Hint {
    keys: "Esc",
    does: "stops drawing",
};

// Every hint, in the order the footer shows them.
const HINTS: [Hint; 13] = [
    SELECT,
    MOVE_CORNER,
    MOVE_REGION,
    ADD_CORNER,
    REMOVE_CORNER,
    FRAME,
    DESELECT,
    DRAW,
    ADD_POINT,
    CLOSE,
    TAKE_BACK,
    START_OVER,
    STOP_DRAWING,
];

// What decides which keys do something.
struct Now {
    loaded: bool,
    tool: Tool,
    draft_points: usize,
    selected_corners: Option<usize>,
    class_picked: bool,
}

// The hints for this moment. Only keys that would do something are listed.
fn hints(now: &Now) -> Vec<Hint> {
    if !now.loaded {
        return Vec::new();
    }
    let mut list = Vec::new();
    match (now.tool, now.selected_corners) {
        (Tool::Select, None) => list.push(SELECT),
        (Tool::Select, Some(corners)) => {
            list.extend([MOVE_CORNER, MOVE_REGION, ADD_CORNER]);
            // A region keeps at least three corners.
            if corners > 3 {
                list.push(REMOVE_CORNER);
            }
            list.extend([FRAME, DESELECT]);
        }
        (Tool::Draw, _) => {
            list.push(ADD_POINT);
            if now.draft_points >= 3 {
                list.push(CLOSE);
            }
            if now.draft_points > 0 {
                list.extend([TAKE_BACK, START_OVER]);
            } else {
                list.push(STOP_DRAWING);
            }
        }
    }
    if now.tool == Tool::Select && now.class_picked {
        list.push(DRAW);
    }
    list
}

// How many of the hints fit in `room`, from their widths and the gap between them.
fn fitting(widths: &[f32], gap: f32, room: f32) -> usize {
    let mut used = 0.0;
    widths
        .iter()
        .take_while(|&&width| {
            let fits = used + width <= room;
            used += width + gap;
            fits
        })
        .count()
}

// Paints the hints from left to right, as many as fit in `room`.
fn key_hints(ui: &mut Ui, shown: &[Hint], room: f32) {
    let id = ui.scope_id().with("hints");
    let mut laid = Vec::new();
    for hint in &HINTS {
        let on = shown.contains(hint);
        // Asked for every hint, so that one that was off fades in when it comes on.
        let t = motion::toggle(ui.ctx(), id.with((hint.keys, hint.does)), on, motion::STATE);
        if !on {
            continue;
        }
        let ink = |color: Color32| color.gamma_multiply(t);
        let keys = ui.painter().layout_no_wrap(
            hint.keys.to_owned(),
            theme::mono(theme::FS_XS),
            ink(theme::TEXT_MUTED),
        );
        let does = ui.painter().layout_no_wrap(
            hint.does.to_owned(),
            FontId::proportional(theme::FS_XS),
            ink(theme::TEXT_FAINT),
        );
        let cap = keys.size().x + 10.0;
        laid.push((t, keys, does, cap));
    }
    let widths: Vec<f32> = laid
        .iter()
        .map(|(_, _, does, cap)| cap + 6.0 + does.size().x)
        .collect();
    let count = fitting(&widths, ui.spacing().item_spacing.x, room);
    for ((t, keys, does, cap), width) in laid.into_iter().zip(widths).take(count) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.0), Sense::hover());
        let rect = rect.translate(Vec2::new(0.0, (1.0 - t) * motion::RISE));
        let key = Rect::from_min_size(rect.min, Vec2::new(cap, rect.height()));
        let painter = ui.painter();
        painter.rect_stroke(
            key,
            CornerRadius::same(4),
            Stroke::new(1.0, theme::LINE_STRONG.gamma_multiply(t)),
            StrokeKind::Inside,
        );
        let at = key.center() - keys.size() / 2.0;
        painter.galley(at, keys, theme::TEXT_MUTED);
        let at = egui::pos2(key.right() + 6.0, rect.center().y - does.size().y / 2.0);
        painter.galley(at, does, theme::TEXT_FAINT);
    }
}

// How one run of the header line is drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ink {
    Quiet,
    Strong,
    File,
    Warn,
    Unsaved,
}

struct Target<'a> {
    // The region file's name. None when no regions folder is set.
    file: Option<&'a str>,
    // While the draw tool is on: the class being drawn, if one is picked, and the points placed.
    drawing: Option<(Option<&'a str>, usize)>,
    unsaved: bool,
}

// The header line, as runs of text. Changes not saved are always said, and said last.
fn target_line(target: &Target<'_>) -> Vec<(Ink, String)> {
    let mut line = Vec::new();
    let mut add = |ink, text: &str| line.push((ink, text.to_owned()));
    match target.drawing {
        Some((class, points)) => {
            add(Ink::Quiet, "Drawing a ");
            if let Some(class) = class {
                add(Ink::Strong, class);
                add(Ink::Quiet, " ");
            }
            add(Ink::Quiet, "region");
            if let Some(file) = target.file {
                add(Ink::Quiet, " into ");
                add(Ink::File, file);
            }
            add(Ink::Quiet, &format!(" · {}", points_text(points)));
            if target.file.is_none() {
                add(Ink::Warn, " · no regions folder set");
            }
        }
        None => match target.file {
            Some(file) => {
                add(Ink::Quiet, "Writing to ");
                add(Ink::File, file);
            }
            None => add(Ink::Warn, "No regions folder set"),
        },
    }
    if target.unsaved {
        add(Ink::Unsaved, " · changes not saved");
    }
    line
}

fn points_text(count: usize) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} point{plural}")
}

const HELP_CAMERA: &str =
    "right-drag to look, WASD to move, Q/E down/up, Shift to boost, wheel for speed.";
const HELP_REGIONS: &str = "click one to select it. Pick an actor class on the left, then press R \
                            (or the draw tool) and click points on the ground.";

const NM_TIP: &str = "Only regions with an NM lottery";
const PROBLEMS_TIP: &str = "Only regions the server would trip on";
const BY_CLASS_TIP: &str = "Grouped by class. Click for the file's order.";
const FILE_ORDER_TIP: &str = "In the file's order. Click to group by class.";

// What a frame's clicks in the region list ask for.
#[derive(Default)]
struct Picked {
    select: Option<String>,
    frame: Option<String>,
    // The class whose group to fold away or open.
    fold: Option<u32>,
}

// One region's row. Its swatch is left to the heading when the list is grouped.
fn region_row(ui: &mut Ui, r: &Region, number: u32, order: Order, on: bool) -> egui::Response {
    let issues = r.issues();
    let name = list::shown_name(r, number);
    let meta = format!("×{} · {}–{}", r.max_up, r.min_level, r.max_level);
    let row = theme::Row {
        key: egui::Id::unique(("region", &r.id)),
        swatch: (order == Order::File).then(|| theme::class_color(r.actor_class_id)),
        star: !r.nm.is_empty(),
        problem: !issues.is_empty(),
        name: &name,
        meta: &meta,
        on,
    };
    let row = theme::row(ui, &row);
    if issues.is_empty() {
        row
    } else {
        row.on_hover_text(issues.join("\n"))
    }
}

pub(super) fn region_filter_id() -> egui::Id {
    egui::Id::unique("region-filter")
}

// The box that filters the region list. `/` puts the cursor in it, and Esc empties it and leaves.
fn filter_field(ui: &mut Ui, text: &mut String) {
    let edit = egui::TextEdit::singleline(text)
        .id(region_filter_id())
        .hint_text("Filter by name, class or level")
        .desired_width(f32::INFINITY)
        .margin(Margin::symmetric(8, 5))
        // Esc is left to this box. Otherwise egui drops the focus first, and the key goes on to
        // deselect the region.
        .event_filter(egui::EventFilter {
            tab: false,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        });
    let field = ui.add(edit);
    if field.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        text.clear();
        field.surrender_focus();
    } else if text.is_empty() && !field.has_focus() {
        let right = field.rect.right_center() - Vec2::new(6.0, 0.0);
        theme::key_cap(ui.painter(), right, "/");
    }
}

// What the list says when the filter or a chip leaves it empty.
fn nothing_listed(query: &Query, show: Show) -> &'static str {
    match (query.is_empty(), show) {
        (false, _) => "No region matches. Esc in the filter clears it.",
        (true, Show::Nm) => "No region here has an NM lottery.",
        (true, Show::Problems | Show::All) => "No region has a problem.",
    }
}

fn section(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::new().inner_margin(Margin::same(12));
    frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        add(ui);
    });
    theme::hairline(ui);
}

const FIELD_H: f32 = 28.0;
// An NM's chance, in percent to one decimal place.
const PERCENT: Bounds = Bounds {
    min: 0.0,
    max: 100.0,
    decimals: 1,
};

fn number(ui: &mut Ui, text: &str, value: &mut u32, lo: u32, hi: u32) {
    ui.vertical(|ui| {
        theme::label(ui, text);
        let mut number = f64::from(*value);
        let size = Vec2::new(ui.available_width(), FIELD_H);
        if theme::number::field(ui, &mut number, Bounds::whole(lo, hi), size) {
            *value = number.round() as u32;
        }
    });
}

// The region's name as the list has it, and a button that flies the camera to the region. True
// when that was clicked.
fn region_title(ui: &mut Ui, region: &Region, name: &str) -> bool {
    let mut frame = false;
    let size = Vec2::new(ui.available_width(), theme::HEADER_H);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(8.0);
        frame = theme::icon_button(ui, icon::FRAME, false, true)
            .on_hover_text("Frame selected region (F)")
            .clicked();
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(12.0);
            let (swatch, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
            let color = theme::class_color(region.actor_class_id);
            ui.painter()
                .rect_filled(swatch, CornerRadius::same(2), color);
            let name = RichText::new(name).color(theme::TEXT_STRONG).strong();
            ui.add(egui::Label::new(name).truncate());
        });
    });
    frame
}

fn lottery(ui: &mut Ui, edited: &mut Region, picked: Option<&ActorClass>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("NM lottery").color(theme::TEXT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let fresh = picked.filter(|c| !edited.nm.iter().any(|n| n.actor_class_id == c.id));
            let text = format!("+ {}", picked.map_or("picked class", |c| c.name.as_str()));
            if theme::ghost(ui, text, fresh.is_some()).clicked() {
                if let Some(c) = fresh {
                    edited.nm.push(Nm {
                        actor_class_id: c.id,
                        pool_id: c.pools.first().copied(),
                        name: c.name.clone(),
                        chance: Num(0.05),
                        min_level: edited.max_level,
                        max_level: edited.max_level,
                        source: None,
                    });
                }
            }
        });
    });
    if edited.nm.is_empty() {
        let hint = "Each time a mob here respawns it may come up as one of these instead.";
        theme::hint(ui, hint);
    }
    let mut remove = None;
    for (i, n) in edited.nm.iter_mut().enumerate() {
        if nm_card(ui, n) {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        edited.nm.remove(i);
    }
}

// One NM's fields. True when its remove button was clicked.
fn nm_card(ui: &mut Ui, n: &mut Nm) -> bool {
    let mut remove = false;
    let frame = egui::Frame::new()
        .stroke(Stroke::new(1.0, theme::LINE_STRONG))
        .corner_radius(CornerRadius::same(theme::R))
        .inner_margin(Margin::same(8));
    frame.show(ui, |ui| {
        ui.horizontal(|ui| {
            let star = RichText::new(icon::STAR)
                .font(theme::icons(11.0))
                .color(theme::MENTION);
            ui.label(star);
            ui.label(RichText::new(&n.name).color(theme::TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let trash = theme::icon_button(ui, icon::TRASH, false, true);
                remove = trash.on_hover_text("Remove").clicked();
                let id = RichText::new(n.actor_class_id.to_string())
                    .font(theme::mono(theme::FS_XS))
                    .color(theme::TEXT_FAINT);
                ui.label(id);
            });
        });
        ui.columns(3, |cols| {
            cols[0].vertical(|ui| {
                theme::label(ui, "Chance %");
                let mut percent = (n.chance.0 * 1000.0).round() / 10.0;
                let size = Vec2::new(ui.available_width(), FIELD_H);
                if theme::number::field(ui, &mut percent, PERCENT, size) {
                    n.chance = Num((percent * 10.0).round() / 1000.0);
                }
            });
            number(&mut cols[1], "Min Lv", &mut n.min_level, 1, 99);
            number(&mut cols[2], "Max Lv", &mut n.max_level, 1, 99);
        });
    });
    remove
}

// Warnings, size and where the region came from. True when Delete was clicked.
fn summary(ui: &mut Ui, region: &Region) -> bool {
    let issues = region.issues();
    if !issues.is_empty() {
        let text = RichText::new(issues.join("; "))
            .size(theme::FS_SM)
            .color(theme::DANGER);
        ui.label(text);
    }
    let poly = region.points();
    let area = polygon_area(&poly).round() as u64;
    let group = region.source.as_ref().and_then(|s| s.get("groupId"));
    let from = group.map_or_else(String::new, |g| {
        let spawns = region.source_bnpc_ids().len();
        format!(" · from group {g} ({spawns} spawns)")
    });
    ui.label(
        RichText::new(format!("{} points · {area} m²{from}", poly.len()))
            .font(theme::mono(theme::FS_XS))
            .color(theme::TEXT_FAINT),
    );
    ui.add_space(4.0);
    let delete = egui::Button::new(RichText::new("Delete region").color(theme::DANGER));
    ui.add(delete).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(tool: Tool) -> Now {
        Now {
            loaded: true,
            tool,
            draft_points: 0,
            selected_corners: None,
            class_picked: false,
        }
    }

    #[test]
    fn nothing_is_hinted_before_a_zone_is_open() {
        let closed = Now {
            loaded: false,
            selected_corners: Some(4),
            class_picked: true,
            ..now(Tool::Select)
        };
        assert!(hints(&closed).is_empty());
    }

    #[test]
    fn r_is_hinted_only_when_there_is_a_class_to_draw() {
        assert_eq!(hints(&now(Tool::Select)), [SELECT]);
        let picked = Now {
            class_picked: true,
            ..now(Tool::Select)
        };
        assert_eq!(hints(&picked), [SELECT, DRAW]);
    }

    #[test]
    fn a_triangle_is_not_offered_a_corner_to_remove() {
        let with = |corners| {
            hints(&Now {
                selected_corners: Some(corners),
                ..now(Tool::Select)
            })
        };
        assert_eq!(
            with(3),
            [MOVE_CORNER, MOVE_REGION, ADD_CORNER, FRAME, DESELECT]
        );
        assert_eq!(
            with(4),
            [
                MOVE_CORNER,
                MOVE_REGION,
                ADD_CORNER,
                REMOVE_CORNER,
                FRAME,
                DESELECT
            ]
        );
    }

    #[test]
    fn drawing_hints_follow_the_points_placed() {
        let at = |draft_points| {
            hints(&Now {
                draft_points,
                class_picked: true,
                ..now(Tool::Draw)
            })
        };
        assert_eq!(at(0), [ADD_POINT, STOP_DRAWING]);
        assert_eq!(at(1), [ADD_POINT, TAKE_BACK, START_OVER]);
        assert_eq!(at(2), at(1));
        assert_eq!(at(3), [ADD_POINT, CLOSE, TAKE_BACK, START_OVER]);
    }

    #[test]
    fn while_drawing_the_selection_and_the_class_change_nothing() {
        let plain = hints(&now(Tool::Draw));
        let busy = hints(&Now {
            selected_corners: Some(5),
            class_picked: true,
            ..now(Tool::Draw)
        });
        assert_eq!(plain, [ADD_POINT, STOP_DRAWING]);
        assert_eq!(busy, plain);
    }

    // The footer walks HINTS once, so a hint out of that order, or missing from it, would not show.
    #[test]
    fn hints_come_in_the_footers_order_with_no_key_twice() {
        let mut seen = Vec::new();
        for tool in [Tool::Select, Tool::Draw] {
            for draft_points in 0..5 {
                for selected_corners in [None, Some(3), Some(6)] {
                    for class_picked in [false, true] {
                        let list = hints(&Now {
                            loaded: true,
                            tool,
                            draft_points,
                            selected_corners,
                            class_picked,
                        });
                        let places: Vec<usize> = list
                            .iter()
                            .map(|h| HINTS.iter().position(|k| k == h).expect("in HINTS"))
                            .collect();
                        assert!(places.windows(2).all(|w| w[0] < w[1]), "{list:?}");
                        let mut keys: Vec<&str> = list.iter().map(|h| h.keys).collect();
                        keys.sort_unstable();
                        keys.dedup();
                        assert_eq!(keys.len(), list.len(), "{list:?}");
                        seen.extend(list);
                    }
                }
            }
        }
        for hint in &HINTS {
            assert!(seen.contains(hint), "{hint:?} never shows");
        }
    }

    #[test]
    fn hints_stop_at_the_first_that_does_not_fit() {
        let widths = [100.0, 50.0, 30.0];
        assert_eq!(fitting(&widths, 16.0, 500.0), 3);
        assert_eq!(fitting(&widths, 16.0, 166.0), 2);
        assert_eq!(fitting(&widths, 16.0, 165.0), 1);
        // The third would fit on its own, but not after a gap in the row.
        assert_eq!(fitting(&[100.0, 500.0, 30.0], 16.0, 200.0), 1);
        assert_eq!(fitting(&widths, 16.0, 99.0), 0);
        assert_eq!(fitting(&widths, 16.0, -40.0), 0);
        assert_eq!(fitting(&[], 16.0, 500.0), 0);
    }

    fn said(target: &Target<'_>) -> String {
        target_line(target)
            .into_iter()
            .map(|(_, text)| text)
            .collect()
    }

    #[test]
    fn the_header_names_the_file_being_written() {
        let line = target_line(&Target {
            file: Some("128_sea0Field01.json"),
            drawing: None,
            unsaved: false,
        });
        assert_eq!(
            line,
            [
                (Ink::Quiet, "Writing to ".to_owned()),
                (Ink::File, "128_sea0Field01.json".to_owned()),
            ]
        );
    }

    #[test]
    fn the_header_says_what_is_being_drawn() {
        let drawing = |class, points| {
            said(&Target {
                file: Some("128_sea0Field01.json"),
                drawing: Some((class, points)),
                unsaved: false,
            })
        };
        assert_eq!(
            drawing(Some("Glowfly"), 1),
            "Drawing a Glowfly region into 128_sea0Field01.json · 1 point"
        );
        assert_eq!(
            drawing(None, 0),
            "Drawing a region into 128_sea0Field01.json · 0 points"
        );
    }

    #[test]
    fn changes_not_saved_are_said_last_whatever_else_shows() {
        let targets = [
            (Some("a.json"), None),
            (Some("a.json"), Some((Some("Glowfly"), 2))),
            (None, None),
            (None, Some((None, 3))),
        ];
        for (file, drawing) in targets {
            let saved = target_line(&Target {
                file,
                drawing,
                unsaved: false,
            });
            let unsaved = target_line(&Target {
                file,
                drawing,
                unsaved: true,
            });
            assert!(saved.iter().all(|(ink, _)| *ink != Ink::Unsaved));
            assert_eq!(unsaved[..saved.len()], saved[..]);
            assert_eq!(
                unsaved[saved.len()..],
                [(Ink::Unsaved, " · changes not saved".to_owned())]
            );
        }
    }

    #[test]
    fn a_missing_regions_folder_is_a_warning() {
        let line = |drawing| Target {
            file: None,
            drawing,
            unsaved: false,
        };
        assert_eq!(
            target_line(&line(None)),
            [(Ink::Warn, "No regions folder set".to_owned())]
        );
        let drawing = line(Some((Some("Glowfly"), 2)));
        assert_eq!(
            said(&drawing),
            "Drawing a Glowfly region · 2 points · no regions folder set"
        );
        assert_eq!(target_line(&drawing).last().map(|l| l.0), Some(Ink::Warn));
    }

    #[test]
    fn a_lone_point_is_singular() {
        assert_eq!(points_text(0), "0 points");
        assert_eq!(points_text(1), "1 point");
        assert_eq!(points_text(2), "2 points");
    }
}
