// The class picker: one dialog for a new region's class, a region's class and its NM lottery.

use super::{floating, App, Tool};
use crate::data::ActorClass;
use crate::inspect::grouped;
use crate::list;
use crate::pick::{self, Column, Filter, Here, Scope, Source, Target};
use crate::theme::{self, icon, motion};
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Align2, CornerRadius, EventFilter, FontId, Id, Key, Layout, Margin, Modifiers, Pos2,
    Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use std::collections::HashMap;

// The dialog at its biggest, and the window left showing around it.
const SIZE: Vec2 = Vec2::new(1080.0, 742.0);
const AROUND: f32 = 24.0;
// Inside the dialog's outline, which `floating` rounds by 8.
const CORNER: u8 = 7;
const STRIP_H: f32 = 40.0;
const SIDE_W: f32 = 196.0;
const SEARCH_H: f32 = 52.0;
const HEAD_H: f32 = 26.0;
const ROW_H: f32 = 32.0;
const FOOT_H: f32 = 112.0;
// From a row's edge to its first and last words.
const ROW_PAD: f32 = 12.0;
// From a row's left edge to the class's name, past its swatch.
const NAME_AT: f32 = 30.0;

pub(super) struct Picker {
    target: Target,
    // The target's region as the list names it. Empty for a new region.
    region: String,
    scope: Scope,
    genus: Option<String>,
    query: String,
    // The class the arrow keys are on. Enter and the button pick it.
    lit: Option<u32>,
    every_genus: bool,
    // What the open zone has of each class, and the lists made from it. They are made when the
    // dialog opens and again when what narrows the list changes.
    here: HashMap<u32, Here>,
    counts: [usize; 5],
    genera: Vec<(String, usize)>,
    rows: Vec<usize>,
    // The lit row is to be scrolled into view.
    reveal: bool,
    // Answered, and fading out.
    closing: bool,
}

impl Picker {
    fn narrow(&mut self, classes: &[ActorClass], recent: &[u32]) {
        let source = Source {
            classes,
            here: &self.here,
            recent,
        };
        self.genera = source.genera(self.scope);
        self.rows = source.listed(&Filter {
            scope: self.scope,
            genus: self.genus.as_deref(),
            query: &self.query,
        });
        let listed = |id: u32| self.rows.iter().any(|&i| classes[i].id == id);
        if !self.lit.is_some_and(listed) {
            self.lit = self.rows.first().map(|&i| classes[i].id);
        }
        self.reveal = true;
    }

    fn lit_row(&self, classes: &[ActorClass]) -> Option<usize> {
        let lit = self.lit?;
        self.rows.iter().position(|&i| classes[i].id == lit)
    }
}

enum Answer {
    Stay,
    Cancel,
    Pick(u32),
}

fn search_id() -> Id {
    Id::unique("picker-search")
}

fn scope_id(scope: Scope) -> Id {
    Id::unique(("picker-scope", scope.label()))
}

impl App {
    // Open and not yet answered.
    pub(super) fn picking(&self) -> bool {
        self.picker.as_ref().is_some_and(|p| !p.closing)
    }

    pub(super) fn open_picker(&mut self, target: Target) {
        let Some(doc) = &self.doc else { return };
        let legacy = self.catalog.legacy.get(&self.zone_id);
        let here = pick::here(legacy.map_or(&[], Vec::as_slice), &doc.regions);
        let classes = &self.catalog.classes;
        let source = Source {
            classes,
            here: &here,
            recent: &self.recent,
        };
        let counts = source.counts();
        let own = match &target {
            Target::NewRegion => None,
            Target::Class(id) | Target::Lottery(id) => doc.regions.iter().position(|r| &r.id == id),
        };
        let region = own.map_or_else(String::new, |at| {
            let number = list::numbers(&doc.regions).get(at).copied().unwrap_or(1);
            list::shown_name(&doc.regions[at], number)
        });
        let (scope, lit) = match &target {
            Target::Lottery(_) => (Scope::Nm, None),
            Target::Class(_) => (Scope::Here, own.map(|at| doc.regions[at].actor_class_id)),
            Target::NewRegion => (Scope::Here, self.class_id),
        };
        // A zone with nothing in it yet starts on the classes that can spawn at all.
        let empty = Scope::EVERY
            .into_iter()
            .zip(counts)
            .any(|(s, classes)| s == scope && classes == 0);
        let mut picker = Picker {
            target,
            region,
            scope: if empty { Scope::Pools } else { scope },
            genus: None,
            query: String::new(),
            lit,
            every_genus: false,
            here,
            counts,
            genera: Vec::new(),
            rows: Vec::new(),
            reveal: true,
            closing: false,
        };
        picker.narrow(classes, &self.recent);
        self.picker = Some(picker);
    }

