// The number field: drag it sideways to change the number, click it to type one.

use egui::{
    Align2, Color32, CornerRadius, CursorIcon, EventFilter, Id, Key, Margin, Modifiers,
    PointerButton, Rect, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2,
};

use super::{
    mix, mono, motion, ACCENT, ACCENT_INK, DANGER, FS_SM, LINE_STRONG, R, SURFACE_1, SURFACE_3,
    TEXT_MUTED, TEXT_STRONG,
};

// How far the pointer travels for one step.
const TRAVEL: f64 = 5.0;
// A whole number has no finer step, so with Shift each step takes this many times the travel.
const SLOW: f64 = 4.0;
const COARSE: f64 = 5.0;
const TIP: &str = "Drag to change, click to type.\nShift is finer, Ctrl goes by 5.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pace {
    Plain,
    Fine,
    Coarse,
}

impl Pace {
    // Cmd goes by five as Ctrl does, for people on a Mac.
    pub fn held(keys: Modifiers) -> Pace {
        if keys.shift {
            Pace::Fine
        } else if keys.ctrl || keys.command {
            Pace::Coarse
        } else {
            Pace::Plain
        }
    }
}

// A number's limits and how many digits it keeps after the point.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bounds {
    pub min: f64,
    pub max: f64,
    pub decimals: u8,
}

impl Bounds {
    pub fn whole(min: u32, max: u32) -> Bounds {
        Bounds {
            min: f64::from(min),
            max: f64::from(max),
            decimals: 0,
        }
    }

    fn scale(self) -> f64 {
        10f64.powi(i32::from(self.decimals))
    }

    // The nearest number the field can hold.
    pub fn fit(self, value: f64) -> f64 {
        let scale = self.scale();
        // Adding zero turns -0 into 0.
        (value.max(self.min).min(self.max) * scale).round() / scale + 0.0
    }

    // What one step adds, and how far the pointer travels for it.
    fn step(self, pace: Pace) -> (f64, f64) {
        match pace {
            Pace::Plain => (1.0, TRAVEL),
            Pace::Coarse => (COARSE, TRAVEL),
            Pace::Fine if self.decimals > 0 => (1.0 / self.scale(), TRAVEL),
            Pace::Fine => (1.0, TRAVEL * SLOW),
        }
    }

    // The value after `steps` presses of an arrow key.
    pub fn stepped(self, value: f64, steps: i32, pace: Pace) -> f64 {
        self.fit(value + f64::from(steps) * self.step(pace).0)
    }

    // What typed text stands for, or None when it is not a number.
    pub fn parsed(self, text: &str) -> Option<f64> {
        let value: f64 = text.trim().parse().ok()?;
        value.is_finite().then(|| self.fit(value))
    }

    pub fn shown(self, value: f64) -> String {
        let text = format!("{:.*}", usize::from(self.decimals), value);
        if self.decimals == 0 {
            return text;
        }
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

// A drag: the value and where the pointer was when it last began counting steps.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Scrub {
    from: f64,
    x: f32,
    pace: Pace,
}

impl Scrub {
    pub fn start(value: f64, x: f32, pace: Pace) -> Scrub {
        Scrub {
            from: value,
            x,
            pace,
        }
    }

