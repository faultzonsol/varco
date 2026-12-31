//! The top and the edge of every window: one bar with its title and its tools, and what is drawn over all
//! the rest. Outside the Varco session GPUI Kit's root supplies the outer frame, with resize handles at
//! every exposed edge and corner.
use std::cell::Cell;
use std::path::PathBuf;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use gpui_kit::component::input::InputState;

use crate::controls::{field, icon, moved, pressed, small, tip};
use crate::{menu, theme::{Palette, size}, wm};

pub const HEIGHT: f32 = size::BAR;

/// Whether this is the Varco session, with its panel and its apps.
pub fn desktop_session() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("VARCO_SESSION").is_some()
}

/// Who draws the frame of a window. In the Varco session the compositor does: it rounds the corners of
/// the whole window, which GPUI can't, and gives the shadow. Elsewhere the window does.
pub fn decorations() -> WindowDecorations {
    if desktop_session() { WindowDecorations::Server } else { WindowDecorations::Client }
}

pub fn options(title: &'static str) -> WindowOptions {
    if !desktop_session() {
        return WindowOptions::default();
    }
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        app_owns_titlebar_drag: true,
        window_decorations: Some(decorations()),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}

thread_local! {
    /// How large the person left the last window that was drawn.
    static LEFT: Cell<Option<Size<Pixels>>> = const { Cell::new(None) };
}

/// For `window_bounds`: as large as the last window of `app` was left, `first` when there was none, never
/// more than the screen. The size is kept when the program ends.
pub fn sized(app: &'static str, first: Size<Pixels>, cx: &mut App) -> Option<WindowBounds> {
    let file = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".local/state")))
        .map(|dir| dir.join("varco/windows").join(app));
    let left = file.as_ref().and_then(|file| {
        let text = std::fs::read_to_string(file).ok()?;
        let (w, h) = text.trim().split_once('x')?;
        let side = |v: &str| v.parse::<u16>().ok().filter(|v| *v >= 200).map(|v| px(f32::from(v)));
        Some(size(side(w)?, side(h)?))
    });
    cx.on_app_quit(move |_| {
        if let (Some(file), Some(left)) = (&file, LEFT.get()) {
            let _ = file.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(file, format!("{}x{}", f32::from(left.width) as u16, f32::from(left.height) as u16));
        }
        std::future::ready(())
    }).detach();
    let mut wanted = left.unwrap_or(first);
    if let Some(screen) = cx.primary_display().map(|d| d.bounds().size).filter(|s| s.width > px(400.) && s.height > px(400.)) {
        // Less the panel, and a margin of 32.
        wanted = size(wanted.width.min(screen.width - px(32.)), wanted.height.min(screen.height - px(HEIGHT + 32.)));
    }
    Some(WindowBounds::Windowed(Bounds::centered(None, wanted, cx)))
}

/// On half of the screen, where the compositor put it: a place, not a size the person gave the window.
fn halved(window: &Window, size: Size<Pixels>, cx: &App) -> bool {
    desktop_session() && window.display(cx).is_some_and(|display| {
        // Beside the panel, with 8 around each half.
        let screen = display.bounds().size;
        (size.width - (screen.width - px(24.)) / 2.).abs() <= px(1.) && size.height >= screen.height - px(HEIGHT + 17.)
    })
}

/// Whether the window draws its own buttons.
pub fn visible(window: &Window) -> bool {
    desktop_session() || cfg!(windows) || matches!(window.window_decorations(), Decorations::Client { .. })
}

/// The content (including the bar) inside GPUI Kit's shadow and one-pixel
/// border. Pointer coordinates and viewport size include both on Linux.
pub fn content_bounds(window: &Window) -> Bounds<Pixels> {
    let mut inset = component::window_paddings(window);
    if let Decorations::Client { tiling } = window.window_decorations() {
        if !tiling.left { inset.left += px(1.); }
        if !tiling.right { inset.right += px(1.); }
        if !tiling.top { inset.top += px(1.); }
        if !tiling.bottom { inset.bottom += px(1.); }
    }
    let viewport = window.viewport_size();
    Bounds::new(
        point(inset.left, inset.top),
        size(viewport.width - inset.left - inset.right, viewport.height - inset.top - inset.bottom),
    )
}

fn toggle_maximized(window: &mut Window) {
    if !wm::maximize() { window.zoom_window(); }
}