    fn picked(&mut self, target: &Target, id: u32) {
        let Some(class) = self.catalog.class(id).cloned() else {
            return;
        };
        pick::remember(&mut self.recent, id);
        match target {
            Target::NewRegion => {
                self.class_id = Some(id);
                self.set_tool(Tool::Draw);
            }
            Target::Class(region) => self.edit_region(region, true, |r| pick::use_class(r, &class)),
            Target::Lottery(region) => self.edit_region(region, true, |r| {
                pick::add_nm(r, &class);
            }),
        }
    }

    pub(super) fn picker_dialog(&mut self, ctx: &egui::Context) {
        let shown = motion::toggle(
            ctx,
            Id::unique("picker-shown"),
            self.picking(),
            motion::STATE,
        );
        let Some(mut picker) = self.picker.take() else {
            return;
        };
        if picker.closing && shown <= 0.0 {
            return;
        }
        let screen = ctx.content_rect();
        let room = (screen.size() - Vec2::splat(2.0 * AROUND)).max(Vec2::ZERO);
        let size = SIZE.min(room);
        let scrim = theme::SCRIM.gamma_multiply(shown);
        let id = Id::unique("picker");
        let mut answer = Answer::Stay;
        if picker.closing {
            // It leaves by fading where it is, and nothing waits on it meanwhile.
            egui::Modal::default_area(id)
                .interactable(false)
                .show(ctx, |ui| {
                    ui.painter().rect_filled(screen, 0.0, scrim);
                    self.picker_frame(ui, &mut picker, size, shown);
                });
        } else {
            let rise = Vec2::new(0.0, (1.0 - shown) * motion::RISE);
            let area = egui::Modal::default_area(id).anchor(Align2::CENTER_CENTER, rise);
            let modal = egui::Modal::new(id)
                .area(area)
                .frame(egui::Frame::NONE)
                .backdrop_color(scrim)
                .show(ctx, |ui| {
                    // The quit dialog may be over this one.
                    if self.confirm.is_none() {
                        answer = picker_keys(ctx, &mut picker, &self.catalog.classes);
                    }
                    let asked = self.picker_frame(ui, &mut picker, size, shown);
                    if matches!(answer, Answer::Stay) {
                        answer = asked;
                    }
                });
            let close = self.confirm.is_none() && modal.should_close();
            if close && matches!(answer, Answer::Stay) {
                answer = Answer::Cancel;
            }
        }
        // Enter and a double-click reach here whether or not the button is lit.
        if let Answer::Pick(class) = answer {
            let class = self.catalog.class(class);
            if !class.is_some_and(|class| self.offer(&picker, class).can) {
                answer = Answer::Stay;
            }
        }
        if !matches!(answer, Answer::Stay) {
            picker.closing = true;
            if let Some(focused) = ctx.memory(egui::Memory::focused) {
                ctx.memory_mut(|m| m.surrender_focus(focused));
            }
        }
        let target = picker.target.clone();
        self.picker = Some(picker);
        if let Answer::Pick(class) = answer {
            self.picked(&target, class);
        }
    }

    // What picking a class would do, for the button and for Enter.
    fn offer(&self, picker: &Picker, class: &ActorClass) -> pick::Offer {
        let region = match &picker.target {
            Target::NewRegion => None,
            Target::Class(id) | Target::Lottery(id) => {
                let regions = self.doc.as_ref().map_or(&[][..], |d| &d.regions);
                regions.iter().find(|r| &r.id == id)
            }
        };
        pick::offer(&picker.target, region, class, picker.here.get(&class.id))
    }