    // The value with the pointer at `x`.
    pub fn at(&mut self, bounds: Bounds, x: f32, pace: Pace) -> f64 {
        let (unit, travel) = bounds.step(self.pace);
        let raw = self.from + (f64::from(x - self.x) / travel).trunc() * unit;
        let value = bounds.fit(raw);
        // Counting begins again here when the pace changes, so the value does not jump, and at a
        // limit, so dragging back moves it at once.
        if pace != self.pace || raw < bounds.min || raw > bounds.max {
            *self = Scrub::start(value, x, pace);
        }
        value
    }
}

// The text being typed and the value it goes with.
#[derive(Clone, Default)]
struct Typing {
    text: String,
    value: f64,
    // The value when typing began. Esc puts it back.
    before: f64,
}

// Far less than any step. A caller that keeps the value in its own type may hand it back a hair off.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

// A number in a box of the given size. Dragging it sideways changes it. A click turns it into a
// text box, where Up and Down step it, Enter keeps what was typed and Esc puts the old value back.
// True when the value changed. It is red while `bad`: its value is part of a problem.
pub fn field(ui: &mut Ui, value: &mut f64, bounds: Bounds, size: Vec2, bad: bool) -> bool {
    let (id, rect) = ui.allocate_space(size);
    let wrong = motion::toggle(ui.ctx(), id.with("bad"), bad, motion::STATE);
    let idle = Idle {
        line: mix(LINE_STRONG, DANGER, wrong),
        ink: mix(TEXT_STRONG, DANGER, wrong),
    };
    let old = *value;
    let typing = ui.memory_mut(|m| {
        m.interested_in_focus(id, ui.layer_id());
        m.has_focus(id)
    });
    if typing {
        paint_box(ui, id, rect, false, false, true, idle);
        type_in(ui, id, rect, value, bounds);
    } else {
        // The text box takes one more id. Take it here too, so what follows keeps its ids.
        ui.skip_ahead_auto_ids(1);
        ui.data_mut(|d| d.remove::<Typing>(id));
        scrub(ui, id, rect, value, bounds, idle);
    }
    !same(*value, old)
}

// The box's outline and digits while it is left alone.
#[derive(Clone, Copy)]
struct Idle {
    line: Color32,
    ink: Color32,
}

fn scrub(ui: &Ui, id: Id, rect: Rect, value: &mut f64, bounds: Bounds, idle: Idle) {
    let response = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::ResizeHorizontal)
        .on_hover_text(TIP);
    let dragging = response.dragged_by(PointerButton::Primary);
    match response.interact_pointer_pos().filter(|_| dragging) {
        Some(pos) => {
            let pace = Pace::held(ui.input(|i| i.modifiers));
            let mut scrub = ui
                .data(|d| d.get_temp::<Scrub>(id))
                .unwrap_or_else(|| Scrub::start(*value, pos.x, pace));
            *value = scrub.at(bounds, pos.x, pace);
            ui.data_mut(|d| d.insert_temp(id, scrub));
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        None => ui.data_mut(|d| d.remove::<Scrub>(id)),
    }
    let ink = paint_box(ui, id, rect, response.hovered(), dragging, false, idle);
    let text = bounds.shown(*value);
    if ui.is_rect_visible(rect) {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            &text,
            mono(FS_SM),
            ink,
        );
    }
    if response.clicked() {
        ui.memory_mut(|m| m.request_focus(id));
        select_all(ui, id, &text);
    }
}

fn type_in(ui: &mut Ui, id: Id, rect: Rect, value: &mut f64, bounds: Bounds) {
    let old = *value;
    // Text kept from the last frame is stale when something else has changed the value since.
    let kept = ui
        .data_mut(|d| d.remove_temp::<Typing>(id))
        .filter(|t| same(t.value, old));
    let began = kept.is_none();
    let mut typing = kept.unwrap_or_else(|| Typing {
        text: bounds.shown(old),
        value: old,
        before: old,
    });

    let pace = Pace::held(ui.input(|i| i.modifiers));
    let steps = arrows(ui);
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        *value = typing.before;
        typing.text = bounds.shown(*value);
        ui.memory_mut(|m| m.surrender_focus(id));
    } else if steps != 0 {
        *value = bounds.stepped(old, steps, pace);
        typing.text = bounds.shown(*value);
    }

    let edit = TextEdit::singleline(&mut typing.text)
        .id(id)
        .frame(egui::Frame::NONE.inner_margin(Margin::symmetric(8, 0)))
        .font(mono(FS_SM))
        .text_color(TEXT_STRONG)
        .desired_width(rect.width())
        .min_size(rect.size())
        .align(Align2::CENTER_CENTER)
        // Esc is left to this field, which puts the old value back. Otherwise egui drops the focus
        // before the field sees the key.
        .event_filter(EventFilter {
            tab: false,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        });
    if ui.put(rect, edit).changed() {
        if let Some(typed) = bounds.parsed(&typing.text) {
            *value = typed;
        }
    }
    if began {
        select_all(ui, id, &typing.text);
    }
    typing.value = *value;
    ui.data_mut(|d| d.insert_temp(id, typing));
}

// Presses of Up less presses of Down, taken before the text box sees them.
fn arrows(ui: &Ui) -> i32 {
    ui.input_mut(|i| {
        let mut steps = 0;
        for held in [Modifiers::NONE, Modifiers::CTRL, Modifiers::COMMAND] {
            steps += i.count_and_consume_key(held, Key::ArrowUp) as i32;
            steps -= i.count_and_consume_key(held, Key::ArrowDown) as i32;
        }
        steps
    })
}

fn select_all(ui: &Ui, id: Id, text: &str) {
    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let all = egui::text::CCursorRange::select_all_str(text);
    state.cursor.set_char_range(Some(all));
    state.store(ui.ctx(), id);
}