/// What can be done with the window itself. Outside the Varco session the desktop has its own.
fn window_menu(at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    if !wm::places() { return window.show_window_menu(at) }
    let whole = window.is_maximized() || window.is_fullscreen();
    let full = window.is_fullscreen();
    menu::show(vec![
        Some(menu::row("panel-left", "Left half", "Super+Left", |_, _| wm::half(false))),
        Some(menu::row("panel-right", "Right half", "Super+Right", |_, _| wm::half(true))),
        Some(menu::row(if whole { "copy" } else { "square" }, if whole { "Restore" } else { "Maximize" }, "Super+Up", move |window, _| {
            if full { window.toggle_fullscreen() } else { toggle_maximized(window) }
        })),
        Some(menu::row("maximize", "Full screen", "Super+Shift+F", |window, _| window.toggle_fullscreen()).off(full)),
        None,
        Some(menu::row("minus", "Minimize", "Super+Down", |window, _| if !wm::minimize() { window.minimize_window() })),
        Some(menu::row("x", "Close", "Alt+F4", |_, _| wm::close())),
    ], at, window, cx);
}

/// Minimize, maximize and close, at the right end of the bar that reaches the corner. `None` where the
/// desktop draws them. `close` lets an editor ask about what is not saved.
pub fn captions(window: &Window, p: &Palette, close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Option<Div> {
    if !visible(window) { return None }
    let restore = window.is_maximized() || window.is_fullscreen();
    let (glyph, label) = if restore { ("copy", "Restore") } else { ("square", "Maximize") };
    Some(div().flex().flex_none().h_full().ml(px(4.)).mr(px(-8.))
        .child(caption("window-min", "minus", "Minimize", WindowControlArea::Min, 14., window, p)
            .on_click(|_, window, _| if !wm::minimize() { window.minimize_window(); }))
        .child(caption("window-max", glyph, label, WindowControlArea::Max, 12., window, p)
            .on_mouse_down(MouseButton::Right, |event, window, cx| {
                cx.stop_propagation();
                window_menu(event.position, window, cx);
            })
            .on_click(|_, window, _| toggle_maximized(window)))
        .child(caption("window-close", "x", "Close", WindowControlArea::Close, 15., window, p)
            .on_click(close)))
}

/// Only the way out, for a window that asks something for another one.
pub fn closing(window: &Window, p: &Palette, close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Option<Div> {
    visible(window).then(|| div().flex().flex_none().h_full().ml(px(4.)).mr(px(-8.))
        .child(caption("window-close", "x", "Close", WindowControlArea::Close, 15., window, p).on_click(close)))
}

fn caption(id: &'static str, name: &str, label: &'static str, area: WindowControlArea, glyph_size: f32, window: &Window, p: &Palette) -> Stateful<Div> {
    let rest = if window.is_window_active() { p.muted } else { p.faint };
    let (bg, ink) = (p.selected, if area == WindowControlArea::Close { p.danger } else { p.text });
    // The whole height answers, and the last one up to the corner of the screen. What lights up is smaller.
    div().id(id).group(id).flex().items_center().justify_center()
        .w(px(32.)).h_full().occlude().window_control_area(area).tooltip(tip(label))
        .when(area == WindowControlArea::Close, |el| el.w(px(40.)).pr(px(8.)))
        .child(div().flex().items_center().justify_center().w(px(32.)).h(px(size::CONTROL)).rounded(px(size::RADIUS))
            .group_hover(id, move |el| el.bg(bg))
            .child(icon(name, glyph_size, rest).group_hover(id, move |el| el.text_color(ink))))
}

/// The one bar of a window, empty: put in it, in this order, what goes back and forward, the [`title`] or
/// the path, `div().flex_1()`, the search, one or two actions, `…`, and the [`captions`]. It moves the window
/// where there is no control. A window with two panes has one over each, with ids of their own, and the
/// captions in the last. It has no line under it: once the content below is [`scrolled`],
/// add `.border_color(p.line)`.
pub fn bar(id: &'static str, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let pending = window.use_keyed_state(id, cx, |_, _| false);
    div().id(id).flex().flex_none().items_center().gap(px(2.)).h(px(HEIGHT)).px(px(8.))
        .border_b_1().border_color(transparent_black())
        // Wait for motion before handing the gesture to the compositor, so
        // a stationary first click can still turn into a double-click.
        // A control has already kept the press for itself.
        .on_mouse_down(MouseButton::Left, window.listener_for(&pending, |pending, event: &MouseDownEvent, window, _| {
            if window.default_prevented() { return }
            *pending = event.click_count == 1;
            if event.click_count == 2 { toggle_maximized(window); }
        }))
        .on_mouse_up(MouseButton::Left, window.listener_for(&pending, |pending, _, _, _| *pending = false))
        .on_mouse_down_out(window.listener_for(&pending, |pending, _, _, _| *pending = false))
        .on_mouse_move(window.listener_for(&pending, |pending, event: &MouseMoveEvent, window, _| {
            if std::mem::take(pending) && event.pressed_button == Some(MouseButton::Left) {
                window.start_window_move();
            }
        }))
        .on_mouse_down(MouseButton::Right, |event, window, cx| {
            cx.stop_propagation();
            window_menu(event.position, window, cx);
        })
}

/// Whether something of what `scroll` moves is above its top. The offset alone also counts a turn of the wheel
/// where there was nowhere to go.
pub fn scrolled(scroll: &ScrollHandle) -> bool { scroll.offset().y < px(0.) && scroll.max_offset().y > px(0.) }

/// What is open, in the bar. The window's whole name, `notes.txt - Notepad`, goes to
/// `Window::set_window_title`, for the panel and the switcher.
pub fn title(text: impl Into<SharedString>, window: &Window, p: &Palette) -> Div {
    div().min_w_0().truncate().px(px(8.)).text_size(px(size::TEXT)).font_weight(FontWeight::SEMIBOLD)
        .text_color(if window.is_window_active() { p.text } else { p.muted }).child(text.into())
}

/// The search, in place of the title while it is open: the field, with what was found in it as "3 of 12",
/// and the way back, which Escape is too.
pub fn search(input: &Entity<InputState>, found: impl Into<SharedString>, window: &Window, cx: &App, p: &Palette, close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    let focused = input.focus_handle(cx).is_focused(window);
    div().flex().flex_1().min_w_0().items_center().gap(px(4.)).pr(px(4.))
        .child(field(input, Some("search"), focused, p).flex_1().min_w_0().max_w(px(440.))
            .child(div().flex_none().pr(px(10.)).text_size(px(size::SMALL)).text_color(p.muted).child(found.into())))
        .child(small("close-search", "x", "Close  Esc", p).on_click(close))
}

/// The whole bar of a window with a title and a few tools.
pub fn titled(
    window: &mut Window, cx: &mut App, p: &Palette, text: impl Into<SharedString>, tools: Option<AnyElement>,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    bar("bar", window, cx).child(title(text, window, p)).child(div().flex_1()).children(tools).children(captions(window, p, close))
}

/// Takes the light off what was under the pointer when it leaves the window: GPUI looks at that only
/// when the pointer moves, and what it left for another window stayed lit. And tells [`tip`] what the mouse does.
pub fn pointer_watch() -> Stateful<Div> {
    // The listener of an element answers only while the element is under the pointer: this is the window's.
    let listen = canvas(|_, _, _| (), |_, _, window, _| {
        window.on_mouse_event(|_: &MouseExitEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble { return }
            window.defer(cx, |window, cx| {
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: point(px(-1.), px(-1.)), ..Default::default() }), cx);
            });
        });
        window.on_mouse_event(|event: &MouseDownEvent, phase, _, _| if phase == DispatchPhase::Capture { pressed(event.position) });
        window.on_mouse_event(|event: &MouseMoveEvent, phase, _, _| if phase == DispatchPhase::Capture { moved(event.position) });
    });
    div().id("pointer-watch").absolute().child(listen)
}