    // The dialog itself. What it answers counts only while it is open.
    fn picker_frame(&self, ui: &mut Ui, picker: &mut Picker, size: Vec2, shown: f32) -> Answer {
        let mut answer = Answer::Stay;
        ui.multiply_opacity(shown);
        floating().show(ui, |ui| {
            let (all, _) = ui.allocate_exact_size(size, Sense::hover());
            let (top, body) = all.split_top_bottom_at_y(all.top() + STRIP_H);
            let (left, main) = body.split_left_right_at_x(body.left() + SIDE_W);
            let (search, rest) = main.split_top_bottom_at_y(main.top() + SEARCH_H);
            let (head, rest) = rest.split_top_bottom_at_y(rest.top() + HEAD_H);
            let (rows, foot) = rest.split_top_bottom_at_y((rest.bottom() - FOOT_H).max(rest.top()));
            self.strip(ui, top, picker);
            let line = Stroke::new(1.0, theme::LINE);
            ui.painter().vline(left.right(), left.y_range(), line);

            let classes = &self.catalog.classes;
            let left = left.shrink2(Vec2::new(8.0, 0.0));
            let mut narrowed = filters(&mut child(ui, left, "side"), picker);
            narrowed |= search_row(&mut child(ui, search, "search"), picker);
            if narrowed {
                picker.narrow(classes, &self.recent);
            }

            let table = head.shrink2(Vec2::new(6.0, 0.0)).x_range();
            let head = Rect::from_x_y_ranges(table, head.y_range());
            let rows = Rect::from_x_y_ranges(table, rows.y_range());
            let columns = pick::columns(head.width() - ROW_PAD - NAME_AT);
            heads(ui, head, &columns);
            if let Some(class) = class_rows(&mut child(ui, rows, "rows"), picker, classes, &columns)
            {
                answer = Answer::Pick(class);
            }

            let round = CornerRadius {
                se: CORNER,
                ..CornerRadius::ZERO
            };
            ui.painter().rect_filled(foot, round, theme::SURFACE_1);
            ui.painter().hline(foot.x_range(), foot.top(), line);
            let lit = picker.lit.and_then(|id| self.catalog.class(id));
            let offer = lit.map(|class| self.offer(picker, class));
            let none = Here::default();
            let here = lit.and_then(|class| picker.here.get(&class.id));
            let foot = foot.shrink2(Vec2::new(14.0, 12.0));
            let said = Said {
                class: lit,
                here: here.unwrap_or(&none),
                offer: offer.as_ref(),
            };
            match footer(ui, foot, &said) {
                Answer::Stay => {}
                asked => answer = asked,
            }
        });
        answer
    }

    // Says what the pick is for, and the two keys that end it.
    fn strip(&self, ui: &Ui, rect: Rect, picker: &Picker) {
        let painter = ui.painter_at(rect);
        let round = CornerRadius {
            nw: CORNER,
            ne: CORNER,
            ..CornerRadius::ZERO
        };
        painter.rect_filled(
            rect,
            round,
            theme::mix(theme::SURFACE_2, theme::ACCENT, 0.08),
        );
        let line = theme::mix(theme::LINE_STRONG, theme::ACCENT, 0.3);
        painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, line));
        let y = rect.center().y;
        let mut right = rect.right() - 12.0;
        for (key, does) in [("Esc", "cancels"), ("Enter", "picks")] {
            let font = FontId::proportional(theme::FS_XS);
            let does = painter.layout_no_wrap(does.to_owned(), font, theme::TEXT_MUTED);
            right -= does.size().x;
            painter.galley(
                Pos2::new(right, y - does.size().y / 2.0),
                does,
                theme::TEXT_MUTED,
            );
            right = theme::key_cap(&painter, Pos2::new(right - 6.0, y), key).left() - 14.0;
        }
        let drawing = self.tool == Tool::Draw;
        let (what, then) = pick::purpose(&picker.target, &picker.region, drawing);
        let mut job = LayoutJob::default();
        let font = FontId::proportional(theme::FS_SM);
        let runs = [
            ("Picking for ", theme::ACCENT),
            (what.as_str(), theme::TEXT_STRONG),
            ("   ", theme::TEXT_MUTED),
            (then, theme::TEXT_MUTED),
        ];
        for (text, color) in runs {
            let format = egui::TextFormat::simple(font.clone(), color);
            job.append(text, 0.0, format);
        }
        let left = rect.left() + 14.0;
        job.wrap = TextWrapping::truncate_at_width((right - left).max(0.0));
        let line = painter.layout_job(job);
        painter.galley(Pos2::new(left, y - line.size().y / 2.0), line, theme::TEXT);
    }
}

