//! Controls shared by native Varco windows. Each can be reached with Tab and pressed with Enter or
//! Space, and shows a ring when the keyboard is what reached it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{Palette, size};

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(format!("own/{name}.svg")).flex_none().size(px(size)).text_color(color)
}

/// The coloured icon of a Varco application by its window's `app_id`, a plain one for any other.
pub fn app_icon(app: &str, size: f32) -> Img {
    let app = match app {
        "varco-browser" => "varco",
        "varco" | "varco-chat" | "varco-files" | "varco-mail" | "varco-monitor" | "varco-notepad" | "varco-settings" | "varco-terminal" | "varco-viewer" => app,
        _ => "generic",
    };
    img(SharedString::from(format!("app/{app}.svg"))).flex_none().size(px(size))
}

/// `Ctrl+T`, or `⌘T` on a Mac.
pub fn keys(key: &str) -> String {
    if cfg!(target_os = "macos") {
        key.replace("Ctrl+", "⌘").replace("Shift+", "⇧").replace("Alt+", "⌥")
    } else {
        key.to_owned()
    }
}

thread_local! {
    /// The last press of the mouse: when, where, and whether the pointer is still there.
    static PRESSED: Cell<Option<(Instant, Point<Pixels>, bool)>> = const { Cell::new(None) };
}

/// Every window tells of a press and of the pointer's moves, through
/// [`pointer_watch`](crate::titlebar::pointer_watch).
pub(crate) fn pressed(at: Point<Pixels>) {
    PRESSED.set(Some((Instant::now(), at, true)));
}

pub(crate) fn moved(to: Point<Pixels>) {
    if let Some((when, at, true)) = PRESSED.get() && at != to {
        PRESSED.set(Some((when, at, false)));
    }
}

/// The name of a control, when the pointer rests on it. GPUI shows it half a second after the pointer
/// came, even if the control was pressed meanwhile: it would lie over what the press opened. So it says
/// nothing just after a press, nor while the pointer has not moved from there.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    const JUST: Duration = Duration::from_millis(600);
    let text = text.into();
    move |window, cx| match PRESSED.get() {
        Some((when, _, still)) if still || when.elapsed() < JUST => cx.new(|_| EmptyView).into(),
        _ => Tooltip::new(text.clone()).build(window, cx),
    }
}

/// Makes `el` a stop of the Tab key with a ring at its edge. A click leaves the focus where it was:
/// who writes goes on writing after pressing a button.
pub fn reachable(el: Stateful<Div>, p: &Palette) -> Stateful<Div> {
    // Inside: a shadow around an element without a background would fill it.
    ringed(el, vec![BoxShadow { spread_radius: px(2.0), inset: true, ..BoxShadow::new(px(0.0), px(0.0), p.accent) }])
}

/// [`reachable`] for an element filled with the strong colour `fill`: the ring is of `ink`, the colour
/// of its text, with one more of `fill` around it.
pub fn reachable_on(el: Stateful<Div>, fill: Hsla, ink: Hsla) -> Stateful<Div> {
    let ring = |color, inset, wide| BoxShadow { spread_radius: px(wide), inset, ..BoxShadow::new(px(0.0), px(0.0), color) };
    ringed(el, vec![ring(fill, false, 3.0), ring(ink, true, 1.5)])
}

fn ringed(el: Stateful<Div>, ring: Vec<BoxShadow>) -> Stateful<Div> {
    el.tab_index(0)
        .focus_visible(move |s| s.shadow(ring))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// A button of the toolbar.
pub fn tool(id: impl Into<ElementId>, name: &str, label: &'static str, enabled: bool, p: &Palette) -> Stateful<Div> {
    let (hover, pressed) = (p.hover, p.pressed);
    square(id, name, label, if enabled { p.text.opacity(0.82) } else { p.faint.opacity(0.5) })
        .when(enabled, |el| reachable(el, p).hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)))
}

/// A tool that stays on: a preview, a filter, a panel that is open.
pub fn tool_on(id: impl Into<ElementId>, name: &str, label: &'static str, on: bool, p: &Palette) -> Stateful<Div> {
    if !on {
        return tool(id, name, label, true, p).aria_toggled(Toggled::False);
    }
    reachable(square(id, name, label, p.accent), p).aria_toggled(Toggled::True).bg(p.wash)
}

/// A tool that opens a menu. Its tooltip goes away while a menu is open, where it would cover it.
pub fn opener(id: impl Into<ElementId>, name: &str, label: &'static str, open: bool, p: &Palette) -> Stateful<Div> {
    if !open {
        return tool(id, name, label, true, p);
    }
    reachable(bare(id, name, label, p.text.opacity(0.82)), p)
}

fn square(id: impl Into<ElementId>, name: &str, label: &'static str, ink: Hsla) -> Stateful<Div> {
    bare(id, name, label, ink).tooltip(tip(label))
}