// Paints the box and tells the color for the digits.
fn paint_box(
    ui: &Ui,
    id: Id,
    rect: Rect,
    hovered: bool,
    held: bool,
    typing: bool,
    idle: Idle,
) -> Color32 {
    let ctx = ui.ctx();
    let hover = motion::toggle(ctx, id.with("hover"), hovered, motion::FAST);
    let fill = motion::toggle(ctx, id.with("held"), held, motion::FAST);
    let edit = motion::toggle(ctx, id.with("typing"), typing, motion::STATE);
    if ui.is_rect_visible(rect) {
        let radius = CornerRadius::same(R);
        let back = mix(mix(SURFACE_3, SURFACE_1, edit), ACCENT, fill);
        let line = mix(mix(idle.line, TEXT_MUTED, hover), ACCENT, edit.max(fill));
        ui.painter().rect_filled(rect, radius, back);
        ui.painter()
            .rect_stroke(rect, radius, Stroke::new(1.0, line), StrokeKind::Inside);
    }
    // The fill fades in under the digits. The digits switch once, so they never go grey.
    if fill > 0.5 {
        ACCENT_INK
    } else {
        idle.ink
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "these values are exact")]
mod tests {
    use super::*;

    const LEVEL: Bounds = Bounds {
        min: 1.0,
        max: 99.0,
        decimals: 0,
    };
    const CHANCE: Bounds = Bounds {
        min: 0.0,
        max: 100.0,
        decimals: 1,
    };

    fn keys(shift: bool, ctrl: bool, command: bool) -> Modifiers {
        Modifiers {
            shift,
            ctrl,
            command,
            ..Modifiers::NONE
        }
    }

    #[test]
    fn shift_is_fine_and_ctrl_or_cmd_is_coarse() {
        assert_eq!(Pace::held(keys(false, false, false)), Pace::Plain);
        assert_eq!(Pace::held(keys(true, false, false)), Pace::Fine);
        assert_eq!(Pace::held(keys(false, true, false)), Pace::Coarse);
        assert_eq!(Pace::held(keys(false, false, true)), Pace::Coarse);
        assert_eq!(Pace::held(keys(true, true, true)), Pace::Fine);
    }

    #[test]
    fn a_drag_goes_by_one_for_each_few_pixels() {
        let mut drag = Scrub::start(26.0, 100.0, Pace::Plain);
        assert_eq!(drag.at(LEVEL, 100.0, Pace::Plain), 26.0);
        assert_eq!(drag.at(LEVEL, 104.0, Pace::Plain), 26.0);
        assert_eq!(drag.at(LEVEL, 105.0, Pace::Plain), 27.0);
        assert_eq!(drag.at(LEVEL, 125.0, Pace::Plain), 31.0);
        assert_eq!(drag.at(LEVEL, 80.0, Pace::Plain), 22.0);
    }

    #[test]
    fn ctrl_goes_by_five_from_where_the_value_was() {
        let mut drag = Scrub::start(26.0, 0.0, Pace::Coarse);
        assert_eq!(drag.at(LEVEL, 5.0, Pace::Coarse), 31.0);
        assert_eq!(drag.at(LEVEL, 10.0, Pace::Coarse), 36.0);
        assert_eq!(drag.at(LEVEL, -5.0, Pace::Coarse), 21.0);
    }

    #[test]
    fn shift_slows_a_whole_number_and_steps_a_fraction_by_its_last_digit() {
        let mut level = Scrub::start(26.0, 0.0, Pace::Fine);
        assert_eq!(level.at(LEVEL, 19.0, Pace::Fine), 26.0);
        assert_eq!(level.at(LEVEL, 20.0, Pace::Fine), 27.0);

        let mut chance = Scrub::start(5.0, 0.0, Pace::Fine);
        assert_eq!(chance.at(CHANCE, 5.0, Pace::Fine), 5.1);
        assert_eq!(chance.at(CHANCE, 15.0, Pace::Fine), 5.3);
        assert_eq!(CHANCE.shown(chance.at(CHANCE, 15.0, Pace::Fine)), "5.3");
    }

    #[test]
    fn changing_pace_mid_drag_does_not_jump() {
        let mut drag = Scrub::start(26.0, 0.0, Pace::Plain);
        assert_eq!(drag.at(LEVEL, 10.0, Pace::Plain), 28.0);
        assert_eq!(drag.at(LEVEL, 10.0, Pace::Coarse), 28.0);
        assert_eq!(drag.at(LEVEL, 15.0, Pace::Coarse), 33.0);
        assert_eq!(drag.at(LEVEL, 15.0, Pace::Plain), 33.0);
        assert_eq!(drag.at(LEVEL, 20.0, Pace::Plain), 34.0);
    }