// A part of the dialog, laid out in its own place.
fn child(ui: &mut Ui, rect: Rect, salt: &str) -> Ui {
    let builder = UiBuilder::new().max_rect(rect).id_salt(salt);
    let mut child = ui.new_child(builder.layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(rect.intersect(child.clip_rect()));
    child
}

// What the keys do while the search has the cursor: the arrows move the lit row, Enter picks it,
// and Tab goes to the filters and back.
fn picker_keys(ctx: &egui::Context, picker: &mut Picker, classes: &[ActorClass]) -> Answer {
    let focused = ctx.memory(egui::Memory::focused);
    if focused.is_none() {
        ctx.memory_mut(|m| m.request_focus(search_id()));
    }
    let searching = focused.is_none_or(|id| id == search_id());
    let none = Modifiers::NONE;
    let tab = ctx
        .input_mut(|i| i.consume_key(none, Key::Tab) | i.consume_key(Modifiers::SHIFT, Key::Tab));
    if !searching {
        if tab {
            ctx.memory_mut(|m| m.request_focus(search_id()));
        }
        return Answer::Stay;
    }
    if tab {
        ctx.memory_mut(|m| m.request_focus(scope_id(picker.scope)));
    }
    let (up, down, enter) = ctx.input_mut(|i| {
        (
            i.count_and_consume_key(none, Key::ArrowUp),
            i.count_and_consume_key(none, Key::ArrowDown),
            i.consume_key(none, Key::Enter),
        )
    });
    if up != down {
        let by = down as isize - up as isize;
        let at = pick::step(picker.lit_row(classes), by, picker.rows.len());
        picker.lit = at.map(|at| classes[picker.rows[at]].id);
        picker.reveal = true;
    }
    match picker.lit {
        Some(class) if enter => Answer::Pick(class),
        _ => Answer::Stay,
    }
}

// One line of the filters: what it keeps, and how many classes that is.
struct FilterRow<'a> {
    id: Id,
    label: &'a str,
    count: Option<usize>,
    on: bool,
}

fn filter_row(ui: &mut Ui, row: &FilterRow<'_>) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::new(ui.available_width(), 28.0));
    let response = ui.interact(rect, row.id, Sense::click());
    let focused = ui.memory(|m| m.has_focus(row.id));
    if focused {
        // Tab is kept from moving on to the next line: it goes back to the search.
        let filter = EventFilter {
            tab: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(row.id, filter));
    }
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let ctx = ui.ctx();
    let hover = motion::toggle(ctx, row.id.with("hover"), response.hovered(), motion::FAST);
    let lit = motion::toggle(ctx, row.id.with("on"), row.on, motion::STATE);
    let painter = ui.painter_at(rect);
    let round = CornerRadius::same(theme::R - 1);
    painter.rect_filled(rect, round, theme::SURFACE_3.gamma_multiply(hover.max(lit)));
    if focused {
        let ring = Stroke::new(1.0, theme::ACCENT);
        painter.rect_stroke(rect, round, ring, StrokeKind::Inside);
    }
    let y = rect.center().y;
    let mut right = rect.right() - 8.0;
    if let Some(count) = row.count {
        let text = grouped(count as u64);
        let count = painter.layout_no_wrap(text, theme::mono(theme::FS_XS), theme::TEXT_FAINT);
        right -= count.size().x;
        painter.galley(
            Pos2::new(right, y - count.size().y / 2.0),
            count,
            theme::TEXT_FAINT,
        );
        right -= 8.0;
    }
    let color = theme::mix(
        theme::mix(theme::TEXT_MUTED, theme::TEXT, hover),
        theme::TEXT_STRONG,
        lit,
    );
    let left = rect.left() + 8.0;
    let font = FontId::proportional(theme::FS_SM);
    let label = theme::cut(&painter, row.label, font, color, right - left);
    painter.galley(Pos2::new(left, y - label.size().y / 2.0), label, color);
    response
}