/// What every window draws last, over the rest of its root, which is `relative`: the edges to pull and the
/// outline where the compositor draws the frame, the [menu](crate::menu) that is open, and [`pointer_watch`].
pub fn frame(window: &Window, cx: &App, p: &Palette) -> Vec<AnyElement> {
    if let WindowBounds::Windowed(bounds) = window.inner_window_bounds() && !halved(window, bounds.size, cx) { LEFT.set(Some(bounds.size)) }
    let mut over = vec![pointer_watch().into_any_element()];
    // In a frame of its own (`Client`) the window has the first two already.
    if desktop_session() && matches!(window.window_decorations(), Decorations::Server) && !window.is_fullscreen() && !window.is_maximized() {
        over.push(div().absolute().inset_0().rounded(px(wm::corner())).border_1().border_color(p.edge).into_any_element());
        over.extend(resize_handles().into_iter().map(IntoElement::into_any_element));
    }
    over.extend(menu::layer(window, cx, p));
    over
}

fn resize_handles() -> [Stateful<Div>; 8] {
    let handle = |edge: ResizeEdge, cursor| {
        div().id(("resize", edge as usize)).absolute().occlude().cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, _| window.start_window_resize(edge))
    };
    let side = px(4.);
    let corner = px(10.);
    let (vertical, horizontal) = (CursorStyle::ResizeUpDown, CursorStyle::ResizeLeftRight);
    let (down, up) = (CursorStyle::ResizeUpLeftDownRight, CursorStyle::ResizeUpRightDownLeft);
    [
        handle(ResizeEdge::Top, vertical).top_0().left_0().right_0().h(side),
        handle(ResizeEdge::Bottom, vertical).bottom_0().left_0().right_0().h(side),
        handle(ResizeEdge::Left, horizontal).left_0().top_0().bottom_0().w(side),
        handle(ResizeEdge::Right, horizontal).right_0().top_0().bottom_0().w(side),
        handle(ResizeEdge::TopLeft, down).top_0().left_0().size(corner),
        handle(ResizeEdge::TopRight, up).top_0().right_0().size(corner),
        handle(ResizeEdge::BottomLeft, up).bottom_0().left_0().size(corner),
        handle(ResizeEdge::BottomRight, down).bottom_0().right_0().size(corner),
    ]
}
