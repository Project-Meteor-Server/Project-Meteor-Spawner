// The "Hairline" look, shared with Linkshell (its design/SYSTEM.md).
// Palette from ff-on-anything/omarchy-vanadiel-theme.

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Margin, Response, RichText, Sense, Stroke,
    TextStyle, Ui, Vec2,
};

pub mod number;

pub const SURFACE_1: Color32 = Color32::from_rgb(0x08, 0x09, 0x0c);
pub const SURFACE_2: Color32 = Color32::from_rgb(0x0b, 0x0c, 0x10);
pub const SURFACE_3: Color32 = Color32::from_rgb(0x12, 0x16, 0x1c);
pub const SURFACE_4: Color32 = Color32::from_rgb(0x16, 0x1a, 0x21);
pub const LINE: Color32 = Color32::from_rgb(0x16, 0x1a, 0x21);
pub const LINE_STRONG: Color32 = Color32::from_rgb(0x1e, 0x2a, 0x33);
pub const TEXT_STRONG: Color32 = Color32::from_rgb(0xeb, 0xed, 0xed);
pub const TEXT: Color32 = Color32::from_rgb(0xd1, 0xda, 0xdd);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x9a, 0xa4, 0xab);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x60, 0x69, 0x6e);
pub const TEXT_GHOST: Color32 = Color32::from_rgb(0x4a, 0x58, 0x66);
pub const ACCENT: Color32 = Color32::from_rgb(0x8f, 0xd3, 0xd8);
pub const ACCENT_INK: Color32 = Color32::from_rgb(0x05, 0x06, 0x08);
pub const MENTION: Color32 = Color32::from_rgb(0xe3, 0xc8, 0x8e);
pub const DANGER: Color32 = Color32::from_rgb(0xe0, 0x8a, 0x9a);
pub const SUCCESS: Color32 = Color32::from_rgb(0x9c, 0xcf, 0xa8);
pub const LINK: Color32 = Color32::from_rgb(0x7f, 0xa3, 0xd6);
// Dims the view behind a dialog or the loading card.
pub const SCRIM: Color32 = Color32::from_rgba_premultiplied(1, 2, 2, 153);
pub const SHADOW: Color32 = Color32::from_black_alpha(115);
// Name tags over the 3D view.
pub const LABEL_BG: Color32 = Color32::from_rgba_premultiplied(4, 4, 6, 184);
pub const LABEL_NM_BG: Color32 = Color32::from_rgba_premultiplied(36, 30, 14, 230);
pub const LABEL_LEGACY_BG: Color32 = Color32::from_rgba_premultiplied(14, 22, 37, 217);
// The back of what floats over the 3D view: SURFACE_1, a little see-through.
pub const HUD_BG: Color32 = Color32::from_rgba_premultiplied(7, 8, 11, 224);

pub const FS_XS: f32 = 11.0;
pub const FS_SM: f32 = 12.5;
pub const FS_NAV: f32 = 13.0;
pub const FS_LG: f32 = 15.0;
pub const HEADER_H: f32 = 44.0;
pub const RAIL_W: f32 = 56.0;
pub const R: u8 = 6;

pub mod icon {
    pub const SETTINGS: &str = "\u{e154}";
    pub const SELECT: &str = "\u{e1c3}";
    pub const DRAW: &str = "\u{e52b}";
    pub const UNDO: &str = "\u{e2a1}";
    pub const FRAME: &str = "\u{e29e}";
    pub const LEGACY: &str = "\u{e1f5}";
    pub const NAVMESH: &str = "\u{e110}";
    pub const TRASH: &str = "\u{e18e}";
    pub const CLOSE: &str = "\u{e1b2}";
    pub const STAR: &str = "\u{e176}";
}

pub mod motion {
    use egui::{Context, Id, Ui};
    use std::hash::{Hash, Hasher};

    pub const FAST: f32 = 0.12;
    pub const STATE: f32 = 0.18;
    pub const MOVE: f32 = 0.4;
    pub const RISE: f32 = 6.0;

