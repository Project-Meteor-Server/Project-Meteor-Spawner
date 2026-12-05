// The settings page and the "are you sure" dialog.

use super::{App, Confirm, Pending};
use crate::settings::{Folder, Settings, FOLDERS};
use crate::theme::{self, icon, motion};
use egui::{Align, CornerRadius, Key, Layout, Margin, RichText, Stroke, Ui, Vec2};
use std::path::Path;

const SETTINGS_WIDTH: f32 = 680.0;
const FOLDERS_NOTE: &str =
    "The app only reads inside these folders. It writes only region files, and a \
                            copy of the server data in its cache folder.";
const REDUCE_MOTION_NOTE: &str =
    "Things change at once instead of fading or sliding, and the camera jumps instead of flying.";
const RELOAD_WARNING: &str =
    "Changing folders reloads the zone, and its regions have changes that aren't saved.";

// The page's top bar. True when its close button was clicked.
fn settings_title(ui: &mut Ui) -> bool {
    let mut close = false;
    let size = Vec2::new(ui.available_width(), 64.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        // Room for the window buttons, which sit on top of the page on macOS.
        ui.add_space(if cfg!(target_os = "macos") {
            84.0
        } else {
            24.0
        });
        let title = RichText::new("Settings")
            .size(theme::FS_LG)
            .color(theme::TEXT_STRONG)
            .strong();
        ui.label(title);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(24.0);
            close = theme::icon_button(ui, icon::CLOSE, false, true).clicked();
            let key = RichText::new("esc")
                .font(theme::mono(theme::FS_XS))
                .color(theme::TEXT_FAINT);
            ui.label(key);
        });
    });
    close
}

fn folder_fields(ui: &mut Ui, draft: &mut Settings) {
    let heading = RichText::new("Folders")
        .size(theme::FS_LG)
        .color(theme::TEXT_STRONG)
        .strong();
    ui.label(heading);
    theme::hint(ui, FOLDERS_NOTE);
    for folder in &FOLDERS {
        ui.add_space(10.0);
        folder_field(ui, folder, (folder.get)(draft));
    }
}

fn folder_field(ui: &mut Ui, folder: &Folder, value: &mut String) {
    const BROWSE_WIDTH: f32 = 96.0;
    let name = if folder.required {
        folder.name.to_owned()
    } else {
        format!("{} (optional)", folder.name)
    };
    ui.label(
        RichText::new(name)
            .size(theme::FS_SM)
            .color(theme::TEXT_MUTED),
    );
    ui.horizontal(|ui| {
        let field = egui::TextEdit::singleline(value)
            .font(theme::mono(theme::FS_SM))
            .desired_width(ui.available_width() - BROWSE_WIDTH - 8.0)
            .margin(Margin::symmetric(10, 8));
        ui.add(field);
        let browse = egui::Button::new("Browse").min_size(Vec2::new(BROWSE_WIDTH, 34.0));
        if ui.add(browse).clicked() {
            let mut dialog = rfd::FileDialog::new().set_title(format!("{} folder", folder.name));
            if Path::new(value.as_str()).is_dir() {
                dialog = dialog.set_directory(value.as_str());
            }
            if let Some(dir) = dialog.pick_folder() {
                *value = dir.to_string_lossy().into_owned();
            }
        }
    });
    theme::hint(ui, folder.hint);
}

impl App {
    pub(super) fn settings_page(&mut self, ui: &mut Ui, shown: f32) {
        let Some(mut draft) = self.settings_draft.clone() else {
            return;
        };
        let mut close = ui.input(|i| i.key_pressed(Key::Escape)) && self.confirm.is_none();
        let mut save = false;
        egui::Frame::new().fill(theme::SURFACE_2).show(ui, |ui| {
            close |= settings_title(ui);
            theme::hairline(ui);
            let scroll = egui::ScrollArea::vertical().auto_shrink(false);
            scroll.show(ui, |ui| {
                let side = ((ui.available_width() - SETTINGS_WIDTH) / 2.0).max(24.0);
                let rise = motion::enter(ui, shown);
                ui.add_space(20.0 + rise);
                ui.horizontal_top(|ui| {
                    ui.add_space(side);
                    ui.vertical(|ui| {
                        ui.set_width(SETTINGS_WIDTH.min(ui.available_width() - 24.0));
                        folder_fields(ui, &mut draft);
                        ui.add_space(20.0);
                        self.motion_switch(ui);
                        ui.add_space(20.0);
                        let (saved, cancelled) = self.settings_buttons(ui, &draft);
                        save = saved;
                        close |= cancelled;
                        ui.add_space(24.0);
                    });
                });
            });
        });
        if save {
            self.save_settings(ui.ctx(), draft);
        } else if close {
            self.settings_draft = None;
        } else {
            self.settings_draft = Some(draft);
        }
    }