fn bare(id: impl Into<ElementId>, name: &str, label: &'static str, ink: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size::CONTROL))
        .rounded(px(size::RADIUS))
        .child(icon(name, 17.0, ink))
}

/// A small one, inside something else.
pub fn small(id: impl Into<ElementId>, name: &str, label: &'static str, p: &Palette) -> Stateful<Div> {
    let hover = p.pressed;
    let button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(6.0))
        .child(icon(name, 14.0, p.muted))
        .hover(move |s| s.bg(hover))
        .tooltip(tip(label));
    reachable(button, p)
}

/// `main` for the one thing a window or a dialog is there to do.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, main: bool, p: &Palette) -> Stateful<Div> {
    if main { plate(id, label, p.accent, p.on_accent, p.accent.opacity(0.88), p) } else { plate(id, label, p.hover, p.text, p.pressed, p) }
}

/// The button of what can't be undone.
pub fn danger(id: impl Into<ElementId>, label: impl Into<SharedString>, p: &Palette) -> Stateful<Div> {
    plate(id, label, p.danger, if p.dark { p.page } else { white() }, p.danger.opacity(0.88), p)
}

fn plate(id: impl Into<ElementId>, label: impl Into<SharedString>, bg: Hsla, ink: Hsla, over: Hsla, p: &Palette) -> Stateful<Div> {
    let label = label.into();
    let button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.0))
        .h(px(size::CONTROL))
        .px(px(14.0))
        .rounded(px(size::RADIUS))
        .bg(bg)
        .text_color(ink)
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .hover(move |s| s.bg(over))
        .child(label);
    if bg.a < 1.0 { reachable(button, p) } else { reachable_on(button, bg, ink) }
}

/// On or off, at once: what waits for a Save button is a check box, not this.
pub fn switch(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, p: &Palette) -> Stateful<Div> {
    let (track, knob) = if on { (p.accent, p.on_accent) } else { (p.faint.opacity(0.45), if p.dark { p.text } else { white() }) };
    let button = div()
        .id(id)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .flex()
        .flex_none()
        .items_center()
        .w(px(38.0))
        .h(px(22.0))
        .px(px(3.0))
        .rounded_full()
        .bg(track)
        .when(on, |el| el.justify_end())
        .child(div().size(px(16.0)).rounded_full().bg(knob));
    if on { reachable_on(button, p.accent, p.on_accent) } else { reachable(button, p) }
}

/// One of a few, all of them in sight. `pick` gets the place in `options`.
pub fn segmented(
    id: &'static str, options: &[(&str, &'static str)], chosen: usize, p: &Palette,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let pick = Rc::new(pick);
    div().flex().flex_none().gap(px(2.0)).p(px(2.0)).rounded(px(size::RADIUS + 1.0)).bg(p.hover).children(options.iter().enumerate().map(|(i, (glyph, label))| {
        let on = i == chosen;
        let (hover, pick) = (p.hover, pick.clone());
        let part = div()
            .id((id, i))
            .role(Role::RadioButton)
            .aria_label(*label)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .h(px(28.0))
            .px(px(12.0))
            .rounded(px(size::RADIUS - 1.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if on { p.text } else { p.muted })
            .map(|el| if on { el.bg(if p.dark { p.faint.opacity(0.42) } else { p.card }).shadow(vec![BoxShadow { blur_radius: px(2.0), ..BoxShadow::new(px(0.0), px(1.0), black().opacity(0.14)) }]) } else { el.hover(move |s| s.bg(hover)) })
            .when(!glyph.is_empty(), |el| el.child(icon(glyph, 15.0, if on { p.accent } else { p.muted })))
            .when(!label.is_empty(), |el| el.child(*label))
            .on_click(move |_, window, cx| pick(i, window, cx));
        reachable(part, p)
    }))
}

