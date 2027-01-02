//! Controls shared by native Varco windows. Each can be reached with Tab and pressed with Enter or
//! Space, and shows a ring when the keyboard is what reached it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::menu;
use crate::theme::{Palette, size};

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(format!("own/{name}.svg")).flex_none().size(px(size)).text_color(color)
}

/// The icon of a Varco application by its window's `app_id`, a plain one for any other.
pub fn app_icon(app: &str, size: f32) -> Img {
    let app = match app {
        "varco-browser" => "varco",
        "varco" | "varco-chat" | "varco-files" | "varco-install" | "varco-mail" | "varco-monitor" | "varco-notepad" | "varco-settings" | "varco-terminal" | "varco-viewer" => app,
        _ => "generic",
    };
    img(SharedString::from(format!("app/{size:.0}/{app}.svg"))).flex_none().size(px(size))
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

/// The name of a control, when the pointer rests on it, and after two spaces its key: `Find  Ctrl+F`.
/// GPUI shows it half a second after the pointer came, even if the control was pressed meanwhile: it
/// would lie over what the press opened. So it says nothing just after a press, nor while the pointer
/// has not moved from there.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    const JUST: Duration = Duration::from_millis(600);
    let text = text.into();
    move |window, cx| match PRESSED.get() {
        Some((when, _, still)) if still || when.elapsed() < JUST => cx.new(|_| EmptyView).into(),
        _ => {
            let text = text.clone();
            Tooltip::element(move |_, cx| {
                let (name, key) = text.split_once("  ").unwrap_or((&text, ""));
                div().flex().gap(px(10.0)).text_size(px(size::SMALL)).child(name.to_owned())
                    .when(!key.is_empty(), |el| el.child(div().text_color(cx.theme().muted_foreground).child(keys(key))))
            }).build(window, cx)
        }
    }
}

/// Makes `el` a stop of the Tab key with a ring at its edge. A click leaves the focus where it was:
/// who writes goes on writing after pressing a button.
pub fn reachable(el: Stateful<Div>, p: &Palette) -> Stateful<Div> {
    // Inside: a shadow around an element without a background would fill it.
    ringed(el, vec![BoxShadow { spread_radius: px(2.0), inset: true, ..BoxShadow::new(px(0.0), px(0.0), p.accent) }])
}

/// [`reachable`] for an element filled with a strong colour: the ring is outside, a little away from it.
pub fn reachable_on(el: Stateful<Div>, p: &Palette) -> Stateful<Div> {
    let ring = |color, wide| BoxShadow { spread_radius: px(wide), ..BoxShadow::new(px(0.0), px(0.0), color) };
    ringed(el, vec![ring(p.accent, 4.0), ring(p.over, 2.0)])
}

fn ringed(el: Stateful<Div>, ring: Vec<BoxShadow>) -> Stateful<Div> {
    el.tab_index(0)
        .focus_visible(move |s| s.shadow(ring))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// An action with an icon, in the bar or beside what it acts on.
pub fn tool(id: impl Into<ElementId>, name: &str, label: &'static str, enabled: bool, p: &Palette) -> Stateful<Div> {
    let (hover, pressed) = (p.hover, p.selected);
    square(id, name, label, if enabled { p.text.opacity(0.78) } else { p.faint.opacity(0.7) })
        .when(enabled, |el| reachable(el, p).hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)))
}

/// A tool that stays on: a preview, a filter, a panel that is open.
pub fn tool_on(id: impl Into<ElementId>, name: &str, label: &'static str, on: bool, p: &Palette) -> Stateful<Div> {
    if !on {
        return tool(id, name, label, true, p).aria_toggled(Toggled::False);
    }
    reachable(square(id, name, label, p.text), p).aria_toggled(Toggled::True).bg(p.selected)
}

/// A tool that opens a menu. It stays lit while the menu is open, without a tooltip that would cover it.
pub fn opener(id: impl Into<ElementId>, name: &str, label: &'static str, open: bool, p: &Palette) -> Stateful<Div> {
    if !open {
        return tool(id, name, label, true, p);
    }
    reachable(bare(id, name, label, p.text), p).bg(p.selected)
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
        .child(icon(name, 16.0, ink))
}

/// A small one, inside something else.
pub fn small(id: impl Into<ElementId>, name: &str, label: &'static str, p: &Palette) -> Stateful<Div> {
    let hover = p.selected;
    let button = bare(id, name, label, p.muted).size(px(24.0)).hover(move |s| s.bg(hover)).tooltip(tip(label));
    reachable(button, p)
}