    // Hairline's curve, cubic-bezier(0.2, 0.7, 0.2, 1).
    pub fn ease(t: f32) -> f32 {
        const X: [f32; 2] = [0.2, 0.2];
        const Y: [f32; 2] = [0.7, 1.0];
        let bezier = |s: f32, [p1, p2]: [f32; 2]| {
            let r = 1.0 - s;
            3.0 * r * r * s * p1 + 3.0 * r * s * s * p2 + s * s * s
        };
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..16 {
            let mid = f32::midpoint(lo, hi);
            if bezier(mid, X) < t {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        bezier(f32::midpoint(lo, hi), Y)
    }

    // Reduce motion is kept as egui's own animation time, so its widgets follow it too.
    pub fn set_reduced(ctx: &Context, reduced: bool) {
        ctx.all_styles_mut(|s| s.animation_time = if reduced { 0.0 } else { FAST });
    }

    pub fn time(ctx: &Context, secs: f32) -> f32 {
        if ctx.global_style().animation_time > 0.0 {
            secs
        } else {
            0.0
        }
    }

    #[derive(Clone, Copy)]
    pub struct Slide {
        from: f32,
        to: f32,
        start: f64,
    }

    impl Slide {
        pub fn at_rest(value: f32) -> Slide {
            Slide {
                from: value,
                to: value,
                start: f64::NEG_INFINITY,
            }
        }

        fn progress(&self, now: f64, secs: f32) -> f32 {
            if secs <= 0.0 {
                return 1.0;
            }
            ((now - self.start) / f64::from(secs)).clamp(0.0, 1.0) as f32
        }

        pub fn value(&self, now: f64, secs: f32) -> f32 {
            self.from + (self.to - self.from) * ease(self.progress(now, secs))
        }

        pub fn moving(&self, now: f64, secs: f32) -> bool {
            self.progress(now, secs) < 1.0
        }

        // A new target starts from wherever the value is now.
        pub fn aim(&mut self, target: f32, now: f64, secs: f32) {
            if (self.to - target).abs() > f32::EPSILON {
                *self = Slide {
                    from: self.value(now, secs),
                    to: target,
                    start: now,
                };
            }
        }
    }

    pub fn slide(ctx: &Context, id: Id, target: f32, secs: f32) -> f32 {
        let secs = time(ctx, secs);
        let now = ctx.input(|i| i.time);
        let slide = ctx.data_mut(|d| {
            let slide = d.get_temp_mut_or_insert_with(id, || Slide::at_rest(target));
            slide.aim(target, now, secs);
            *slide
        });
        if slide.moving(now, secs) {
            ctx.request_repaint();
        }
        slide.value(now, secs)
    }

    pub fn toggle(ctx: &Context, id: Id, on: bool, secs: f32) -> f32 {
        slide(ctx, id, f32::from(u8::from(on)), secs)
    }

    // 0 to 1 again each time `key` changes. The first key shows at once.
    pub fn appear(ctx: &Context, id: Id, key: impl Hash, secs: f32) -> f32 {
        let secs = time(ctx, secs);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        let key = hasher.finish();
        let now = ctx.input(|i| i.time);
        let start = ctx.data_mut(|d| {
            let seen = d.get_temp_mut_or_insert_with(id, || (key, f64::NEG_INFINITY));
            if seen.0 != key {
                *seen = (key, now);
            }
            seen.1
        });
        if secs <= 0.0 || now - start >= f64::from(secs) {
            return 1.0;
        }
        ctx.request_repaint();
        ease(((now - start) / f64::from(secs)) as f32)
    }

    // Fades a block in and tells how far it still has to rise.
    pub fn enter(ui: &mut Ui, t: f32) -> f32 {
        ui.multiply_opacity(t);
        (1.0 - t) * RISE
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_curve_starts_fast_and_lands_softly() {
            assert!(ease(0.0).abs() < 1e-3);
            assert!((ease(1.0) - 1.0).abs() < 1e-3);
            assert!(
                ease(0.25) > 0.6,
                "most of the way after a quarter of the time"
            );
            let mut last = 0.0;
            for i in 0..=100 {
                let v = ease(i as f32 / 100.0);
                assert!(v >= last - 1e-4 && v <= 1.0 + 1e-4);
                last = v;
            }
        }

        #[test]
        fn a_slide_ends_and_a_new_target_starts_from_where_it_is() {
            let mut s = Slide::at_rest(0.0);
            assert!(!s.moving(5.0, STATE));
            s.aim(1.0, 10.0, STATE);
            assert!(s.moving(10.05, STATE));
            let part = s.value(10.05, STATE);
            assert!(part > 0.0 && part < 1.0);
            s.aim(0.0, 10.05, STATE);
            assert!((s.value(10.05, STATE) - part).abs() < 1e-5);
            assert!(!s.moving(11.0, STATE));
            assert!(s.value(11.0, STATE).abs() < 1e-5);
        }

        #[test]
        fn no_time_means_no_motion() {
            let mut s = Slide::at_rest(0.0);
            s.aim(1.0, 10.0, 0.0);
            assert!(!s.moving(10.0, 0.0));
            assert!((s.value(10.0, 0.0) - 1.0).abs() < 1e-5);
        }
    }
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::empty();
    let mut add = |name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(
            name.to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
    };
    add("geist", include_bytes!("../assets/Geist.ttf"));
    add("geist-mono", include_bytes!("../assets/GeistMono.ttf"));
    add("icons", include_bytes!("../assets/icons.ttf"));
    fonts
        .families
        .insert(FontFamily::Proportional, vec!["geist".into()]);
    fonts.families.insert(
        FontFamily::Monospace,
        vec!["geist-mono".into(), "geist".into()],
    );
    fonts
        .families
        .insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(FS_XS)),
            (TextStyle::Body, FontId::proportional(FS_NAV)),
            (TextStyle::Button, FontId::proportional(FS_NAV)),
            (TextStyle::Heading, FontId::proportional(FS_LG)),
            (TextStyle::Monospace, mono(FS_SM)),
        ]
        .into();
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        style.spacing.interact_size = Vec2::new(28.0, 28.0);
        style.spacing.scroll.bar_width = 6.0;
        style.spacing.scroll.floating = true;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = SURFACE_1;
        v.window_fill = SURFACE_2;
        v.window_stroke = Stroke::new(1.0, LINE_STRONG);
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(8);
        v.extreme_bg_color = SURFACE_1;
        v.text_edit_bg_color = Some(Color32::TRANSPARENT);
        v.faint_bg_color = SURFACE_3;
        v.hyperlink_color = LINK;
        v.error_fg_color = DANGER;
        v.warn_fg_color = MENTION;
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x8f, 0xd3, 0xd8, 64);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.popup_shadow = egui::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(115),
        };
        v.window_shadow = v.popup_shadow;

        let radius = CornerRadius::same(R);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = SURFACE_1;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_MUTED);
        w.noninteractive.corner_radius = radius;
        w.inactive.bg_fill = SURFACE_3;
        w.inactive.weak_bg_fill = Color32::TRANSPARENT;
        w.inactive.bg_stroke = Stroke::new(1.0, LINE_STRONG);
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = radius;
        w.hovered.bg_fill = SURFACE_4;
        w.hovered.weak_bg_fill = SURFACE_3;
        w.hovered.bg_stroke = Stroke::new(1.0, LINE_STRONG);
        w.hovered.fg_stroke = Stroke::new(1.0, TEXT_STRONG);
        w.hovered.corner_radius = radius;
        w.hovered.expansion = 0.0;
        w.active = w.hovered;
        w.open = w.hovered;
    });
}

