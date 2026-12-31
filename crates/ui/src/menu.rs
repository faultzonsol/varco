//! A menu over the window: from a button, `…`, or the right click. [`show`] opens it and nothing else is
//! needed: [`frame`](crate::titlebar::frame), which every window draws last, draws it.
//!
//! The focus stays where it was: a field keeps its text and its caret. The keys go to the menu while it is
//! open, but a window that reads them itself with `capture_key_down` hears them too: there, begin with
//! `if menu::is_open(window, cx) { return }`.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::controls::{icon, key, panel, rule};
use crate::theme::{Palette, size};

type Act = Rc<dyn Fn(&mut Window, &mut App)>;
type Tail = Rc<dyn Fn(&Palette, &App) -> AnyElement>;

/// A line of a menu. `None` among the rows is a thin line between two groups.
pub struct Row {
    glyph: SharedString,
    label: SharedString,
    key: SharedString,
    danger: bool,
    off: bool,
    act: Act,
    tail: Option<Tail>,
}

/// `glyph` and `key` may be empty.
pub fn row(glyph: impl Into<SharedString>, label: impl Into<SharedString>, key: impl Into<SharedString>, act: impl Fn(&mut Window, &mut App) + 'static) -> Row {
    Row { glyph: glyph.into(), label: label.into(), key: key.into(), danger: false, off: false, act: Rc::new(act), tail: None }
}

impl Row {
    /// What can't be undone.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// In sight, but not possible now.
    pub fn off(mut self, off: bool) -> Self {
        self.off = off;
        self
    }

    /// A line with controls of its own at the right, such as a quantity: the menu stays open while they are
    /// used, and the arrows pass over it. They call `window.refresh()` to be drawn with the new value.
    pub fn with(mut self, tail: impl Fn(&Palette, &App) -> AnyElement + 'static) -> Self {
        self.tail = Some(Rc::new(tail));
        self
    }

    /// One of several, or something that is on or off: a tick in place of the icon.
    pub fn checked(mut self, on: bool) -> Self {
        self.glyph = if on { "check" } else { "" }.into();
        self
    }
}

struct Menu {
    rows: Vec<Option<Row>>,
    at: Point<Pixels>,
    corner: Anchor,
    least: Pixels,
    chosen: Option<usize>,
    /// The control that opened it.
    from: Option<ElementId>,
    scroll: ScrollHandle,
    _keys: Subscription,
}

/// The menu open in each window.
#[derive(Default)]
struct Open(Vec<(WindowId, Entity<Menu>)>);

impl Global for Open {}

/// Opens a menu at `at`, a place in the window: the pointer's, for a right click.
pub fn show(rows: Vec<Option<Row>>, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    open(rows, at, Anchor::TopLeft, px(200.0), window, cx);
}

/// Opens a menu under the control that is at `place`, from its left or its right edge, whichever keeps it inside.
pub fn under(place: Bounds<Pixels>, rows: Vec<Option<Row>>, window: &mut Window, cx: &mut App) {
    let right = place.center().x > window.viewport_size().width * 0.5;
    let at = point(if right { place.right() } else { place.left() }, place.bottom() + px(4.0));
    open(rows, at, if right { Anchor::TopRight } else { Anchor::TopLeft }, place.size.width.clamp(px(120.0), px(240.0)), window, cx);
}

/// Makes a press of `el` open a menu under it. For the `…` of a bar:
/// `menu::opens(opener("more", "ellipsis", "More", menu::opened("more", window, cx), &p), rows)`.
pub fn opens(el: Stateful<Div>, rows: impl Fn(&mut Window, &mut App) -> Vec<Option<Row>> + 'static) -> Stateful<Div> {
    let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let seen = place.clone();
    let mut el = el.relative();
    let id = el.interactivity().element_id.clone();
    el.child(canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {}).absolute().inset_0())
        .on_click(move |_, window, cx| {
            let rows = rows(window, cx);
            under(place.get(), rows, window, cx);
            if let Some(menu) = current(window, cx) { menu.update(cx, |menu, _| menu.from = id.clone()) }
        })
}