/// `main` for the one thing a window or a dialog is there to do.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, main: bool, p: &Palette) -> Stateful<Div> {
    if main {
        let over = p.fill.opacity(0.88);
        return reachable_on(plate(id, label, p.on_fill), p).bg(p.fill).hover(move |s| s.bg(over));
    }
    let over = p.selected;
    reachable(plate(id, label, p.text), p).bg(p.field).hover(move |s| s.bg(over))
}

/// An action that is only its name: under a message, in a notice.
pub fn plain(id: impl Into<ElementId>, label: impl Into<SharedString>, p: &Palette) -> Stateful<Div> {
    let over = p.hover;
    reachable(plate(id, label, p.text), p).hover(move |s| s.bg(over))
}

/// The button of what can't be undone.
pub fn danger(id: impl Into<ElementId>, label: impl Into<SharedString>, p: &Palette) -> Stateful<Div> {
    let over = p.selected;
    reachable(plate(id, label, p.danger), p).hover(move |s| s.bg(over))
}

fn plate(id: impl Into<ElementId>, label: impl Into<SharedString>, ink: Hsla) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.0))
        .h(px(size::CONTROL))
        .px(px(12.0))
        .rounded(px(size::RADIUS))
        .text_color(ink)
        .text_size(px(size::TEXT))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label)
}

/// On or off, at once: what waits for a Save button is a [`checkbox`].
pub fn switch(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, p: &Palette) -> Stateful<Div> {
    let off = if p.dark { rgb(0x5b5954).into() } else { p.faint };
    let button = div()
        .id(id)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .flex()
        .flex_none()
        .items_center()
        .w(px(34.0))
        .h(px(20.0))
        .px(px(2.0))
        .rounded_full()
        .bg(if on { p.accent } else { off })
        .when(on, |el| el.justify_end())
        .child(div().size(px(16.0)).rounded_full().bg(if on && p.dark { p.on_fill } else { white() }));
    reachable_on(button, p)
}

/// Yes or no, for what is done later. The words are part of what is pressed.
pub fn checkbox(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, p: &Palette) -> Stateful<Div> {
    let label = label.into();
    let tick = div().flex().flex_none().items_center().justify_center().size(px(16.0)).rounded(px(4.0))
        .map(|el| if on { el.bg(p.fill).child(icon("check", 12.0, p.on_fill)) } else { el.border_1().border_color(p.faint) });
    let row = div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .h(px(size::CONTROL))
        .px(px(4.0))
        .rounded(px(size::RADIUS))
        .child(tick)
        .child(label);
    reachable(row, p)
}

/// One of two to four, all of them in sight, as plain words. With an empty name the icon stands for it.
/// `pick` gets the place in `options`.
pub fn tabs(
    id: &'static str, options: &[(&str, &'static str)], chosen: usize, p: &Palette,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let pick = Rc::new(pick);
    div().flex().flex_none().gap(px(2.0)).children(options.iter().enumerate().map(|(i, (glyph, label))| {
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
            .h(px(size::CONTROL))
            .px(px(8.0))
            .rounded(px(size::RADIUS))
            .text_size(px(size::TEXT))
            .map(|el| if on { el.text_color(p.text).font_weight(FontWeight::SEMIBOLD) } else { el.text_color(p.muted).hover(move |s| s.bg(hover)) })
            .map(|el| if label.is_empty() { el.child(icon(glyph, 16.0, if on { p.text } else { p.muted })).when(on, |el| el.bg(p.selected)) } else { el.child(*label) })
            .on_click(move |_, window, cx| pick(i, window, cx));
        reachable(part, p)
    }))
}

/// One of several: the value now, which opens a menu with all of them. `pick` gets the place in `options`.
pub fn choice<T: Into<SharedString> + Clone + 'static>(
    id: impl Into<ElementId>, label: impl Into<SharedString>, options: &[T], chosen: usize, p: &Palette,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let options: Vec<SharedString> = options.iter().cloned().map(Into::into).collect();
    let (id, hover, lit, pick) = (id.into(), p.hover, p.selected, Rc::new(pick));
    let mine = id.clone();
    let now = options.get(chosen).cloned().unwrap_or_default();
    let button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(format!("{}: {now}", label.into()))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(size::CONTROL))
        .pl(px(10.0))
        .pr(px(6.0))
        .rounded(px(size::RADIUS))
        .hover(move |s| s.bg(hover))
        // Lit while its menu is open, as an opener is.
        .child(canvas(|_, _, _| (), move |bounds, _, window, cx| {
            if menu::opened(mine, window, cx) { window.paint_quad(fill(bounds, lit).corner_radii(px(size::RADIUS))) }
        }).absolute().inset_0())
        .child(now)
        .child(icon("chevron-down", 14.0, p.muted));
    menu::opens(reachable(button, p), move |_, _| options.iter().enumerate().map(|(i, name)| {
        let pick = pick.clone();
        Some(menu::row("", name.clone(), "", move |window, cx| pick(i, window, cx)).checked(i == chosen))
    }).collect())
}