pub fn label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(FS_XS).color(TEXT_GHOST));
}

pub fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).size(FS_SM).color(TEXT_FAINT));
}

// A filled accent button.
pub fn primary(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let button = egui::Button::new(RichText::new(text).color(ACCENT_INK).strong())
        .fill(ACCENT)
        .stroke(Stroke::NONE);
    ui.add_enabled(enabled, button)
}

pub fn danger(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(ACCENT_INK).strong())
            .fill(DANGER)
            .stroke(Stroke::NONE),
    )
}

// The height of a full-size button.
pub const BUTTON_H: f32 = 28.0;

// An outlined button as wide as there is room, for something not to be clicked lightly: an
// icon, then the words, in red.
pub fn ghost_danger(ui: &mut Ui, glyph: &str, text: &str) -> Response {
    let format = |font_id| egui::TextFormat {
        font_id,
        color: DANGER,
        valign: egui::Align::Center,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(glyph, 0.0, format(icons(13.0)));
    job.append(text, 6.0, format(FontId::proportional(FS_NAV)));
    let size = Vec2::new(ui.available_width(), BUTTON_H);
    // A button lines its words up as the layout around it does.
    let centered = egui::Layout::top_down(egui::Align::Center);
    ui.with_layout(centered, |ui| ui.add(egui::Button::new(job).min_size(size)))
        .inner
}

// A hairline-outlined button.
pub fn ghost(ui: &mut Ui, text: impl Into<egui::WidgetText>, enabled: bool) -> Response {
    ui.add_enabled(enabled, egui::Button::new(text))
}

// A 28px square icon button. `on` marks a tool or layer that is active.
pub fn icon_button(ui: &mut Ui, glyph: &str, on: bool, enabled: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::splat(28.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if ui.is_rect_visible(rect) {
        let ctx = ui.ctx();
        let hover = motion::toggle(
            ctx,
            response.id.with("hover"),
            enabled && response.hovered(),
            motion::FAST,
        );
        let press = motion::toggle(
            ctx,
            response.id.with("press"),
            response.is_pointer_button_down_on(),
            motion::FAST,
        );
        let lit = motion::toggle(ctx, response.id.with("on"), on, motion::STATE);
        ui.painter().rect_filled(
            rect.shrink(press),
            CornerRadius::same(R),
            SURFACE_3.gamma_multiply(hover.max(lit)),
        );
        let color = if enabled {
            mix(mix(TEXT_FAINT, TEXT_STRONG, hover), ACCENT, lit)
        } else {
            TEXT_GHOST.gamma_multiply(0.6)
        };
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            icons(16.0 - press),
            color,
        );
    }
    response
}

pub struct RailButton<'a> {
    pub glyph: &'a str,
    pub name: &'a str,
    // The key that does the same, or "" when there is none.
    pub key: &'a str,
    pub on: bool,
    pub enabled: bool,
    // A layer that is shown gets an accent bar. The tool in use gets a fill.
    pub layer: bool,
}

