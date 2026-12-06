// The settings page and the "are you sure" dialog.

use super::{App, Confirm, Msg, Pending};
use crate::cache::{self, Kept, KEPT};
use crate::settings::{Folder, Settings, FOLDERS};
use crate::theme::{self, icon, motion};
use egui::{Align, Align2, CornerRadius, Key, Layout, Margin, RichText, Sense, Stroke, Ui, Vec2};
use std::path::Path;

const SETTINGS_WIDTH: f32 = 680.0;
const FOLDERS_NOTE: &str =
    "The app only reads inside these folders. It writes only region files, and its \
                            caches in the system cache folder.";
const CACHES_NOTE: &str =
    "What the app keeps so that it starts and opens zones faster. Clearing is safe: what \
                           is cleared is read or built again the next time it is needed, and \
                           that one time is slower.";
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
        let unset = (folder.unset)(draft).unwrap_or_default();
        folder_field(ui, folder, (folder.get)(draft), &unset);
    }
}

// What is wrong with a folder typed or picked, if the app can tell. Looked up again only when
// the text changes, so the disk is not read on every frame.
fn folder_problem(ui: &Ui, folder: &Folder, value: &str) -> Option<&'static str> {
    type Checked = (String, Option<&'static str>);
    let find = folder.find.filter(|_| !value.trim().is_empty())?;
    let id = egui::Id::unique(("folder-checked", folder.name));
    let checked = ui.data(|d| d.get_temp::<Checked>(id));
    if let Some((_, problem)) = checked.filter(|(text, _)| text == value) {
        return problem;
    }
    let problem = find(Path::new(value.trim())).err();
    ui.data_mut(|d| d.insert_temp::<Checked>(id, (value.to_owned(), problem)));
    problem
}

// `unset` is the folder used while the field is empty, shown in its place.
fn folder_field(ui: &mut Ui, folder: &Folder, value: &mut String, unset: &str) {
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
            .hint_text(RichText::new(unset).font(theme::mono(theme::FS_SM)))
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
                // A pick of Meteor's Data folder, say, is taken as the sql folder inside it.
                let found = folder.find.and_then(|find| find(&dir).ok());
                *value = found.unwrap_or(dir).to_string_lossy().into_owned();
            }
        }
    });
    theme::hint(ui, folder.hint);
    let problem = folder_problem(ui, folder, value);
    let key = ("folder", folder.name);
    theme::problem(ui, key, problem.is_some(), problem.unwrap_or_default(), 0.0);
}

// What the Caches part of the settings page shows.
#[derive(Default)]
pub(super) struct Caches {
    // Bytes kept of each kind, in `KEPT`'s order, once measured.
    sizes: Option<[u64; 3]>,
    // The sizes may have changed since they were measured.
    pub(super) stale: bool,
    // A measure or a clear is running.
    busy: bool,
    error: String,
}

impl Caches {
    pub(super) fn measured(&mut self, sizes: [u64; 3], error: Option<String>) {
        self.busy = false;
        self.sizes = Some(sizes);
        self.error = error.unwrap_or_default();
    }
}

// A kind of cache as the page lists it: its name and what it holds.
fn kept_words(kept: Kept) -> (&'static str, &'static str) {
    match kept {
        Kept::Catalog => (
            "SQL",
            "Zones, monsters and legacy spawn points, read from the SQL files.",
        ),
        Kept::Collision => (
            "Collision",
            "The ground and walls of each zone you have opened.",
        ),
        Kept::Navmesh => (
            "Navmesh",
            "Where monsters can walk in each zone you have opened.",
        ),
    }
}

// A cache's size as the page says it.
fn size_text(bytes: u64) -> String {
    if bytes == 0 {
        return "Empty".to_owned();
    }
    let megabytes = bytes as f64 / f64::from(1u32 << 20);
    format!("{:.1} MB", megabytes.max(0.1))
}

// One kind of cache: its name, how much of it is kept, what it is and a button that clears it.
// True when the button was clicked.
fn cache_row(ui: &mut Ui, kept: Kept, bytes: Option<u64>, ready: bool) -> bool {
    const SIZE_WIDTH: f32 = 64.0;
    let (name, what) = kept_words(kept);
    let mut clear = false;
    theme::field_row(ui, name, |ui| {
        let size = bytes.map(size_text).unwrap_or_default();
        let id = egui::Id::unique(("cache-size", name));
        let shown = motion::appear(ui.ctx(), id, &size, motion::STATE);
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(SIZE_WIDTH, theme::FIELD_H), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            size,
            theme::mono(theme::FS_XS),
            theme::TEXT.gamma_multiply(shown),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let full = bytes.is_some_and(|bytes| bytes > 0);
            clear = theme::small(ui, "Clear", ready && full).clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let what = RichText::new(what)
                    .size(theme::FS_SM)
                    .color(theme::TEXT_FAINT);
                ui.add(egui::Label::new(what).truncate());
            });
        });
    });
    clear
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
                        self.caches_section(ui);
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

    fn caches_section(&mut self, ui: &mut Ui) {
        if (self.caches.sizes.is_none() || self.caches.stale) && !self.caches.busy {
            self.tidy_caches(ui.ctx(), Vec::new());
        }
        let (sizes, ready) = (self.caches.sizes, !self.caches.busy);
        let mut clear = None;
        ui.horizontal(|ui| {
            let heading = RichText::new("Caches")
                .size(theme::FS_LG)
                .color(theme::TEXT_STRONG)
                .strong();
            ui.label(heading);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let any = sizes.is_some_and(|sizes| sizes.iter().any(|&bytes| bytes > 0));
                if theme::small(ui, "Clear all", ready && any).clicked() {
                    clear = Some(KEPT.to_vec());
                }
            });
        });
        theme::hint(ui, CACHES_NOTE);
        ui.add_space(4.0);
        for (at, &kept) in KEPT.iter().enumerate() {
            if cache_row(ui, kept, sizes.map(|sizes| sizes[at]), ready) {
                clear = Some(vec![kept]);
            }
        }
        let error = &self.caches.error;
        theme::problem(ui, "caches", !error.is_empty(), error, 0.0);
        if let Some(kinds) = clear {
            self.tidy_caches(ui.ctx(), kinds);
        }
    }

    // Clears these kinds of cache, then measures what is kept. Off the main thread: the
    // folder may be on a slow disk.
    fn tidy_caches(&mut self, ctx: &egui::Context, clear: Vec<Kept>) {
        self.caches.stale = false;
        let Some(root) = cache::root() else {
            self.caches.sizes = Some([0; 3]);
            return;
        };
        self.caches.busy = true;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let error = cache::clear(&root, &clear).err();
            let _ = tx.send(Msg::Caches(cache::sizes(&root), error));
            ctx.request_repaint();
        });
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
        if draft == self.settings.draft() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_said_in_megabytes() {
        assert_eq!(size_text(0), "Empty");
        assert_eq!(size_text(1), "0.1 MB");
        assert_eq!(size_text(653_657), "0.6 MB");
        assert_eq!(size_text(19_642_572), "18.7 MB");
        assert_eq!(size_text(512 << 20), "512.0 MB");
    }
}