/// From 0 to 1. The arrow keys move it by a twentieth.
pub fn slider(
    id: impl Into<ElementId>, label: impl Into<SharedString>, value: f32, p: &Palette,
    change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    const KNOB: f32 = 14.0;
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
        .rounded(px(size::RADIUS))
        .child(canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().size_full())
        .child(div().absolute().top(px(10.0)).left_0().right_0().h(px(4.0)).rounded_full().bg(p.selected))
        .child(div().absolute().top(px(10.0)).left_0().h(px(4.0)).rounded_full().bg(p.accent).w(relative(value)))
        // The knob stays inside the track at both ends.
        .child(div().absolute().top(px(5.0)).left_0().right(px(KNOB)).h(px(KNOB)).child(
            div().absolute().left(relative(value)).size(px(KNOB)).rounded_full().bg(p.accent),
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

/// Under what floats. The toolkit's blur is half of what the same number is on a web page.
pub fn shadow(p: &Palette) -> Vec<BoxShadow> {
    let ink = hsla(0.0, 0.0, 0.0, if p.dark { 0.45 } else { 0.16 });
    vec![BoxShadow { blur_radius: px(14.0), ..BoxShadow::new(px(0.0), px(8.0), ink) }]
}

/// The plate of a menu or a panel over the page.
pub fn panel(p: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(size::FLOAT))
        .border_1()
        .border_color(p.edge)
        .bg(p.over)
        .text_color(p.text)
        .text_size(px(size::TEXT))
        .shadow(shadow(p))
        .occlude()
}

/// A line of a list. Its text is what you put in it; a chosen one may be in medium weight.
pub fn row(id: impl Into<ElementId>, chosen: bool, p: &Palette) -> Stateful<Div> {
    let hover = p.hover;
    let line = div()
        .id(id)
        .aria_selected(chosen)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.0))
        .h(px(size::ROW))
        .px(px(10.0))
        .rounded(px(size::RADIUS))
        .map(|el| if chosen { el.bg(p.selected) } else { el.hover(move |s| s.bg(hover)) });
    reachable(line, p)
}

/// A line of a panel you make yourself. A whole menu is [`menu::show`].
pub fn menu_row(id: impl Into<ElementId>, name: Option<&str>, label: impl Into<SharedString>, key: &str, p: &Palette) -> Stateful<Div> {
    let label = label.into();
    row(id, false, p)
        .role(Role::MenuItem)
        .aria_label(label.clone())
        .h(px(size::CONTROL))
        .children(name.map(|name| icon(name, 16.0, p.muted)))
        .child(div().flex_1().child(label))
        .when(!key.is_empty(), |el| el.child(self::key(key, p)))
}

pub fn rule(p: &Palette) -> Div {
    div().flex_none().h(px(1.0)).mx(px(10.0)).my(px(5.0)).bg(p.line)
}

/// A field of one line. A press on its icon or its edge writes in it too.
pub fn field(input: &Entity<InputState>, name: Option<&str>, focused: bool, p: &Palette) -> Div {
    let write = input.clone();
    div()
        .cursor_text()
        // Around its text the toolkit keeps the press for itself and does nothing with it.
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            write.update(cx, |input, cx| input.focus(window, cx));
            window.prevent_default();
        })
        .flex()
        .items_center()
        .h(px(size::ROW))
        .pl(px(if name.is_some() { 10.0 } else { 2.0 }))
        .rounded(px(size::RADIUS))
        .border(px(1.5))
        .map(|el| if focused { el.border_color(p.accent).bg(p.page) } else { el.border_color(transparent_black()).bg(p.field) })
        .children(name.map(|name| icon(name, 16.0, p.muted)))
        .child(Input::new(input).appearance(false).text_size(px(size::TEXT)))
}