// A rail button: an icon over its name.
pub fn rail_button(ui: &mut Ui, button: &RailButton<'_>) -> Response {
    let sense = if button.enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(44.0, 46.0), sense);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let ctx = ui.ctx();
    let hover = motion::toggle(
        ctx,
        response.id.with("hover"),
        button.enabled && response.hovered(),
        motion::FAST,
    );
    let press = motion::toggle(
        ctx,
        response.id.with("press"),
        response.is_pointer_button_down_on(),
        motion::FAST,
    );
    let lit = motion::toggle(ctx, response.id.with("on"), button.on, motion::STATE);
    let painter = ui.painter();
    let fill = if button.layer { hover } else { hover.max(lit) };
    painter.rect_filled(
        rect.shrink(press),
        CornerRadius::same(8),
        SURFACE_3.gamma_multiply(fill),
    );
    let ink = if !button.enabled {
        TEXT_GHOST.gamma_multiply(0.6)
    } else if button.layer {
        mix(mix(TEXT_FAINT, TEXT, hover), TEXT_STRONG, lit)
    } else {
        mix(mix(TEXT_MUTED, TEXT_STRONG, hover), ACCENT, lit)
    };
    if button.layer && lit > 0.0 {
        let half = 5.0 * lit;
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.center().y - half),
            egui::pos2(rect.left() + 2.0, rect.center().y + half),
        );
        painter.rect_filled(bar, CornerRadius::same(1), ACCENT);
    }
    let center = rect.center();
    painter.text(
        center - Vec2::new(0.0, 6.0),
        egui::Align2::CENTER_CENTER,
        button.glyph,
        icons(17.0 - press),
        ink,
    );
    painter.text(
        center + Vec2::new(0.0, 13.0),
        egui::Align2::CENTER_CENTER,
        button.name,
        FontId::proportional(10.0),
        ink,
    );
    if !button.key.is_empty() {
        let quiet = if button.enabled { TEXT_FAINT } else { ink };
        painter.text(
            rect.right_top() + Vec2::new(-5.0, 4.0),
            egui::Align2::RIGHT_TOP,
            button.key,
            mono(9.0),
            mix(quiet, ink, lit),
        );
    }
    response
}

// Picks one of a few short options. Returns true when the choice changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, String)]) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(SURFACE_1)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(R))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let width = ((ui.available_width() - 2.0 * (options.len() as f32 - 1.0))
                / options.len() as f32)
                .floor();
            let thumb = ui.scope_id().with("thumb");
            let index = options.iter().position(|(o, _)| *o == *value).unwrap_or(0);
            let at = motion::slide(ui.ctx(), thumb, index as f32, motion::STATE);
            ui.horizontal(|ui| {
                let size = Vec2::new(width, 26.0);
                // Drawn once the first option's place is known, but under the text.
                let slot = ui.painter().add(egui::Shape::Noop);
                let mut first = None;
                for (option, text) in options {
                    let on = *value == *option;
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    first.get_or_insert(rect.min);
                    let ctx = ui.ctx();
                    let hover = motion::toggle(
                        ctx,
                        response.id.with("hover"),
                        response.hovered(),
                        motion::FAST,
                    );
                    let lit = motion::toggle(ctx, response.id.with("on"), on, motion::STATE);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        text,
                        FontId::proportional(FS_SM),
                        mix(mix(TEXT_MUTED, TEXT, hover), TEXT_STRONG, lit),
                    );
                    if response.clicked() && !on {
                        *value = *option;
                        changed = true;
                    }
                }
                if let Some(first) = first {
                    let rect =
                        egui::Rect::from_min_size(first + Vec2::new(at * (width + 2.0), 0.0), size);
                    let shape =
                        egui::Shape::rect_filled(rect, CornerRadius::same(R - 2), SURFACE_3);
                    ui.painter().set(slot, shape);
                }
            });
        });
    changed
}