    #[test]
    fn a_drag_stops_at_a_limit_and_comes_straight_back() {
        let mut drag = Scrub::start(97.0, 0.0, Pace::Plain);
        assert_eq!(drag.at(LEVEL, 500.0, Pace::Plain), 99.0);
        assert_eq!(drag.at(LEVEL, 495.0, Pace::Plain), 98.0);

        let mut down = Scrub::start(3.0, 0.0, Pace::Coarse);
        assert_eq!(down.at(LEVEL, -300.0, Pace::Coarse), 1.0);
        assert_eq!(down.at(LEVEL, -295.0, Pace::Coarse), 6.0);
    }

    #[test]
    fn a_value_past_its_limits_is_brought_in_when_dragged() {
        let mut drag = Scrub::start(150.0, 0.0, Pace::Plain);
        assert_eq!(drag.at(LEVEL, 0.0, Pace::Plain), 99.0);
        assert_eq!(drag.at(LEVEL, -5.0, Pace::Plain), 98.0);
    }

    #[test]
    fn arrows_step_by_the_same_amounts() {
        assert_eq!(LEVEL.stepped(26.0, 1, Pace::Plain), 27.0);
        assert_eq!(LEVEL.stepped(26.0, -2, Pace::Plain), 24.0);
        assert_eq!(LEVEL.stepped(26.0, 1, Pace::Coarse), 31.0);
        assert_eq!(LEVEL.stepped(26.0, 1, Pace::Fine), 27.0);
        assert_eq!(LEVEL.stepped(98.0, 1, Pace::Coarse), 99.0);
        assert_eq!(LEVEL.stepped(1.0, -1, Pace::Plain), 1.0);
        assert_eq!(CHANCE.stepped(0.2, 1, Pace::Fine), 0.3);
        assert_eq!(CHANCE.stepped(0.3, -3, Pace::Fine), 0.0);
    }

    #[test]
    fn typed_text_is_read_as_a_number_inside_the_limits() {
        assert_eq!(LEVEL.parsed(" 42 "), Some(42.0));
        assert_eq!(LEVEL.parsed("150"), Some(99.0));
        assert_eq!(LEVEL.parsed("0"), Some(1.0));
        assert_eq!(LEVEL.parsed("-3"), Some(1.0));
        assert_eq!(LEVEL.parsed("12.6"), Some(13.0));
        assert_eq!(CHANCE.parsed("12.34"), Some(12.3));
        assert_eq!(LEVEL.parsed(""), None);
        assert_eq!(LEVEL.parsed("abc"), None);
        assert_eq!(LEVEL.parsed("4x"), None);
        assert_eq!(LEVEL.parsed("nan"), None);
        assert_eq!(LEVEL.parsed("inf"), None);
    }

    #[test]
    fn a_number_is_shown_without_digits_it_does_not_need() {
        assert_eq!(LEVEL.shown(26.0), "26");
        assert_eq!(LEVEL.shown(100.0), "100");
        assert_eq!(Bounds::whole(0, 86400).shown(86400.0), "86400");
        assert_eq!(CHANCE.shown(5.0), "5");
        assert_eq!(CHANCE.shown(12.5), "12.5");
        assert_eq!(CHANCE.shown(100.0), "100");
        assert_eq!(CHANCE.shown(0.0), "0");
        assert_eq!(CHANCE.shown(CHANCE.fit(-0.04)), "0");
        // A value from a file is shown as it is, not moved inside the limits.
        assert_eq!(LEVEL.shown(150.0), "150");
    }

    const SIZE: Vec2 = Vec2::new(80.0, 28.0);

    // The field in an egui context with no window, fed the events a person would cause.
    struct Bench {
        ctx: egui::Context,
        value: f64,
        bounds: Bounds,
        time: f64,
        middle: egui::Pos2,
        // The id the widget after the field would get.
        next: Id,
        // Whether a text box had the focus as the frame began, when the app reads its own keys.
        began_typing: bool,
    }

    impl Bench {
        fn new(value: f64) -> Bench {
            Bench::with(value, LEVEL)
        }