// The left column: which classes to list, then their genera. True when the list has to be made
// again.
fn filters(ui: &mut Ui, picker: &mut Picker) -> bool {
    let mut narrowed = false;
    let area = egui::ScrollArea::vertical().auto_shrink(false);
    area.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add_space(12.0);
        section(ui, "Show");
        for (scope, count) in Scope::EVERY.into_iter().zip(picker.counts) {
            let row = FilterRow {
                id: scope_id(scope),
                label: scope.label(),
                count: Some(count),
                on: picker.scope == scope,
            };
            if filter_row(ui, &row).clicked() && picker.scope != scope {
                picker.scope = scope;
                picker.genus = None;
                narrowed = true;
            }
        }
        if picker.genera.is_empty() {
            return;
        }
        ui.add_space(12.0);
        section(ui, "Genus");
        let shown = if picker.every_genus {
            picker.genera.len()
        } else {
            pick::GENERA_SHOWN
        };
        let mut chosen = None;
        for (genus, count) in picker.genera.iter().take(shown) {
            let on = picker.genus.as_deref() == Some(genus.as_str());
            let row = FilterRow {
                id: Id::unique(("picker-genus", genus)),
                label: genus,
                count: Some(*count),
                on,
            };
            if filter_row(ui, &row).clicked() {
                // A second click on the genus takes it off again.
                chosen = Some((!on).then(|| genus.clone()));
            }
        }
        if let Some(genus) = chosen {
            picker.genus = genus;
            narrowed = true;
        }
        let more = picker.genera.len().saturating_sub(pick::GENERA_SHOWN);
        if more > 0 {
            let label = if picker.every_genus {
                "Fewer".to_owned()
            } else {
                format!("{more} more")
            };
            let row = FilterRow {
                id: Id::unique("picker-more-genera"),
                label: &label,
                count: None,
                on: false,
            };
            if filter_row(ui, &row).clicked() {
                picker.every_genus = !picker.every_genus;
            }
        }
        ui.add_space(12.0);
    });
    narrowed
}

fn section(ui: &mut Ui, name: &str) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        theme::section_label(ui, name);
    });
    ui.add_space(2.0);
}

// The search, and the order the list is in. True when what is typed changed.
fn search_row(ui: &mut Ui, picker: &mut Picker) -> bool {
    let frame = egui::Frame::new().inner_margin(Margin {
        left: 14,
        right: 14,
        top: 12,
        bottom: 8,
    });
    let inner = frame.show(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            theme::meta(
                ui,
                if picker.scope == Scope::Recent {
                    "Last picked first"
                } else {
                    "By level here, then name"
                },
            );
            ui.add_space(4.0);
            let edit = egui::TextEdit::singleline(&mut picker.query)
                .id(search_id())
                .hint_text("Name, id, model or genus")
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(10, 7))
                // Tab is left to the dialog, which takes it to the filters.
                .event_filter(EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                });
            ui.add(edit).changed()
        })
        .inner
    });
    inner.inner
}

// Where each column starts in a row that spans `row`, and where the name has to end.
fn column_starts(row: Rect, columns: &[Column]) -> (Vec<f32>, f32) {
    let mut right = row.right() - ROW_PAD;
    let mut starts = vec![0.0; columns.len()];
    for (start, column) in starts.iter_mut().zip(columns).rev() {
        *start = right - column.width();
        right = *start - pick::COLUMN_GAP;
    }
    (starts, right)
}