pub struct Row<'a> {
    // Names the row's animations, so they stay with it when the list scrolls.
    pub key: egui::Id,
    pub swatch: Option<Color32>,
    pub star: bool,
    // A red dot beside the meta, which turns red too.
    pub problem: bool,
    pub name: &'a str,
    pub meta: &'a str,
    pub on: bool,
}

// The fill under a list row or heading, and the accent bar of the active one.
fn row_back(painter: &egui::Painter, rect: egui::Rect, hover: f32, lit: f32) {
    painter.rect_filled(
        rect,
        CornerRadius::same(R),
        SURFACE_3.gamma_multiply(hover.max(lit)),
    );
    if lit > 0.0 {
        let half = (rect.height() / 2.0 - 6.0) * lit;
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.center().y - half),
            egui::pos2(rect.left() + 2.0, rect.center().y + half),
        );
        painter.rect_filled(bar, CornerRadius::same(1), ACCENT);
    }
}

// A 28px list row. The active one gets a lighter fill and an accent bar. The name starts at the
// same place with or without a swatch, so rows under a heading line up with its swatch.
pub fn row(ui: &mut Ui, row: &Row<'_>) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter_at(rect);
    let ctx = ui.ctx();
    let hover = motion::toggle(ctx, row.key.with("hover"), response.hovered(), motion::FAST);
    let lit = motion::toggle(ctx, row.key.with("on"), row.on, motion::STATE);
    row_back(&painter, rect, hover, lit);
    let y = rect.center().y;
    if let Some(color) = row.swatch {
        painter.rect_filled(
            egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, y - 4.0), Vec2::splat(8.0)),
            CornerRadius::same(2),
            color,
        );
    }
    let quiet = if row.problem { DANGER } else { TEXT_FAINT };
    let meta = painter.layout_no_wrap(row.meta.to_owned(), mono(FS_XS), quiet);
    let mut right = rect.right() - 8.0 - meta.size().x;
    painter.galley(egui::pos2(right, y - meta.size().y / 2.0), meta, quiet);
    if row.problem {
        right -= 9.0;
        painter.circle_filled(egui::pos2(right, y), 3.0, DANGER);
        right -= 3.0;
    }
    if row.star {
        right -= 6.0;
        painter.text(
            egui::pos2(right, y),
            egui::Align2::RIGHT_CENTER,
            icon::STAR,
            icons(11.0),
            MENTION,
        );
        right -= 11.0;
    }
    let color = mix(mix(TEXT_MUTED, TEXT, hover), TEXT_STRONG, lit);
    let name = painter.layout_no_wrap(row.name.to_owned(), FontId::proportional(FS_NAV), color);
    let clip = egui::Rect::from_min_max(rect.left_top(), egui::pos2(right - 8.0, rect.bottom()));
    painter.with_clip_rect(clip).galley(
        egui::pos2(rect.left() + 26.0, y - name.size().y / 2.0),
        name,
        color,
    );
    response
}

pub struct Heading<'a> {
    // Names the heading's animations, as a row's key does.
    pub key: egui::Id,
    pub swatch: Color32,
    pub name: &'a str,
    pub count: usize,
    pub open: bool,
    // Lit like an active row. For a folded group that holds the selection.
    pub on: bool,
}

// A 28px heading over a group of rows, with an arrowhead that tells whether the group is open.
pub fn heading(ui: &mut Ui, heading: &Heading<'_>) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter_at(rect);
    let ctx = ui.ctx();
    let key = heading.key;
    let hover = motion::toggle(ctx, key.with("hover"), response.hovered(), motion::FAST);
    let lit = motion::toggle(ctx, key.with("on"), heading.on, motion::STATE);
    let open = motion::toggle(ctx, key.with("open"), heading.open, motion::STATE);
    row_back(&painter, rect, hover, lit);
    let y = rect.center().y;
    let color = mix(mix(TEXT_MUTED, TEXT, hover), TEXT_STRONG, lit);
    chevron(&painter, egui::pos2(rect.left() + 13.0, y), open, color);
    painter.rect_filled(
        egui::Rect::from_min_size(egui::pos2(rect.left() + 26.0, y - 4.0), Vec2::splat(8.0)),
        CornerRadius::same(2),
        heading.swatch,
    );
    let count = painter.layout_no_wrap(heading.count.to_string(), mono(FS_XS), TEXT_FAINT);
    let right = rect.right() - 8.0 - count.size().x;
    painter.galley(
        egui::pos2(right, y - count.size().y / 2.0),
        count,
        TEXT_FAINT,
    );
    let name = painter.layout_no_wrap(heading.name.to_owned(), FontId::proportional(FS_SM), color);
    let clip = egui::Rect::from_min_max(rect.left_top(), egui::pos2(right - 8.0, rect.bottom()));
    painter.with_clip_rect(clip).galley(
        egui::pos2(rect.left() + 42.0, y - name.size().y / 2.0),
        name,
        color,
    );
    response
}