        fn with(value: f64, bounds: Bounds) -> Bench {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            let mut bench = Bench {
                ctx,
                value,
                bounds,
                time: 0.0,
                middle: egui::Pos2::ZERO,
                next: Id::NULL,
                began_typing: false,
            };
            bench.frame(vec![]);
            bench
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.frame_holding(Modifiers::NONE, events);
        }

        fn frame_holding(&mut self, keys: Modifiers, mut events: Vec<egui::Event>) {
            events.insert(0, egui::Event::ModifiersChanged(keys));
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(300.0, 200.0),
                )),
                time: Some(self.time),
                events,
                focused: true,
                ..Default::default()
            };
            self.time += 1.0 / 60.0;
            let (value, middle, next) = (&mut self.value, &mut self.middle, &mut self.next);
            let (began_typing, bounds) = (&mut self.began_typing, self.bounds);
            let mut out = self.ctx.run_ui(input, |ui| {
                *began_typing = ui.ctx().text_edit_focused();
                *middle = ui.cursor().min + SIZE / 2.0;
                field(ui, value, bounds, SIZE, false);
                *next = ui.next_auto_id();
            });
            // Nothing draws the font texture here, and egui will not let it be dropped unseen.
            out.textures_delta.clear();
        }

        fn pointer(&self, dx: f32) -> egui::Event {
            egui::Event::PointerMoved(self.middle + Vec2::new(dx, 0.0))
        }

        fn button(&self, pressed: bool) -> egui::Event {
            Bench::button_at(self.middle, pressed)
        }

        fn button_at(pos: egui::Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }
        }

        fn click(&mut self) {
            self.frame(vec![self.pointer(0.0)]);
            self.frame(vec![self.button(true)]);
            self.frame(vec![self.button(false)]);
            self.frame(vec![]);
        }

        fn click_away(&mut self) {
            let away = self.middle + Vec2::new(0.0, 100.0);
            self.frame(vec![egui::Event::PointerMoved(away)]);
            self.frame(vec![Bench::button_at(away, true)]);
            self.frame(vec![Bench::button_at(away, false)]);
            self.frame(vec![]);
        }

        // Presses on the field, moves far enough to be a drag, then `px` more, and lets go.
        fn drag(&mut self, px: f32) {
            self.frame(vec![self.pointer(0.0)]);
            self.frame(vec![self.button(true)]);
            self.frame(vec![self.pointer(10.0)]);
            self.frame(vec![self.pointer(10.0 + px)]);
            self.frame(vec![self.button(false)]);
            self.frame(vec![]);
        }

        fn type_text(&mut self, text: &str) {
            for c in text.chars() {
                self.frame(vec![egui::Event::Text(c.to_string())]);
            }
        }

        fn press(&mut self, key: Key, keys: Modifiers) {
            let event = egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: keys,
            };
            self.frame_holding(keys, vec![event]);
        }

        fn typing(&self) -> bool {
            self.ctx.text_edit_focused()
        }
    }

    #[test]
    fn dragging_the_field_changes_the_value_and_ctrl_takes_over_mid_drag() {
        let mut bench = Bench::new(26.0);
        bench.frame(vec![bench.pointer(0.0)]);
        bench.frame(vec![bench.button(true)]);
        // Far enough to be a drag and not a click. Steps count from here.
        bench.frame(vec![bench.pointer(10.0)]);
        assert_eq!(bench.value, 26.0);
        bench.frame(vec![bench.pointer(35.0)]);
        assert_eq!(bench.value, 31.0);
        bench.frame_holding(Modifiers::CTRL, vec![bench.pointer(35.0)]);
        assert_eq!(bench.value, 31.0);
        bench.frame_holding(Modifiers::CTRL, vec![bench.pointer(45.0)]);
        assert_eq!(bench.value, 41.0);
        bench.frame(vec![bench.button(false)]);
        bench.frame(vec![]);
        assert_eq!(bench.value, 41.0);
        assert!(!bench.typing(), "a drag does not open the text box");
    }

    #[test]
    fn a_click_selects_the_number_so_typing_replaces_it_and_enter_keeps_it() {
        let mut bench = Bench::new(26.0);
        bench.click();
        assert!(bench.typing());
        bench.type_text("4");
        assert_eq!(bench.value, 4.0);
        bench.type_text("2");
        assert_eq!(bench.value, 42.0);
        bench.press(Key::Enter, Modifiers::NONE);
        bench.frame(vec![]);
        assert!(!bench.typing());
        assert_eq!(bench.value, 42.0);
    }

    #[test]
    fn esc_puts_back_the_value_from_before_typing() {
        let mut bench = Bench::new(26.0);
        bench.click();
        bench.type_text("7");
        assert_eq!(bench.value, 7.0);
        bench.press(Key::Escape, Modifiers::NONE);
        assert_eq!(bench.value, 26.0);
        assert!(
            bench.began_typing,
            "the app must still see a text box, or Esc would also deselect the region"
        );
        assert!(!bench.typing());
        bench.frame(vec![]);
        assert_eq!(bench.value, 26.0);
    }

    #[test]
    fn typing_past_a_limit_stops_at_it() {
        let mut bench = Bench::new(26.0);
        bench.click();
        bench.type_text("150");
        assert_eq!(bench.value, 99.0);
    }

    #[test]
    fn text_that_is_no_number_changes_nothing() {
        let mut bench = Bench::new(26.0);
        bench.click();
        bench.type_text("x");
        assert_eq!(bench.value, 26.0);
        bench.press(Key::Enter, Modifiers::NONE);
        bench.frame(vec![]);
        assert_eq!(bench.value, 26.0);
    }

    #[test]
    fn a_second_drag_starts_from_where_the_first_left_the_value() {
        let mut bench = Bench::new(26.0);
        bench.drag(25.0);
        assert_eq!(bench.value, 31.0);
        bench.drag(-10.0);
        assert_eq!(bench.value, 29.0);
    }

    #[test]
    fn esc_after_arrows_still_puts_back_the_value_from_before_typing() {
        let mut bench = Bench::new(26.0);
        bench.click();
        bench.press(Key::ArrowUp, Modifiers::NONE);
        bench.press(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(bench.value, 28.0);
        bench.press(Key::Escape, Modifiers::NONE);
        assert_eq!(bench.value, 26.0);
    }

    #[test]
    fn esc_goes_back_only_as_far_as_the_last_value_kept() {
        let mut bench = Bench::new(26.0);
        bench.click();
        bench.type_text("42");
        bench.press(Key::Enter, Modifiers::NONE);
        bench.click();
        bench.type_text("7");
        assert_eq!(bench.value, 7.0);
        bench.press(Key::Escape, Modifiers::NONE);
        assert_eq!(bench.value, 42.0);
    }

    #[test]
    fn a_click_elsewhere_ends_typing_and_keeps_the_value() {
        let mut bench = Bench::new(26.0);
        bench.click();
        bench.type_text("42");
        bench.click_away();
        assert!(!bench.typing());
        assert_eq!(bench.value, 42.0);
    }

    #[test]
    fn typed_text_gives_way_when_something_else_changes_the_value() {
        let mut bench = Bench::new(26.0);
        bench.click();
        bench.type_text("7");
        bench.value = 5.0;
        bench.frame(vec![]);
        assert_eq!(bench.value, 5.0);
        // The text is now "5", not "7": a digit added at its end makes 50.
        bench.press(Key::ArrowRight, Modifiers::NONE);
        bench.type_text("0");
        assert_eq!(bench.value, 50.0);
    }

    #[test]
    fn a_field_left_alone_does_not_touch_a_value_it_could_not_hold() {
        let mut level = Bench::new(150.0);
        level.frame(vec![level.pointer(0.0)]);
        level.frame(vec![]);
        assert_eq!(level.value, 150.0);

        let mut chance = Bench::with(12.34, CHANCE);
        chance.frame(vec![chance.pointer(0.0)]);
        chance.frame(vec![]);
        assert_eq!(chance.value, 12.34);
    }

    #[test]
    fn up_and_down_step_the_value_while_typing() {
        let mut bench = Bench::new(26.0);
        bench.click();
        bench.press(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(bench.value, 27.0);
        bench.press(Key::ArrowUp, Modifiers::CTRL);
        assert_eq!(bench.value, 32.0);
        bench.press(Key::ArrowDown, Modifiers::SHIFT);
        assert_eq!(bench.value, 31.0);
        assert!(bench.typing(), "arrows do not move the focus away");
        // The text follows the arrows: it is "31" now, and less its last digit that is 3.
        bench.press(Key::ArrowRight, Modifiers::NONE);
        bench.press(Key::Backspace, Modifiers::NONE);
        assert_eq!(bench.value, 3.0);
    }

    #[test]
    fn what_comes_after_the_field_keeps_its_id_when_the_text_box_opens() {
        let mut bench = Bench::new(26.0);
        let at_rest = bench.next;
        bench.click();
        assert!(bench.typing());
        assert_eq!(bench.next, at_rest);
    }
}
