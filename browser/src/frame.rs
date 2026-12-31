//! What is around the window and over all of it. On Linux, where the system draws no edge: round corners,
//! a shadow, and the strips one takes to resize it. Everywhere: the menu that is open.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::shell::Shell;

const RADIUS: f32 = crate::theme::size::FLOAT;
/// The room around the window for its shadow.
const SHADOW: f32 = 24.0;

pub struct Frame {
    pub shell: Entity<Shell>,
}

/// The sides that touch nothing: `None` when the window has no edge of its own.
fn free(window: &Window) -> Option<Tiling> {
    if !cfg!(target_os = "linux") || window.is_fullscreen() || window.is_maximized() {
        return None;
    }
    match window.window_decorations() {
        Decorations::Client { tiling } => Some(Tiling { top: !tiling.top, left: !tiling.left, right: !tiling.right, bottom: !tiling.bottom }),
        Decorations::Server => None,
    }
}

/// How round the window's corners are now.
pub fn corners(window: &Window) -> Corners<Pixels> {
    let corner = |round: bool| px(if round { RADIUS } else { 0.0 });
    free(window).map_or(Corners::default(), |free| Corners {
        top_left: corner(free.top && free.left),
        top_right: corner(free.top && free.right),
        bottom_left: corner(free.bottom && free.left),
        bottom_right: corner(free.bottom && free.right),
    })
}

/// Where the window is in its surface, without the room for the shadow.
pub fn place(window: &Window) -> Bounds<Pixels> {
    let whole = Bounds::new(Point::default(), window.viewport_size());
    let Some(free) = free(window) else { return whole };
    let room = |side: bool| px(if side { SHADOW } else { 0.0 });
    let (from, to) = (point(room(free.left), room(free.top)), point(room(free.right), room(free.bottom)));
    Bounds::from_corners(from, whole.bottom_right() - to)
}

pub fn round<E: Styled>(el: E, corners: Corners<Pixels>) -> E {
    el.rounded_tl(corners.top_left).rounded_tr(corners.top_right).rounded_bl(corners.bottom_left).rounded_br(corners.bottom_right)
}

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // What the kit's own root does for its fields.
        window.set_rem_size(px(14.0));
        if matches!(window.window_decorations(), Decorations::Client { .. }) {
            window.set_client_inset(px(SHADOW));
        }
        let Some(free) = free(window) else {
            let p = self.shell.read(cx).palette;
            return div().relative().size_full().child(self.shell.clone()).children(varco_ui::titlebar::frame(window, cx, &p));
        };
        let (corners, p) = (corners(window), self.shell.read(cx).palette);
        let whole = free.top && free.left && free.right && free.bottom;
        let strength = if window.is_window_active() { 1.0 } else { 0.6 };
        let layer = |y: f32, blur: f32, a: f32| BoxShadow {
            color: hsla(0.0, 0.0, 0.0, a * strength),
            offset: point(px(0.0), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
            inset: false,
        };
        div()
            .size_full()
            .when(free.top, |el| el.pt(px(SHADOW)))
            .when(free.bottom, |el| el.pb(px(SHADOW)))
            .when(free.left, |el| el.pl(px(SHADOW)))
            .when(free.right, |el| el.pr(px(SHADOW)))
            .child(
                round(div(), corners)
                    .relative()
                    .size_full()
                    .when(whole, |el| el.shadow(vec![layer(4.0, 14.0, 0.28), layer(0.0, 2.0, 0.22)]))
                    .child(self.shell.clone())
                    .child(
                        round(div(), corners)
                            .absolute()
                            .inset_0()
                            .border_color(p.edge)
                            .when(free.top, |el| el.border_t_1())
                            .when(free.bottom, |el| el.border_b_1())
                            .when(free.left, |el| el.border_l_1())
                            .when(free.right, |el| el.border_r_1()),
                    )
                    .children(strips(free))
                    .child(varco_ui::titlebar::pointer_watch())
                    .children(varco_ui::menu::layer(window, cx, &p)),
            )
    }
}

/// Where the pointer resizes the window: a little of each side, more outside than in.
fn strips(free: Tiling) -> Vec<AnyElement> {
    const OUT: f32 = -6.0;
    const WIDE: f32 = 9.0;
    const CORNER: f32 = 16.0;
    let strip = |edge: ResizeEdge, cursor: CursorStyle| {
        div()
            .id(("edge", edge as usize))
            .absolute()
            .occlude()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, _| window.start_window_resize(edge))
    };
    let (vertical, horizontal) = (CursorStyle::ResizeUpDown, CursorStyle::ResizeLeftRight);
    let (down, up) = (CursorStyle::ResizeUpLeftDownRight, CursorStyle::ResizeUpRightDownLeft);
    let (out, wide, corner) = (px(OUT), px(WIDE), px(CORNER));
    let mut strips = Vec::new();
    if free.top {
        strips.push(strip(ResizeEdge::Top, vertical).top(out).left_0().right_0().h(wide).into_any_element());
    }
    if free.bottom {
        strips.push(strip(ResizeEdge::Bottom, vertical).bottom(out).left_0().right_0().h(wide).into_any_element());
    }
    if free.left {
        strips.push(strip(ResizeEdge::Left, horizontal).left(out).top_0().bottom_0().w(wide).into_any_element());
    }
    if free.right {
        strips.push(strip(ResizeEdge::Right, horizontal).right(out).top_0().bottom_0().w(wide).into_any_element());
    }
    // Over the sides.
    let corners = [
        (free.top && free.left, ResizeEdge::TopLeft, down),
        (free.top && free.right, ResizeEdge::TopRight, up),
        (free.bottom && free.left, ResizeEdge::BottomLeft, up),
        (free.bottom && free.right, ResizeEdge::BottomRight, down),
    ];
    for (there, edge, cursor) in corners {
        if there {
            let el = strip(edge, cursor).size(corner);
            let el = if matches!(edge, ResizeEdge::TopLeft | ResizeEdge::TopRight) { el.top(out) } else { el.bottom(out) };
            let el = if matches!(edge, ResizeEdge::TopLeft | ResizeEdge::BottomLeft) { el.left(out) } else { el.right(out) };
            strips.push(el.into_any_element());
        }
    }
    strips
}
