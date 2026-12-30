//! Shared chrome for the desktop applications. GPUI Kit's root supplies
//! the outer frame, including resize handles at every exposed edge and corner.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::controls::{icon, moved, pressed, tip};
use crate::{theme::{Palette, size}, wm};

pub const HEIGHT: f32 = 40.;
const BUTTON_WIDTH: f32 = 40.;

fn desktop_session() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("VARCO_SESSION").is_some()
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
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}

pub fn visible(window: &Window) -> bool {
    desktop_session() || matches!(window.window_decorations(), Decorations::Client { .. })
}

/// The content (including title bar) inside GPUI Kit's shadow and one-pixel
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

fn captions(window: &Window, p: &Palette, close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    let restore = window.is_maximized() || window.is_fullscreen();
    let (glyph, label) = if restore { ("copy", "Restore") } else { ("square", "Maximize") };
    let button = |id: &'static str, name: &str, label, area, glyph_size| {
        let (bg, fg) = if area == WindowControlArea::Close {
            (hsla(0.99, 0.72, 0.5, 1.), white())
        } else {
            (p.pressed, p.text)
        };
        // The whole height answers, up to the corner of the screen. What lights up is smaller.
        div().id(id).group(id).flex().items_center().justify_center()
            .w(px(BUTTON_WIDTH)).h_full().occlude().window_control_area(area).tooltip(tip(label))
            .child(div().flex().items_center().justify_center().w(px(32.)).h(px(28.)).rounded(px(size::RADIUS))
                .group_hover(id, move |el| el.bg(bg))
                .child(icon(name, glyph_size, p.muted).group_hover(id, move |el| el.text_color(fg))))
    };
    div().flex().flex_none().h_full().pl(px(4.))
        .child(button("window-min", "minus", "Minimize", WindowControlArea::Min, 15.)
            .on_click(|_, window, _| if !wm::minimize() { window.minimize_window(); }))
        .child(button("window-max", glyph, label, WindowControlArea::Max, 12.)
            .on_click(|_, window, _| toggle_maximized(window)))
        .child(button("window-close", "x", "Close", WindowControlArea::Close, 16.)
            .on_click(close))
}

/// `title` says what is open: `notes.txt - Notepad`. Give the same to `Window::set_window_title`,
/// for the panel. Keep tools outside the drag target so clicks never move the window.
pub fn bar(
    window: &mut Window, cx: &mut App, p: &Palette, glyph: &str,
    title: impl Into<SharedString>, tools: Option<AnyElement>,
) -> Div {
    bar_with_close(window, cx, p, glyph, title, tools, |_, w, _| w.remove_window())
}

/// Editors may need to flush a draft or ask about unsaved changes.
pub fn bar_with_close(
    window: &mut Window, cx: &mut App, p: &Palette, glyph: &str,
    title: impl Into<SharedString>, tools: Option<AnyElement>,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let pending = window.use_state(cx, |_, _| false);
    let drag = div().id("title-drag").flex_1().min_w_0().flex().items_center()
        .h_full().gap(px(9.)).pl(px(14.)).window_control_area(WindowControlArea::Drag)
        // Wait for motion before handing the gesture to the compositor, so
        // a stationary first click can still turn into a double-click.
        .on_mouse_down(MouseButton::Left, window.listener_for(&pending, |pending, event: &MouseDownEvent, window, _| {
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
        .on_mouse_down(MouseButton::Right, |event, window, _| window.show_window_menu(event.position))
        .child(icon(glyph, 17., p.accent))
        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(title.into()));
    div().flex().items_center().flex_none().h(px(HEIGHT)).w_full()
        .bg(p.bar).border_b_1().border_color(p.line)
        .font_family(crate::assets::FONT).text_color(p.text).text_size(px(13.))
        .child(drag).children(tools)
        .when(visible(window), |bar| bar.child(captions(window, p, close)))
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

/// Sway may negotiate server decorations even for a borderless window.
/// Supply resize targets just inside that window. Client-decorated windows
/// already have them in GPUI Kit's frame. Every window also gets [`pointer_watch`] here.
pub fn resize_handles(window: &Window) -> Vec<Stateful<Div>> {
    if !desktop_session() || !matches!(window.window_decorations(), Decorations::Server)
        || window.is_fullscreen() || window.is_maximized()
    {
        return vec![pointer_watch()];
    }
    let handle = |edge: ResizeEdge, cursor| {
        div().id(("resize", edge as usize)).absolute().occlude().cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, _| window.start_window_resize(edge))
    };
    let side = px(4.);
    let corner = px(10.);
    let (vertical, horizontal) = (CursorStyle::ResizeUpDown, CursorStyle::ResizeLeftRight);
    let (down, up) = (CursorStyle::ResizeUpLeftDownRight, CursorStyle::ResizeUpRightDownLeft);
    vec![
        pointer_watch(),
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