fn open(rows: Vec<Option<Row>>, at: Point<Pixels>, corner: Anchor, least: Pixels, window: &mut Window, cx: &mut App) {
    if rows.iter().flatten().next().is_none() { return }
    close(window, cx);
    let id = window.window_handle().window_id();
    let keys = cx.intercept_keystrokes(move |event, window, cx| {
        if window.window_handle().window_id() != id { return }
        let Some(menu) = current(window, cx) else { return };
        cx.stop_propagation();
        pressed(&menu, &event.keystroke, window, cx);
    });
    // From the keyboard the first line is ready to be chosen.
    let chosen = window.last_input_was_keyboard().then(|| step(&rows, None, true)).flatten();
    let menu = cx.new(|_| Menu { rows, at, corner, least, chosen, from: None, scroll: ScrollHandle::new(), _keys: keys });
    cx.default_global::<Open>().0.push((id, menu));
    window.refresh();
}

fn current(window: &Window, cx: &App) -> Option<Entity<Menu>> {
    let id = window.window_handle().window_id();
    cx.try_global::<Open>()?.0.iter().find(|(window, _)| *window == id).map(|(_, menu)| menu.clone())
}

pub fn is_open(window: &Window, cx: &App) -> bool {
    current(window, cx).is_some()
}

/// Whether the menu that is open is the one of the control `id`, which stays lit: see [`opens`].
pub fn opened(id: impl Into<ElementId>, window: &Window, cx: &App) -> bool {
    current(window, cx).is_some_and(|menu| menu.read(cx).from == Some(id.into()))
}

pub fn close(window: &mut Window, cx: &mut App) {
    if !is_open(window, cx) { return }
    let id = window.window_handle().window_id();
    cx.default_global::<Open>().0.retain(|(window, _)| *window != id);
    window.refresh();
}

/// The next line that can be chosen, around the ends.
fn step(rows: &[Option<Row>], from: Option<usize>, down: bool) -> Option<usize> {
    let n = rows.len();
    let first = match (from, down) {
        (Some(at), true) => at + 1,
        (Some(at), false) => at + n - 1,
        (None, true) => 0,
        (None, false) => n - 1,
    };
    (0..n).map(|i| (if down { first + i } else { first + n - i }) % n).find(|i| rows[*i].as_ref().is_some_and(|row| !row.off && row.tail.is_none()))
}

fn pressed(menu: &Entity<Menu>, stroke: &Keystroke, window: &mut Window, cx: &mut App) {
    let (chosen, act) = {
        let menu = menu.read(cx);
        let chosen = match stroke.key.as_str() {
            "down" | "tab" if !stroke.modifiers.shift => step(&menu.rows, menu.chosen, true),
            "up" | "tab" => step(&menu.rows, menu.chosen, false),
            "home" => step(&menu.rows, None, true),
            "end" => step(&menu.rows, None, false),
            // A letter goes to the next line that begins with it.
            letter if letter.chars().count() == 1 && !stroke.modifiers.modified() => {
                let n = menu.rows.len();
                let first = menu.chosen.map_or(0, |at| at + 1);
                (0..n).map(|i| (first + i) % n)
                    .find(|i| menu.rows[*i].as_ref().is_some_and(|row| !row.off && row.tail.is_none() && row.label.to_lowercase().starts_with(letter)))
                    .or(menu.chosen)
            }
            _ => menu.chosen,
        };
        let enter = matches!(stroke.key.as_str(), "enter" | "space");
        (chosen, chosen.filter(|_| enter).and_then(|i| menu.rows[i].as_ref()).map(|row| row.act.clone()))
    };
    // Once the key is over: the window hears it too, after this, and must still find the menu open.
    if act.is_some() || stroke.key == "escape" {
        return window.defer(cx, move |window, cx| {
            close(window, cx);
            if let Some(act) = act { act(window, cx) }
        });
    }
    menu.update(cx, |menu, cx| {
        menu.chosen = chosen;
        if let Some(i) = chosen { menu.scroll.scroll_to_item(i) }
        cx.notify();
    });
    window.refresh();
}

