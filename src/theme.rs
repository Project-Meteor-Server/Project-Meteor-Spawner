// The "Hairline" look, shared with Linkshell (its design/SYSTEM.md).
// Palette from ff-on-anything/omarchy-vanadiel-theme.

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Margin, Response, RichText, Sense, Stroke,
    TextStyle, Ui, Vec2,
};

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

pub const FS_XS: f32 = 11.0;
pub const FS_SM: f32 = 12.5;
pub const FS_NAV: f32 = 13.0;
pub const FS_LG: f32 = 15.0;
pub const HEADER_H: f32 = 44.0;
pub const R: u8 = 6;

pub mod icon {
    pub const SETTINGS: &str = "\u{e154}";
    pub const SELECT: &str = "\u{e1c3}";
    pub const DRAW: &str = "\u{e52b}";
    pub const UNDO: &str = "\u{e2a1}";
    pub const FRAME: &str = "\u{e29e}";
    pub const LEGACY: &str = "\u{e1f5}";
    pub const TRASH: &str = "\u{e18e}";
    pub const CLOSE: &str = "\u{e1b2}";
    pub const STAR: &str = "\u{e176}";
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
        let hovered = enabled && response.hovered();
        if on || hovered {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(R), SURFACE_3);
        }
        let color = if !enabled {
            TEXT_GHOST.gamma_multiply(0.6)
        } else if on {
            ACCENT
        } else if hovered {
            TEXT_STRONG
        } else {
            TEXT_FAINT
        };
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            icons(16.0),
            color,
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
            ui.horizontal(|ui| {
                for (option, text) in options {
                    let on = *value == *option;
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::click());
                    if on {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(R - 2), SURFACE_3);
                    }
                    let color = if on {
                        TEXT_STRONG
                    } else if response.hovered() {
                        TEXT
                    } else {
                        TEXT_MUTED
                    };
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        text,
                        FontId::proportional(FS_SM),
                        color,
                    );
                    if response.clicked() && !on {
                        *value = *option;
                        changed = true;
                    }
                }
            });
        });
    changed
}

pub struct Row<'a> {
    pub swatch: Option<Color32>,
    pub star: bool,
    pub name: &'a str,
    pub meta: &'a str,
    pub on: bool,
}

// A 28px list row. The active one gets a lighter fill and an accent bar.
pub fn row(ui: &mut Ui, row: &Row<'_>) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter_at(rect);
    if row.on || response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(R), SURFACE_3);
    }
    if row.on {
        let bar = egui::Rect::from_min_max(
            rect.left_top() + Vec2::new(0.0, 6.0),
            rect.left_bottom() + Vec2::new(2.0, -6.0),
        );
        painter.rect_filled(bar, CornerRadius::same(1), ACCENT);
    }
    let mut x = rect.left() + 10.0;
    let y = rect.center().y;
    if let Some(color) = row.swatch {
        painter.rect_filled(
            egui::Rect::from_min_size(egui::pos2(x, y - 4.0), Vec2::splat(8.0)),
            CornerRadius::same(2),
            color,
        );
        x += 16.0;
    }
    if row.star {
        painter.text(
            egui::pos2(x, y),
            egui::Align2::LEFT_CENTER,
            icon::STAR,
            icons(11.0),
            MENTION,
        );
        x += 16.0;
    }
    let meta = painter.layout_no_wrap(row.meta.to_owned(), mono(FS_XS), TEXT_FAINT);
    let meta_x = rect.right() - 8.0 - meta.size().x;
    painter.galley(
        egui::pos2(meta_x, y - meta.size().y / 2.0),
        meta,
        TEXT_FAINT,
    );
    let color = if row.on {
        TEXT_STRONG
    } else if response.hovered() {
        TEXT
    } else {
        TEXT_MUTED
    };
    let name = painter.layout_no_wrap(row.name.to_owned(), FontId::proportional(FS_NAV), color);
    let clip = egui::Rect::from_min_max(rect.left_top(), egui::pos2(meta_x - 8.0, rect.bottom()));
    painter
        .with_clip_rect(clip)
        .galley(egui::pos2(x, y - name.size().y / 2.0), name, color);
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
