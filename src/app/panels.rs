// The header, the two side panels and the status bar.

use super::{App, LeftTab, Scope, Tool, MOD};
use crate::data::{ActorClass, Zone};
use crate::regions::{polygon_area, Nm, Num, Region};
use crate::theme::motion;
use crate::theme::{self, icon};
use egui::{Align, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Ui, Vec2};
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
                if self.dirty {
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(6.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.0, theme::ACCENT);
                }
                let path = match (self.zone(), self.settings.regions_dir.is_empty()) {
                    (Some(z), false) => Path::new(&self.settings.regions_dir)
                        .join(z.region_file())
                        .display()
                        .to_string(),
                    _ => String::new(),
                };
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(path)
                                .font(theme::mono(theme::FS_XS))
                                .color(theme::TEXT_FAINT),
                        )
                        .truncate(),
                    );
                });
            });
        });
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
        let mut clicked = None;
        let mut framed = None;
        egui::Frame::new()
            .inner_margin(Margin::symmetric(8, 8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let Some(doc) = &self.doc else { return };
                if doc.regions.is_empty() {
                    theme::hint(ui, "No regions yet. Pick an actor class, then draw (R).");
                    return;
                }
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                    ui,
                    28.0,
                    doc.regions.len(),
                    |ui, range| {
                        for r in &doc.regions[range] {
                            let levels = format!("{}–{}", r.min_level, r.max_level);
                            let meta = format!("×{} · {levels}", r.max_up);
                            let on = self.selected.as_deref() == Some(r.id.as_str());
                            let row = theme::row(
                                ui,
                                &theme::Row {
                                    key: egui::Id::unique(("region", &r.id)),
                                    swatch: Some(theme::class_color(r.actor_class_id)),
                                    star: !r.nm.is_empty(),
                                    name: &r.name,
                                    meta: &meta,
                                    on,
                                },
                            );
                            if row.double_clicked() {
                                framed = Some(r.id.clone());
                            } else if row.clicked() {
                                clicked = Some(r.id.clone());
                            }
                        }
                    },
                );
            });
        if let Some(id) = clicked {
            self.select(Some(id));
        }
        if let Some(id) = framed {
            self.select(Some(id.clone()));
            self.frame_region(&id);
        }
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
        region_title(ui, &region);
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

    pub(super) fn statusbar(&self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(12.0);
            let status = if self.status.is_empty() {
                "Ready"
            } else {
                &self.status
            };
            // New text arrives bright, then settles.
            let settled =
                motion::appear(ui.ctx(), ui.scope_id().with("status"), status, motion::MOVE);
            let color = theme::mix(theme::TEXT, theme::TEXT_FAINT, settled);
            ui.add(
                egui::Label::new(RichText::new(status).size(theme::FS_XS).color(color)).truncate(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                if let Some(h) = self.hover.filter(|_| self.tool == Tool::Draw) {
                    ui.label(
                        RichText::new(format!("{:.1}, {:.1}, {:.1}", h.x, h.y, h.z))
                            .font(theme::mono(theme::FS_XS))
                            .color(theme::TEXT_FAINT),
                    );
                }
            });
        });
    }
}

const HELP_CAMERA: &str =
    "right-drag to look, WASD to move, Q/E down/up, Shift to boost, wheel for speed.";
const HELP_REGIONS: &str = "click one to select it. Pick an actor class on the left, then press R \
                            (or the draw tool) and click points on the ground.";

fn section(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::new().inner_margin(Margin::same(12));
    frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        add(ui);
    });
    theme::hairline(ui);
}

fn number(ui: &mut Ui, text: &str, value: &mut u32, lo: u32, hi: u32) {
    ui.vertical(|ui| {
        theme::label(ui, text);
        let field = egui::DragValue::new(value).range(lo..=hi).speed(0.2);
        ui.add_sized([ui.available_width(), 28.0], field);
    });
}

fn region_title(ui: &mut Ui, region: &Region) {
    let size = Vec2::new(ui.available_width(), theme::HEADER_H);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.add_space(12.0);
        let (swatch, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
        let color = theme::class_color(region.actor_class_id);
        ui.painter()
            .rect_filled(swatch, CornerRadius::same(2), color);
        let name = RichText::new(&region.name)
            .color(theme::TEXT_STRONG)
            .strong();
        ui.add(egui::Label::new(name).truncate());
    });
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
                let field = egui::DragValue::new(&mut percent)
                    .range(0.0..=100.0)
                    .speed(0.1)
                    .max_decimals(1);
                if ui.add_sized([ui.available_width(), 28.0], field).changed() {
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