    fn motion_switch(&mut self, ui: &mut Ui) {
        let heading = RichText::new("Motion")
            .size(theme::FS_LG)
            .color(theme::TEXT_STRONG)
            .strong();
        ui.label(heading);
        if ui
            .checkbox(&mut self.prefs.reduce_motion, "Reduce motion")
            .changed()
        {
            motion::set_reduced(ui.ctx(), self.prefs.reduce_motion);
        }
        theme::hint(ui, REDUCE_MOTION_NOTE);
    }

    // What is wrong, if anything, then Cancel and Save. Returns which of the two was clicked.
    fn settings_buttons(&self, ui: &mut Ui, draft: &Settings) -> (bool, bool) {
        let (mut save, mut cancel) = (false, false);
        ui.horizontal(|ui| {
            let missing = draft.missing();
            let problem = if !self.settings_error.is_empty() {
                self.settings_error.clone()
            } else if missing.is_empty() {
                String::new()
            } else {
                format!("Not set: {}.", missing.join(", "))
            };
            ui.label(
                RichText::new(problem)
                    .size(theme::FS_SM)
                    .color(theme::DANGER),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().button_padding = Vec2::new(14.0, 8.0);
                save = theme::primary(ui, "Save", true).clicked();
                cancel = theme::ghost(ui, "Cancel", true).clicked();
            });
        });
        (save, cancel)
    }

    fn save_settings(&mut self, ctx: &egui::Context, draft: Settings) {
        if draft == self.settings {
            self.settings_draft = None;
        } else if self.dirty {
            self.settings_draft = Some(draft.clone());
            self.confirm = Some(Confirm {
                title: "Discard unsaved changes?",
                body: RELOAD_WARNING.into(),
                action: "Discard",
                then: Pending::SaveSettings(draft),
            });
        } else {
            self.apply_settings(ctx, draft);
        }
    }

    pub(super) fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let shown = motion::toggle(
            ctx,
            egui::Id::unique("confirm-shown"),
            self.confirm.is_some(),
            motion::STATE,
        );
        let Some(confirm) = &self.confirm else { return };
        let mut answer = None;
        let frame = egui::Frame::new()
            .fill(theme::SURFACE_2)
            .stroke(Stroke::new(1.0, theme::LINE_STRONG))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(20));
        let modal = egui::Modal::new(egui::Id::unique("confirm"))
            .frame(frame)
            .backdrop_color(theme::SCRIM.gamma_multiply(shown))
            .show(ctx, |ui| {
                ui.multiply_opacity(shown);
                ui.set_width(400.0);
                ui.label(
                    RichText::new(confirm.title)
                        .size(theme::FS_LG)
                        .color(theme::TEXT_STRONG)
                        .strong(),
                );
                ui.label(RichText::new(&confirm.body).color(theme::TEXT_MUTED));
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().button_padding = Vec2::new(14.0, 8.0);
                    if theme::danger(ui, confirm.action).clicked() {
                        answer = Some(true);
                    }
                    if theme::ghost(ui, "Cancel", true).clicked() {
                        answer = Some(false);
                    }
                });
            });
        if modal.should_close() {
            answer = answer.or(Some(false));
        }
        if let Some(yes) = answer {
            let then = self.confirm.take().map(|c| c.then);
            if let (true, Some(then)) = (yes, then) {
                self.run(ctx, then);
            }
        }
    }
}