/// From 0 to 1. The arrow keys move it by a twentieth.
pub fn slider(
    id: impl Into<ElementId>, label: impl Into<SharedString>, value: f32, p: &Palette,
    change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    const KNOB: f32 = 16.0;
    let value = value.clamp(0.0, 1.0);
    let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let change = Rc::new(change);
    let at = {
        let place = place.clone();
        move |x: Pixels| {
            let bounds = place.get();
            let room = f32::from(bounds.size.width) - KNOB;
            if room <= 0.0 { 0.0 } else { ((f32::from(x - bounds.left()) - KNOB / 2.0) / room).clamp(0.0, 1.0) }
        }
    };
    let (press, drag, step) = (change.clone(), change.clone(), change);
    let from = at.clone();
    let track = div()
        .id(id)
        .role(Role::Slider)
        .aria_label(label)
        .aria_numeric_value(f64::from(value * 100.0))
        .relative()
        .flex_1()
        .min_w(px(60.0))
        .h(px(24.0))
        .rounded_full()
        .child(canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().size_full())
        .child(div().absolute().top(px(10.0)).left_0().right_0().h(px(4.0)).rounded_full().bg(p.pressed))
        .child(div().absolute().top(px(10.0)).left_0().h(px(4.0)).rounded_full().bg(p.accent).w(relative(value)))
        // The knob stays inside the track at both ends.
        .child(div().absolute().top(px(4.0)).left_0().right(px(KNOB)).h(px(KNOB)).child(
            div().absolute().left(relative(value)).size(px(KNOB)).rounded_full().bg(if p.dark { p.text } else { white() })
                .shadow(vec![BoxShadow { blur_radius: px(3.0), ..BoxShadow::new(px(0.0), px(1.0), black().opacity(0.35)) }]),
        ))
        .on_mouse_move(move |event, window, cx| if event.dragging() { drag(from(event.position.x), window, cx) })
        .on_key_down(move |event, window, cx| {
            let by = match event.keystroke.key.as_str() {
                "left" | "down" => -0.05,
                "right" | "up" => 0.05,
                _ => return,
            };
            cx.stop_propagation();
            step((value + by).clamp(0.0, 1.0), window, cx);
        });
    reachable(track, p).on_mouse_down(MouseButton::Left, move |event, window, cx| press(at(event.position.x), window, cx))
}

pub fn shadow(p: &Palette) -> Vec<BoxShadow> {
    let layer = |y: f32, blur: f32, a: f32| BoxShadow {
        color: hsla(0.0, 0.0, 0.0, a),
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
        inset: false,
    };
    if p.dark { vec![layer(10.0, 32.0, 0.45), layer(1.0, 3.0, 0.3)] } else { vec![layer(10.0, 32.0, 0.15), layer(1.0, 3.0, 0.07)] }
}

/// The plate of a menu or a panel over the page.
pub fn panel(p: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(size::CARD))
        .border_1()
        .border_color(p.line)
        .bg(p.over)
        .text_color(p.text)
        .text_size(px(13.0))
        .shadow(shadow(p))
        .occlude()
}

pub fn menu_row(id: impl Into<ElementId>, name: Option<&str>, label: impl Into<SharedString>, key: &str, p: &Palette) -> Stateful<Div> {
    let hover = p.hover;
    let label = label.into();
    let row = div()
        .id(id)
        .role(Role::MenuItem)
        .aria_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.0))
        .h(px(size::CONTROL))
        .px(px(10.0))
        .rounded(px(7.0))
        .hover(move |s| s.bg(hover))
        .children(name.map(|name| icon(name, 16.0, p.muted)))
        .child(div().flex_1().child(label))
        .when(!key.is_empty(), |el| el.child(div().text_size(px(size::SMALL)).text_color(p.muted).child(keys(key))));
    reachable(row, p)
}

pub fn rule(p: &Palette) -> Div {
    div().flex_none().h(px(1.0)).my(px(5.0)).bg(p.line)
}

/// A field of one line.
pub fn field(input: &Entity<InputState>, name: Option<&str>, focused: bool, p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(size::CONTROL + 2.0))
        .pl(px(if name.is_some() { 10.0 } else { 2.0 }))
        .rounded(px(size::RADIUS))
        .border_1()
        .border_color(if focused { p.accent } else { p.line })
        .bg(p.field)
        .children(name.map(|name| icon(name, 15.0, p.muted)))
        .child(Input::new(input).appearance(false).text_size(px(13.5)))
}

/// The column of places or pages at the left of a window.
pub fn side(p: &Palette) -> Div {
    div().flex().flex_col().flex_none().w(px(size::SIDE)).h_full().min_h_0().gap(px(2.0)).p(px(10.0)).bg(p.bar).border_r_1().border_color(p.line)
}

/// One of them.
pub fn side_row(id: impl Into<ElementId>, glyph: &str, label: impl Into<SharedString>, chosen: bool, p: &Palette) -> Stateful<Div> {
    let hover = p.hover;
    let label = label.into();
    let row = div()
        .id(id)
        .role(Role::Tab)
        .aria_label(label.clone())
        .aria_selected(chosen)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.0))
        .h(px(34.0))
        .px(px(10.0))
        .rounded(px(size::RADIUS))
        .text_size(px(size::TEXT))
        .map(|el| if chosen { el.bg(p.wash).text_color(p.accent).font_weight(FontWeight::MEDIUM) } else { el.hover(move |s| s.bg(hover)) })
        .child(icon(glyph, 17.0, if chosen { p.accent } else { p.muted }))
        .child(div().flex_1().min_w_0().truncate().child(label));
    reachable(row, p)
}