// An arrowhead that points right at 0 and down at 1.
fn chevron(painter: &egui::Painter, center: egui::Pos2, open: f32, color: Color32) {
    let turn = egui::emath::Rot2::from_angle((open - 1.0) * std::f32::consts::FRAC_PI_2);
    let points = [(-3.5, -1.75), (0.0, 1.75), (3.5, -1.75)]
        .map(|(x, y)| center + turn * Vec2::new(x, y))
        .to_vec();
    painter.add(egui::Shape::line(points, Stroke::new(1.5, color)));
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    Star,
    Dot,
}

pub struct Chip<'a> {
    pub mark: Mark,
    pub text: &'a str,
    pub count: usize,
    pub on: bool,
}

// A small outlined switch with a count. One that is off and counts nothing can't be clicked.
pub fn chip(ui: &mut Ui, chip: &Chip<'_>) -> Response {
    const PAD: f32 = 9.0;
    const GAP: f32 = 6.0;
    let enabled = chip.on || chip.count > 0;
    let painter = ui.painter().clone();
    let text = painter.layout_no_wrap(chip.text.to_owned(), FontId::proportional(FS_SM), TEXT);
    let count = painter.layout_no_wrap(chip.count.to_string(), mono(FS_XS), TEXT);
    let mark = match chip.mark {
        Mark::Star => 11.0,
        Mark::Dot => 6.0,
    };
    let width = PAD + mark + GAP + text.size().x + GAP + count.size().x + PAD;
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 24.0), sense);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let ctx = ui.ctx();
    let id = response.id;
    let hover = motion::toggle(
        ctx,
        id.with("hover"),
        enabled && response.hovered(),
        motion::FAST,
    );
    let lit = motion::toggle(ctx, id.with("on"), chip.on, motion::STATE);
    let radius = CornerRadius::same(R);
    painter.rect_filled(rect, radius, ACCENT.gamma_multiply(0.12 * lit));
    let line = mix(
        mix(LINE_STRONG, TEXT_MUTED, hover),
        mix(LINE_STRONG, ACCENT, 0.4),
        lit,
    );
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, line),
        egui::StrokeKind::Inside,
    );
    let fade = if enabled { 1.0 } else { 0.5 };
    let y = rect.center().y;
    let mut x = rect.left() + PAD;
    match chip.mark {
        Mark::Star => {
            painter.text(
                egui::pos2(x, y),
                egui::Align2::LEFT_CENTER,
                icon::STAR,
                icons(11.0),
                MENTION.gamma_multiply(fade),
            );
        }
        Mark::Dot => {
            painter.circle_filled(egui::pos2(x + 3.0, y), 3.0, DANGER.gamma_multiply(fade));
        }
    }
    x += mark + GAP;
    let ink = mix(mix(TEXT_MUTED, TEXT, hover), ACCENT, lit).gamma_multiply(fade);
    painter.galley_with_override_text_color(
        egui::pos2(x, y - text.size().y / 2.0),
        text.clone(),
        ink,
    );
    x += text.size().x + GAP;
    let ink = mix(TEXT_FAINT, ACCENT, lit).gamma_multiply(fade);
    painter.galley_with_override_text_color(egui::pos2(x, y - count.size().y / 2.0), count, ink);
    response
}

// A plain-text button, for a choice that is seldom changed.
pub fn quiet(ui: &mut Ui, text: &str) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(FS_SM), TEXT);
    let size = Vec2::new(galley.size().x + 12.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let id = response.id.with("hover");
        let hover = motion::toggle(ui.ctx(), id, response.hovered(), motion::FAST);
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(R), SURFACE_3.gamma_multiply(hover));
        painter.galley_with_override_text_color(
            rect.center() - galley.size() / 2.0,
            galley,
            mix(TEXT_MUTED, TEXT_STRONG, hover),
        );
    }
    response
}

// A key's name in a small outlined box that ends at `right`.
pub fn key_cap(painter: &egui::Painter, right: egui::Pos2, key: &str) {
    let galley = painter.layout_no_wrap(key.to_owned(), mono(FS_XS), TEXT_MUTED);
    let size = Vec2::new(galley.size().x + 10.0, 18.0);
    let rect = egui::Rect::from_min_size(right - Vec2::new(size.x, size.y / 2.0), size);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0, LINE_STRONG),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.center() - galley.size() / 2.0, galley, TEXT_MUTED);
}