/// The column of places or pages at the left of a window, as high as the window. Its first line stands beside the bar.
pub fn side(p: &Palette) -> Div {
    div().flex().flex_col().flex_none().w(px(size::SIDE)).h_full().min_h_0().gap(px(1.0)).px(px(8.0)).pt(px(6.0)).pb(px(8.0)).bg(p.side)
}

/// The column over the content, in a window narrower than [`size::FOLD`]. A `panel-left` tool at the left of the
/// bar opens it. A press beside it closes it.
pub fn side_over(side: Div, p: &Palette, close: impl Fn(&mut Window, &mut App) + 'static) -> Stateful<Div> {
    div().id("side-around").absolute().inset_0().occlude()
        .on_any_mouse_down(move |_, window, cx| {
            cx.stop_propagation();
            close(window, cx);
        })
        .child(side.shadow(shadow(p)).on_any_mouse_down(|_, _, cx| cx.stop_propagation()))
}

/// One of them.
pub fn side_row(id: impl Into<ElementId>, glyph: &str, label: impl Into<SharedString>, chosen: bool, p: &Palette) -> Stateful<Div> {
    let label = label.into();
    row(id, chosen, p)
        .role(Role::Tab)
        .aria_label(label.clone())
        .text_size(px(size::TEXT))
        .when(chosen, |el| el.font_weight(FontWeight::MEDIUM))
        .child(icon(glyph, 16.0, if chosen { p.text } else { p.muted }))
        .child(div().flex_1().min_w_0().truncate().child(label))
}

/// The name of a section inside a window.
pub fn heading(text: impl Into<SharedString>, p: &Palette) -> Div {
    div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(text.into())
}

/// Settings that belong together: `setting` rows with a line between them.
pub fn group(rows: impl IntoIterator<Item = AnyElement>, p: &Palette) -> Div {
    div().flex_none().flex().flex_col()
        .children(rows.into_iter().enumerate().map(|(i, row)| div().when(i > 0, |el| el.border_t_1().border_color(p.line)).child(row)))
}