/// The name of a section inside a window.
pub fn heading(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().flex_none().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(p.muted).child(text.into())
}

/// Settings that belong together: `setting` rows with a line between them.
pub fn card(rows: impl IntoIterator<Item = AnyElement>, p: &Palette) -> Div {
    div().flex_none().flex().flex_col().rounded(px(size::CARD)).border_1().border_color(p.line).bg(p.card)
        .children(rows.into_iter().enumerate().map(|(i, row)| div().when(i > 0, |el| el.border_t_1().border_color(p.line)).child(row)))
}

/// What a setting is at the left, its control at the right. `note` may be empty.
pub fn setting(glyph: &str, name: impl Into<SharedString>, note: impl Into<SharedString>, control: impl IntoElement, p: &Palette) -> AnyElement {
    let note = note.into();
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .min_h(px(54.0))
        .px(px(size::PAD))
        .py(px(8.0))
        .when(!glyph.is_empty(), |el| el.child(icon(glyph, 18.0, p.muted)))
        .child(
            div().flex_1().min_w_0().flex().flex_col().gap(px(1.0)).child(name.into())
                .when(!note.is_empty(), |el| el.child(div().text_size(px(size::SMALL)).text_color(p.muted).child(note))),
        )
        .child(control)
        .into_any_element()
}

/// Where there is nothing yet: what would be here, and how it gets here. Add the button that does it.
pub fn empty(glyph: &str, title: impl Into<SharedString>, note: impl Into<SharedString>, p: &Palette) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .p(px(24.0))
        .text_center()
        .child(icon(glyph, 30.0, p.faint))
        .child(div().mt(px(8.0)).text_size(px(size::TITLE)).font_weight(FontWeight::MEDIUM).child(title.into()))
        .child(div().max_w(px(340.0)).text_size(px(13.0)).text_color(p.muted).child(note.into()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tone { Info, Good, Warning, Bad }

/// A line that says what happened, inside the window it happened in. Add a button to answer it.
pub fn banner(tone: Tone, text: impl Into<SharedString>, p: &Palette) -> Div {
    let (glyph, ink) = match tone {
        Tone::Info => ("info", p.accent),
        Tone::Good => ("circle-check", p.success),
        Tone::Warning => ("triangle-alert", p.warning),
        Tone::Bad => ("circle-alert", p.danger),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.0))
        .min_h(px(38.0))
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(size::RADIUS))
        .bg(ink.opacity(if p.dark { 0.14 } else { 0.09 }))
        .text_size(px(13.0))
        .child(icon(glyph, 16.0, ink))
        .child(div().flex_1().min_w_0().child(text.into()))
}

/// A number beside a name: messages to read, windows open.
pub fn count(n: usize, p: &Palette) -> Div {
    div().flex_none().flex().items_center().justify_center().h(px(18.0)).min_w(px(18.0)).px(px(5.0)).rounded_full()
        .bg(p.accent).text_color(p.on_accent).text_size(px(11.0)).font_weight(FontWeight::SEMIBOLD)
        .child(if n > 99 { "99+".to_owned() } else { n.to_string() })
}

/// A key as it is printed on the keyboard.
pub fn key(name: &str, p: &Palette) -> Div {
    div().flex_none().px(px(6.0)).py(px(1.0)).rounded(px(5.0)).border_1().border_color(p.line).bg(p.hover)
        .text_size(px(11.0)).text_color(p.muted).child(keys(name))
}

pub fn spinner(id: impl Into<ElementId>, size: f32, color: Hsla) -> impl IntoElement {
    icon("loader-circle", size, color).with_animation(id, Animation::new(Duration::from_millis(900)).repeat(), |el, t| {
        el.with_transformation(Transformation::rotate(percentage(t)))
    })
}

/// The last key pressed in a surface. One that closes with a key still down is not told when it goes
/// up, and the key goes on repeating in the next surface of the same program.
#[derive(Default)]
pub struct Pressed(Option<String>);

impl Pressed {
    /// Whether this key was pressed here, and not in a surface that is gone.
    pub fn here(&mut self, event: &KeyDownEvent) -> bool {
        if !event.is_held { self.0 = Some(event.keystroke.key.clone()); }
        self.0.as_deref() == Some(event.keystroke.key.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::{KeyDownEvent, Keystroke, Pressed};

    #[test]
    fn a_key_held_since_another_surface_is_not_heard() {
        let event = |key: &str, is_held| KeyDownEvent { keystroke: Keystroke::parse(key).unwrap(), is_held, prefer_character_input: false };
        let mut pressed = Pressed::default();
        assert!(!pressed.here(&event("escape", true)));
        assert!(pressed.here(&event("down", false)) && pressed.here(&event("down", true)));
        assert!(!pressed.here(&event("escape", true)) && pressed.here(&event("escape", false)));
    }
}