// A short upright hairline between the parts of a bar.
pub fn rule(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, 18.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, LINE_STRONG);
}

// A button with no outline, for a bar over the view: an icon, a word, and the key that does the
// same when there is one. `danger` is for what is not to be clicked lightly.
pub fn bar_button(
    ui: &mut Ui,
    glyph: &str,
    text: &str,
    key: Option<&str>,
    danger: bool,
) -> Response {
    const PAD: f32 = 8.0;
    const ICON: f32 = 14.0;
    const GAP: f32 = 6.0;
    let font = FontId::proportional(FS_SM);
    let words = ui.painter().layout_no_wrap(text.to_owned(), font, TEXT);
    let cap = key.map_or(0.0, |key| {
        let key = ui
            .painter()
            .layout_no_wrap(key.to_owned(), mono(FS_XS), TEXT);
        GAP + key.size().x + 10.0
    });
    let width = PAD + ICON + GAP + words.size().x + cap + PAD;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, BUTTON_H), Sense::click());
    if ui.is_rect_visible(rect) {
        let ctx = ui.ctx();
        let hover = motion::toggle(
            ctx,
            response.id.with("hover"),
            response.hovered(),
            motion::FAST,
        );
        let down = response.is_pointer_button_down_on();
        let press = motion::toggle(ctx, response.id.with("press"), down, motion::FAST);
        let ink = if danger {
            DANGER
        } else {
            mix(TEXT_MUTED, TEXT_STRONG, hover)
        };
        let painter = ui.painter();
        painter.rect_filled(
            rect.shrink(press),
            CornerRadius::same(R),
            SURFACE_3.gamma_multiply(hover),
        );
        painter.text(
            egui::pos2(rect.left() + PAD + ICON / 2.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            glyph,
            icons(ICON),
            ink,
        );
        let at = egui::pos2(
            rect.left() + PAD + ICON + GAP,
            rect.center().y - words.size().y / 2.0,
        );
        painter.galley_with_override_text_color(at, words, ink);
        if let Some(key) = key {
            key_cap(
                painter,
                egui::pos2(rect.right() - PAD, rect.center().y),
                key,
            );
        }
    }
    response
}

// The height of one line of a form, and of the number fields in it.
pub const FIELD_H: f32 = 24.0;
// The width a form keeps for its labels.
pub const LABEL_W: f32 = 84.0;

// One line of a form: what it sets on the left, the value on the right.
pub fn field_row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(LABEL_W, FIELD_H), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(FS_SM),
            TEXT_MUTED,
        );
        add(ui)
    });
    row.inner
}

// A section's name.
pub fn section_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(FS_XS).color(TEXT_MUTED));
}

// A small aside next to a value: a unit, a count, an id.
pub fn meta(ui: &mut Ui, text: impl Into<String>) {
    meta_in(ui, text, TEXT_MUTED);
}

pub fn meta_in(ui: &mut Ui, text: impl Into<String>, color: Color32) {
    ui.label(RichText::new(text).font(mono(FS_XS)).color(color));
}

// What is wrong, said where it is wrong. It fades in and out with `on`; `indent` lines it up
// under a form's values. `key` tells this line from the others.
pub fn problem(
    ui: &mut Ui,
    key: impl std::hash::Hash + std::fmt::Debug,
    on: bool,
    text: &str,
    indent: f32,
) {
    let id = egui::Id::unique(("problem", key));
    let shown = motion::toggle(ui.ctx(), id, on, motion::STATE);
    if shown <= 0.0 {
        return;
    }
    ui.horizontal(|ui| {
        ui.multiply_opacity(shown);
        ui.spacing_mut().item_spacing.x = 6.0;
        if indent > 0.0 {
            ui.add_space(indent);
        }
        let (dot, _) = ui.allocate_exact_size(Vec2::new(6.0, 16.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.0, DANGER);
        let text = RichText::new(text).size(FS_SM - 0.5).color(DANGER);
        ui.add(egui::Label::new(text).wrap());
    });
}

// How much of a whole is taken: a thin bar filled from the left.
pub fn share_bar(ui: &mut Ui, share: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let radius = CornerRadius::same(2);
        ui.painter().rect_filled(rect, radius, SURFACE_4);
        let mut filled = rect;
        filled.set_width(rect.width() * share.clamp(0.0, 1.0));
        ui.painter().rect_filled(filled, radius, color);
    }
}

// A small outlined button for an action inside a row.
pub fn small(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let text = RichText::new(text).size(FS_SM - 0.5);
    let button = egui::Button::new(text)
        .small()
        .min_size(Vec2::new(0.0, 22.0));
    ui.add_enabled(enabled, button)
}