/// Once the menu is gone and the press is over.
fn run(act: Act, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| act(window, cx));
}

/// The menu open in this window, over everything else in it.
pub fn layer(window: &Window, cx: &App, p: &Palette) -> Option<AnyElement> {
    let open = current(window, cx)?;
    let menu = open.read(cx);
    let glyphs = menu.rows.iter().flatten().any(|row| !row.glyph.is_empty());
    let choose = |chosen: Option<usize>| {
        let open = open.clone();
        move |window: &mut Window, cx: &mut App| if open.read(cx).chosen != chosen {
            open.update(cx, |menu, _| menu.chosen = chosen);
            window.refresh();
        }
    };
    let rows = menu.rows.iter().enumerate().map(|(i, row)| {
        let Some(row) = row else { return rule(p).into_any_element() };
        let (chosen, act, choose) = (menu.chosen == Some(i), row.act.clone(), choose(Some(i)));
        let ink = if row.danger { p.danger } else if row.off { p.muted.opacity(0.6) } else { p.text };
        let mark = if row.glyph.is_empty() {
            div().flex_none().size(px(16.0)).into_any_element()
        } else {
            icon(&row.glyph, 16.0, if row.danger || row.off { ink } else { p.muted }).into_any_element()
        };
        div()
            .id(("line", i))
            .role(Role::MenuItem)
            .aria_label(row.label.clone())
            .aria_selected(chosen)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .h(px(size::CONTROL))
            .px(px(10.0))
            .rounded(px(size::RADIUS))
            .text_color(ink)
            .when(chosen, |el| el.bg(p.selected))
            .when(glyphs, |el| el.child(mark))
            .child(div().flex_1().min_w_0().truncate().child(row.label.clone()))
            .when(!row.key.is_empty(), |el| el.child(key(&row.key, p).pl(px(20.0))))
            .children(row.tail.as_ref().map(|tail| tail(p, cx)))
            .when(!row.off && row.tail.is_none(), |el| el
                .on_mouse_move(move |_, window, cx| choose(window, cx))
                .on_click(move |_, window, cx| {
                    close(window, cx);
                    run(act.clone(), window, cx);
                }))
            .into_any_element()
    }).collect::<Vec<_>>();
    let none = choose(None);
    let plate = panel(p).id("menu").role(Role::Menu).min_w(menu.least).max_w(px(420.0)).max_h(window.viewport_size().height - px(16.0)).p(px(5.0))
        .overflow_y_scroll().track_scroll(&menu.scroll).font_family(crate::assets::FONT)
        .on_hover(move |over, window, cx| if !over { none(window, cx) })
        .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
        .children(rows);
    // A press outside closes the menu and does nothing else: on the button that opened it, it is how it closes.
    let around = div().id("menu-around").absolute().inset_0().occlude()
        .on_any_mouse_down(|_, window, cx| {
            cx.stop_propagation();
            close(window, cx);
        })
        .child(anchored().position(menu.at).anchor(menu.corner).snap_to_window_with_margin(px(8.0)).child(plate));
    Some(deferred(around).with_priority(3).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::{Row, row, step};
    use gpui_kit::{Empty, IntoElement};

    #[test]
    fn the_keys_pass_over_lines_and_what_is_off() {
        let line = |name: &'static str| row("", name, "", |_, _| {});
        let rows: Vec<Option<Row>> = vec![Some(line("Open").off(true)), Some(line("Copy")), None, Some(line("Zoom").with(|_, _| Empty.into_any_element())), Some(line("Delete"))];
        assert_eq!(step(&rows, None, true), Some(1));
        assert_eq!(step(&rows, Some(1), true), Some(4));
        assert_eq!(step(&rows, Some(4), true), Some(1));
        assert_eq!(step(&rows, Some(1), false), Some(4));
        assert_eq!(step(&rows, None, false), Some(4));
        assert_eq!(step(&[None], None, true), None);
    }
}