/// What a setting is at the left, its control at the right, or below where there is no room for both.
/// `glyph` and `note` may be empty.
pub fn setting(glyph: &str, name: impl Into<SharedString>, note: impl Into<SharedString>, control: impl IntoElement, p: &Palette) -> AnyElement {
    let note = note.into();
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(12.0))
        .gap_y(px(4.0))
        .min_h(px(if note.is_empty() { 44.0 } else { 52.0 }))
        .py(px(6.0))
        .when(!glyph.is_empty(), |el| el.child(icon(glyph, 16.0, p.muted)))
        .child(
            div().flex_1().min_w(px(150.0)).flex().flex_col().line_height(px(18.0)).child(name.into())
                .when(!note.is_empty(), |el| el.child(div().text_size(px(size::SMALL)).line_height(px(16.0)).text_color(p.muted).child(note))),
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
        .gap(px(4.0))
        .p(px(24.0))
        .text_center()
        .text_size(px(size::TEXT))
        .line_height(px(18.0))
        .child(icon(glyph, 24.0, p.faint).mb(px(8.0)))
        .child(div().font_weight(FontWeight::MEDIUM).child(title.into()))
        .child(div().max_w(px(340.0)).text_color(p.muted).child(note.into()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tone { Info, Good, Warning, Bad }

/// A notice: a line about what the window shows, that stays until it is answered. Add [`plain`] buttons.
pub fn banner(tone: Tone, text: impl Into<SharedString>, p: &Palette) -> Div {
    let (glyph, ink) = match tone {
        Tone::Info => ("info", p.muted),
        Tone::Good => ("circle-check", p.success),
        Tone::Warning => ("triangle-alert", p.warning),
        Tone::Bad => ("circle-alert", p.danger),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.0))
        .min_h(px(40.0))
        .pl(px(12.0))
        .pr(px(6.0))
        .py(px(5.0))
        .rounded(px(size::RADIUS))
        .bg(p.field)
        .text_size(px(size::TEXT))
        .line_height(px(18.0))
        .child(icon(glyph, 16.0, ink))
        .child(div().flex_1().min_w_0().child(text.into()))
}

/// The message at the foot: what was just done. It goes by itself after [`FOOT`]. The window's root is `relative`.
pub fn foot(text: impl Into<SharedString>, actions: impl IntoIterator<Item = Stateful<Div>>, p: &Palette) -> Div {
    foot_held(text, actions, p, |_, _, _| {})
}

/// [`foot`], telling when the pointer comes over it and leaves: meanwhile it stays.
pub fn foot_held(
    text: impl Into<SharedString>, actions: impl IntoIterator<Item = Stateful<Div>>, p: &Palette,
    over: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Div {
    let plate = div().id("foot").on_hover(over).flex().items_center().gap(px(4.0)).h(px(38.0)).max_w(relative(0.9)).pl(px(14.0)).pr(px(6.0))
        .rounded(px(8.0)).bg(p.fill).text_color(p.on_fill).text_size(px(size::TEXT)).shadow(shadow(p)).occlude()
        .child(div().min_w_0().truncate().pr(px(8.0)).child(text.into())).children(actions);
    div().absolute().bottom(px(16.0)).left_0().right_0().flex().justify_center().child(plate)
}

/// How long the message at the foot stays, unless the pointer is over it.
pub const FOOT: Duration = Duration::from_secs(6);

/// Takes the message away once it has been there for [`FOOT`]. `held` says whether the pointer is over it, when it
/// waits, or `None` when that message is gone already.
pub fn foot_clock<T: 'static>(cx: &mut Context<T>, held: impl Fn(&T) -> Option<bool> + 'static, gone: impl Fn(&mut T) + 'static) {
    cx.spawn(async move |this, cx| {
        let mut wait = FOOT;
        loop {
            cx.background_executor().timer(wait).await;
            wait = Duration::from_secs(1);
            let again = this.update(cx, |this, cx| {
                let held = held(this);
                if held == Some(false) { gone(this); cx.notify() }
                held == Some(true)
            });
            if !again.unwrap_or(false) { break }
        }
    }).detach();
}

/// `Undo`, in the message at the foot.
pub fn foot_action(id: impl Into<ElementId>, label: impl Into<SharedString>, p: &Palette) -> Stateful<Div> {
    let over = p.on_fill.opacity(0.14);
    let ring = BoxShadow { spread_radius: px(2.0), inset: true, ..BoxShadow::new(px(0.0), px(0.0), p.on_fill) };
    ringed(plate(id, label, p.on_fill).h(px(26.0)).px(px(8.0)).font_weight(FontWeight::SEMIBOLD), vec![ring]).hover(move |s| s.bg(over))
}

/// A question over the window, which waits for the answer: buttons at the right, the way out first. The
/// window's root is `relative` and hears Escape. Add a field or a list with `.child` before the buttons.
pub fn dialog(title: impl Into<SharedString>, note: impl Into<SharedString>, inside: Option<AnyElement>, buttons: impl IntoIterator<Item = Stateful<Div>>, p: &Palette) -> Div {
    let note = note.into();
    let title = title.into();
    let plate = panel(p).id("dialog").role(Role::Dialog).aria_label(title.clone()).w(px(380.0)).max_w(relative(0.94)).max_h(relative(0.94)).p(px(20.0))
        .line_height(px(18.0))
        .child(div().text_size(px(size::TITLE)).line_height(px(20.0)).font_weight(FontWeight::SEMIBOLD).child(title))
        .when(!note.is_empty(), |el| el.child(div().pt(px(6.0)).text_color(p.muted).child(note)))
        // It scrolls where the window is too low for all of it; the room at its sides is for the focus rings.
        .children(inside.map(|inside| div().id("dialog-inside").mt(px(12.0)).mx(px(-6.0)).px(px(6.0)).min_h_0().overflow_y_scroll().child(inside)))
        .child(div().flex().flex_none().justify_end().gap(px(size::GAP)).pt(px(18.0)).children(buttons));
    veil().child(plate)
}

/// What lies between a window and the dialog over it.
pub fn veil() -> Div {
    div().absolute().inset_0().flex().items_center().justify_center().bg(rgba(0x0f0e0c47)).occlude()
}

/// How many are unread, beside a name.
pub fn count(n: usize, p: &Palette) -> Div {
    div().flex_none().flex().items_center().justify_center().h(px(18.0)).min_w(px(18.0)).px(px(5.0)).rounded_full()
        .bg(p.accent).text_color(if p.dark { p.on_fill } else { white() }).text_size(px(11.0)).font_weight(FontWeight::SEMIBOLD)
        .child(if n > 99 { "99+".to_owned() } else { n.to_string() })
}

/// A key, beside the name of what it does.
pub fn key(name: &str, p: &Palette) -> Div {
    div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(keys(name))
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