fn heads(ui: &Ui, row: Rect, columns: &[Column]) {
    let painter = ui.painter_at(row);
    let font = FontId::proportional(theme::FS_XS);
    let title = |x: f32, text: &str| {
        let at = Pos2::new(x, row.center().y);
        painter.text(
            at,
            Align2::LEFT_CENTER,
            text,
            font.clone(),
            theme::TEXT_MUTED,
        );
    };
    title(row.left() + ROW_PAD, "Name");
    let (starts, _) = column_starts(row, columns);
    for (start, column) in starts.into_iter().zip(columns) {
        title(start, column.title());
    }
}

// The list. The class that was double-clicked, if one was.
fn class_rows(
    ui: &mut Ui,
    picker: &mut Picker,
    classes: &[ActorClass],
    columns: &[Column],
) -> Option<u32> {
    if picker.rows.is_empty() {
        let nothing = match (picker.scope, picker.query.trim().is_empty()) {
            (Scope::Recent, true) => "No class picked yet since the app started.",
            (Scope::Here, true) => "This zone has no legacy spawns or regions yet.",
            _ => "No class matches.",
        };
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(ROW_PAD);
            theme::hint(ui, nothing);
        });
        return None;
    }
    let reveal = std::mem::take(&mut picker.reveal)
        .then(|| picker.lit_row(classes))
        .flatten();
    let mut chosen = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    let area = egui::ScrollArea::vertical().auto_shrink(false);
    area.show_rows(ui, ROW_H, picker.rows.len(), |ui, range| {
        if let Some(at) = reveal {
            // Rows out of view are not laid out, so where the lit one would be is worked out.
            let top = ui.max_rect().top() + (at as f32 - range.start as f32) * ROW_H;
            let row = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=top + ROW_H);
            ui.scroll_to_rect_animation(row, None, egui::style::ScrollAnimation::none());
        }
        for &i in &picker.rows[range] {
            let class = &classes[i];
            let row = ClassRow {
                class,
                here: picker.here.get(&class.id),
                columns,
                lit: picker.lit == Some(class.id),
            };
            let row = class_row(ui, &row);
            if row.double_clicked() {
                chosen = Some(class.id);
            } else if row.clicked() {
                picker.lit = Some(class.id);
            }
        }
    });
    chosen
}

struct ClassRow<'a> {
    class: &'a ActorClass,
    here: Option<&'a Here>,
    columns: &'a [Column],
    lit: bool,
}

fn class_row(ui: &mut Ui, row: &ClassRow<'_>) -> egui::Response {
    let size = Vec2::new(ui.available_width(), ROW_H);
    // Not one of the dialog's stops for the keys: the arrows move the lit row instead.
    let (rect, response) = ui.allocate_exact_size(size, Sense::CLICK);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let class = row.class;
    let painter = ui.painter_at(rect);
    let key = Id::unique(("picker-class", class.id));
    let hover = motion::toggle(
        ui.ctx(),
        key.with("hover"),
        response.hovered(),
        motion::FAST,
    );
    let lit = motion::toggle(ui.ctx(), key.with("on"), row.lit, motion::STATE);
    theme::row_back(&painter, rect, hover, lit);
    let y = rect.center().y;
    let none = Here::default();
    let here = row.here.unwrap_or(&none);
    let (starts, name_end) = column_starts(rect, row.columns);
    for (start, column) in starts.into_iter().zip(row.columns) {
        let text = match column {
            Column::Id => class.id.to_string(),
            Column::Model => class.model.clone(),
            Column::Genus => class.genus.clone(),
            Column::Pools => pick::pools(class),
            Column::Legacy => pick::legacy(here),
            Column::Regions => pick::used(here),
        };
        let (font, color) = match column {
            Column::Genus => (FontId::proportional(theme::FS_SM), theme::TEXT),
            _ => (theme::mono(theme::FS_XS), theme::TEXT_MUTED),
        };
        let cell = theme::cut(&painter, &text, font, color, column.width());
        painter.galley(Pos2::new(start, y - cell.size().y / 2.0), cell, color);
    }
    let swatch = Rect::from_min_size(Pos2::new(rect.left() + ROW_PAD, y - 4.0), Vec2::splat(8.0));
    painter.rect_filled(swatch, CornerRadius::same(2), theme::class_color(class.id));
    let left = rect.left() + NAME_AT;
    let star = if class.nm { 17.0 } else { 0.0 };
    let color = theme::mix(theme::TEXT, theme::TEXT_STRONG, hover.max(lit));
    let font = FontId::proportional(theme::FS_NAV);
    let label = list::class_label(class.id, &class.name);
    let name = theme::cut(&painter, &label, font, color, name_end - left - star);
    let name_right = left + name.size().x;
    painter.galley(Pos2::new(left, y - name.size().y / 2.0), name, color);
    if class.nm {
        let at = Pos2::new(name_right + 6.0, y);
        let font = theme::icons(11.0);
        painter.text(at, Align2::LEFT_CENTER, icon::STAR, font, theme::MENTION);
    }
    response
}