// A number over what it counts.
pub fn stat(ui: &mut Ui, value: &str, label: &str, color: Color32) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(value).font(mono(FS_LG)).color(color));
        ui.label(RichText::new(label).size(FS_XS).color(TEXT_MUTED));
    });
}

// A small outlined word or two beside a title. It is not clicked.
pub fn tag(ui: &mut Ui, mark: Option<Mark>, text: &str, color: Color32) -> Response {
    const PAD: f32 = 8.0;
    const GAP: f32 = 5.0;
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(FS_XS), color);
    let lead = if mark.is_some() { 11.0 + GAP } else { 0.0 };
    let size = Vec2::new(PAD * 2.0 + lead + galley.size().x, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    painter.rect_stroke(
        rect,
        CornerRadius::same(R),
        Stroke::new(1.0, color.gamma_multiply(0.35)),
        egui::StrokeKind::Inside,
    );
    let left = rect.left() + PAD;
    match mark {
        Some(Mark::Star) => {
            let at = egui::pos2(left + 5.5, rect.center().y);
            painter.text(
                at,
                egui::Align2::CENTER_CENTER,
                icon::STAR,
                icons(11.0),
                color,
            );
        }
        Some(Mark::Dot) => {
            painter.circle_filled(egui::pos2(left + 5.5, rect.center().y), 3.0, color);
        }
        None => {}
    }
    let at = egui::pos2(left + lead, rect.center().y - galley.size().y / 2.0);
    painter.galley(at, galley, color);
    response
}

// A tick, for something that is in order.
pub fn tick(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    let c = rect.center();
    let points = vec![
        c + Vec2::new(-4.0, 0.5),
        c + Vec2::new(-1.2, 3.2),
        c + Vec2::new(4.2, -3.0),
    ];
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(1.5, color)));
}

// A name edited where it is shown: it gets a box only when pointed at or typed in. `after` is
// shown after the name, greyed, while the name is not being typed.
pub fn title_edit(ui: &mut Ui, text: &mut String, after: Option<&str>) -> Response {
    const PAD: i8 = 6;
    let font = FontId::proportional(FS_LG);
    let edit = egui::TextEdit::singleline(text)
        .font(font.clone())
        .text_color(TEXT_STRONG)
        .frame(egui::Frame::NONE.inner_margin(Margin::symmetric(PAD, 4)))
        .desired_width(f32::INFINITY);
    let response = ui.add(edit);
    let rect = response.rect;
    let typing = response.has_focus();
    let ctx = ui.ctx();
    let hover = motion::toggle(
        ctx,
        response.id.with("hover"),
        response.hovered(),
        motion::FAST,
    );
    let edit = motion::toggle(ctx, response.id.with("typing"), typing, motion::STATE);
    let line = mix(LINE_STRONG.gamma_multiply(hover), ACCENT, edit);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(R),
        Stroke::new(1.0, line),
        egui::StrokeKind::Inside,
    );
    if let Some(after) = after.filter(|_| !typing) {
        let painter = ui.painter().with_clip_rect(rect);
        let name = painter.layout_no_wrap(text.clone(), font.clone(), TEXT_STRONG);
        let after = painter.layout_no_wrap(after.to_owned(), font, TEXT_MUTED);
        let left = rect.left() + f32::from(PAD) + name.size().x + 5.0;
        // A name too long for its box has no room for it.
        if left + after.size().x <= rect.right() - f32::from(PAD) {
            let at = egui::pos2(left, rect.center().y - after.size().y / 2.0);
            painter.galley(at, after, TEXT_MUTED);
        }
    }
    response
}

pub fn hairline(ui: &mut Ui) {
    let rect = ui.max_rect();
    let y = ui.cursor().top();
    ui.painter()
        .hline(rect.x_range(), y, Stroke::new(1.0, LINE));
    ui.add_space(1.0);
}

// Colour for an actor class, the same one everywhere it shows up.
pub fn class_rgb(id: u32, lightness: f32) -> [f32; 3] {
    let hue = (id.wrapping_mul(2_654_435_761) % 360) as f32 / 360.0;
    let (s, l) = (0.65, lightness);
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |t: f32| {
        let t = (t + 1.0) % 1.0;
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [f(hue + 1.0 / 3.0), f(hue), f(hue - 1.0 / 3.0)]
}

pub fn class_color(id: u32) -> Color32 {
    let [r, g, b] = class_rgb(id, 0.55);
    Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

pub fn rgb(c: Color32) -> [f32; 3] {
    [
        f32::from(c.r()) / 255.0,
        f32::from(c.g()) / 255.0,
        f32::from(c.b()) / 255.0,
    ]
}