// What the foot of the dialog says.
struct Said<'a> {
    // The lit class, with what the zone has of it and what picking it would do.
    class: Option<&'a ActorClass>,
    here: &'a Here,
    offer: Option<&'a pick::Offer>,
}

// The lit class in full, and the buttons.
fn footer(ui: &mut Ui, rect: Rect, said: &Said<'_>) -> Answer {
    let mut answer = Answer::Stay;
    let (top, _) = rect.split_top_bottom_at_y(rect.top() + 32.0);
    let mut left = rect.right();
    let mut buttons = child(ui, top, "buttons");
    buttons.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().button_padding = Vec2::new(14.0, 8.0);
        let (text, can) = said
            .offer
            .map_or(("Pick", false), |offer| (offer.action.as_str(), offer.can));
        if theme::primary(ui, text, can).clicked() {
            if let Some(class) = said.class {
                answer = Answer::Pick(class.id);
            }
        }
        let cancel = theme::ghost(ui, "Cancel", true);
        if cancel.clicked() {
            answer = Answer::Cancel;
        }
        left = cancel.rect.left();
    });
    if let Some(offer) = said.offer {
        // Why the pick can't be made stands out; what it sets does not.
        let color = if offer.can {
            theme::TEXT_MUTED
        } else {
            theme::MENTION
        };
        let at = Pos2::new(rect.right(), top.bottom() + 8.0);
        let font = theme::mono(theme::FS_XS);
        let note = ui
            .painter()
            .text(at, Align2::RIGHT_TOP, &offer.note, font, color);
        left = left.min(note.left());
    }

    let words = Rect::from_min_max(rect.min, Pos2::new(left - 14.0, rect.bottom()));
    let ui = &mut child(ui, words, "class");
    ui.spacing_mut().item_spacing.y = 4.0;
    let Some(class) = said.class else {
        theme::hint(ui, "No class to pick.");
        return answer;
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        super::panels::swatch(ui, class.id);
        let name = list::class_label(class.id, &class.name);
        let name = RichText::new(name)
            .size(theme::FS_LG)
            .color(theme::TEXT_STRONG);
        ui.add(egui::Label::new(name).truncate());
        theme::meta(ui, class.id.to_string());
        if class.nm {
            theme::meta_in(ui, "NM", theme::MENTION);
        }
    });
    let path = if class.class_path.is_empty() {
        "(no class path)"
    } else {
        &class.class_path
    };
    let path = RichText::new(path)
        .font(theme::mono(theme::FS_XS))
        .color(theme::TEXT_MUTED);
    ui.add(egui::Label::new(path).truncate());
    // Two lines at most, so a narrow dialog cuts the words and not the letters.
    let font = FontId::proportional(theme::FS_SM);
    let detail = pick::detail(class, said.here);
    let mut job = LayoutJob::simple(detail, font, theme::TEXT, ui.available_width());
    job.wrap.max_rows = 2;
    let detail = ui.painter().layout_job(job);
    let (at, _) = ui.allocate_exact_size(detail.size(), Sense::hover());
    ui.painter().galley(at.min, detail, theme::TEXT);
    answer
}
