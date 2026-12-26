//! The strip of tabs, that is also the window's title bar.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::shell::{Panel, Place, Shell, Tab};
use crate::theme::Palette;
use crate::ui::{icon, site_icon, small, spinner, tip};
use crate::address;

const HEIGHT: f32 = 42.0;
const TAB_MOST: f32 = 224.0;
const TAB_LEAST: f32 = 72.0;
/// The least of the one on screen, that always has its name and its button.
const TAB_SHOWN: f32 = 132.0;
const PINNED: f32 = 42.0;

/// A tab on its way to another place.
#[derive(Clone)]
struct Dragged {
    id: u64,
    title: SharedString,
    palette: Palette,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .flex()
            .items_center()
            .h(px(32.0))
            .max_w(px(TAB_MOST))
            .px(px(12.0))
            .rounded(px(9.0))
            .bg(p.tab.opacity(0.94))
            .text_color(p.text)
            .text_size(px(12.5))
            .font_family(crate::assets::FONT)
            .child(div().truncate().child(self.title.clone()))
    }
}

impl Shell {
    pub fn render_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let mac = cfg!(target_os = "macos") && !window.is_fullscreen();
        let own_buttons = matches!(window.window_decorations(), Decorations::Client { .. }) || cfg!(windows);
        let now = (self.tab().id, self.tabs.len(), window.viewport_size().width);
        if self.strip_at != now {
            self.strip_at = now;
            // Once the tabs have their new places.
            cx.on_next_frame(window, |this, _, cx| {
                this.strip.scroll_to_item(this.active);
                cx.notify();
            });
        }
        let tabs: Vec<AnyElement> = (0..self.tabs.len()).map(|at| self.render_tab(at, cx)).collect();
        // Everything but the tabs moves the window.
        let drag = div().id("move").absolute().inset_0().window_control_area(WindowControlArea::Drag);
        let drag = if cfg!(windows) {
            drag
        } else {
            drag.on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count < 2 {
                    window.start_window_move();
                } else if cfg!(target_os = "macos") {
                    window.titlebar_double_click();
                } else {
                    window.zoom_window();
                }
            })
            .on_mouse_down(MouseButton::Right, |event, window, _| window.show_window_menu(event.position))
        };
        div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .h(px(HEIGHT))
            .pl(px(if mac { 78.0 } else { 8.0 }))
            .child(drag)
            .when(self.private, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.0))
                        .mr(px(8.0))
                        .px(px(10.0))
                        .h(px(26.0))
                        .rounded(px(13.0))
                        .bg(p.wash)
                        .text_color(p.accent)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(icon("eye-off", 14.0, p.accent))
                        .child("Private"),
                )
            })
            .child(
                div()
                    .id("tabs")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .min_w_0()
                    .overflow_x_scroll()
                    .track_scroll(&self.strip)
                    .children(tabs),
            )
            .child(
                small("new-tab", "plus", "New tab", &p)
                    .size(px(28.0))
                    .ml(px(4.0))
                    .occlude()
                    .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
            )
            .child(div().flex_1().min_w(px(40.0)))
            .when(own_buttons, |el| el.child(captions(window, &p)))
    }

    fn render_tab(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let tab = &self.tabs[at];
        let (id, on_screen, pinned) = (tab.id, at == self.active, tab.pinned);
        let page = tab.page().map(|page| page.read(cx));
        let loading = page.is_some_and(|page| page.is_loading() && page.was_seen());
        let (audible, muted) = page.map_or((false, false), |page| (page.is_audible(), page.is_muted()));
        let title: SharedString = tab.shown_title().into();
        let face = self.tab_face(tab, loading);
        let hover = p.hover;
        let name = SharedString::from(format!("tab-{id}"));
        let dragged = Dragged { id, title: title.clone(), palette: p };
        div()
            .id(("tab", id as usize))
            .group(name.clone())
            .relative()
            .flex()
            .items_center()
            .h(px(32.0))
            .rounded(px(9.0))
            .occlude()
            .map(|el| if pinned { el.flex_none().w(px(PINNED)).justify_center() } else { el.w(px(TAB_MOST)).min_w(px(if on_screen { TAB_SHOWN } else { TAB_LEAST })).pl(px(10.0)).pr(px(5.0)).gap(px(8.0)) })
            .map(|el| {
                if on_screen {
                    let shade = BoxShadow { color: hsla(0.0, 0.0, 0.0, if p.dark { 0.25 } else { 0.10 }), offset: point(px(0.0), px(1.0)), blur_radius: px(3.0), spread_radius: px(0.0), inset: false };
                    el.bg(p.tab).shadow(vec![shade])
                } else {
                    el.hover(move |s| s.bg(hover))
                }
            })
            // A hairline between two tabs neither of which is on screen.
            .when(at > 0 && !on_screen && at != self.active + 1, |el| {
                el.child(div().absolute().left(px(-2.5)).top(px(9.0)).w(px(1.0)).h(px(14.0)).bg(p.line))
            })
            .child(face)
            .when(!pinned, |el| {
                el.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(if on_screen { p.text } else { p.muted })
                        .child(title.clone()),
                )
                .when(audible || muted, |el| {
                    el.child(small("sound", if muted { "volume-x" } else { "volume-2" }, if muted { "Unmute" } else { "Mute" }, &p).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.mute(id, cx);
                        },
                    )))
                })
                .child(
                    small("close", "x", "Close tab", &p)
                        .size(px(22.0))
                        // Over the end of the title, which has all the room until the pointer comes.
                        .when(!on_screen, |el| el.absolute().right(px(5.0)).bg(p.bar).invisible().group_hover(name, |s| s.visible()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close(id, window, cx);
                        })),
                )
            })
            // Shown on the press, as it feels quicker than on the release.
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.show_id(id, window, cx)))
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.is_middle_click() {
                    this.close(id, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.panel = Some(Panel::Tab { id, at: event.position });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<Dragged>, window, cx| {
                // It takes this one's place once past its middle, on the way it goes.
                let from = event.drag(cx).id;
                let (x, bounds) = (event.event.position.x, event.bounds);
                let Some((from_at, to)) = this.tabs.iter().position(|t| t.id == from).zip(this.tabs.iter().position(|t| t.id == id)) else { return };
                let over = x >= bounds.left() && x <= bounds.right();
                if over && ((from_at < to && x > bounds.center().x) || (from_at > to && x < bounds.center().x)) {
                    this.move_tab(from, to, window, cx);
                }
            }))
            .into_any_element()
    }

    fn tab_face(&self, tab: &Tab, loading: bool) -> AnyElement {
        let p = &self.palette;
        if loading {
            return spinner(("loading", tab.id as usize), 16.0, p.accent).into_any_element();
        }
        match &tab.place {
            Place::Start => svg().path("own/mark.svg").flex_none().size(px(16.0)).text_color(p.accent).into_any_element(),
            Place::Own(own) => icon(own.icon(), 16.0, p.muted).into_any_element(),
            Place::Web(_) => site_icon(tab.icon.clone(), &address::host(&tab.url), 16.0, p),
        }
    }

    pub fn mute(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(page) = self.tabs.iter().find(|tab| tab.id == id).and_then(Tab::page).cloned() {
            page.update(cx, |page, cx| {
                let on = !page.is_muted();
                page.set_muted(on, cx);
            });
        }
    }
}

/// Minimise, maximise, close, where the system does not draw them.
fn captions(window: &Window, p: &Palette) -> impl IntoElement {
    let corner = crate::frame::corners(window).top_right;
    let max = if window.is_maximized() { "copy" } else { "square" };
    let button = |id: &'static str, name: &'static str, label: &'static str, area, size: f32| {
        let (over, ink) = if id == "window-close" { (hsla(0.99, 0.72, 0.5, 1.0), white()) } else { (p.pressed, p.text) };
        div()
            .id(id)
            .group(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(40.0))
            .h(px(HEIGHT))
            .occlude()
            .window_control_area(area)
            .when(id == "window-close", |el| el.rounded_tr(corner))
            .hover(move |s| s.bg(over))
            .tooltip(tip(label))
            .child(icon(name, size, p.muted).group_hover(id, move |s| s.text_color(ink)))
    };
    div()
        .flex()
        .flex_none()
        .child(button("window-min", "minus", "Minimize", WindowControlArea::Min, 15.0).on_click(|_, window, _| window.minimize_window()))
        .child(button("window-max", max, if window.is_maximized() { "Restore" } else { "Maximize" }, WindowControlArea::Max, 12.0).on_click(|_, window, _| window.zoom_window()))
        .child(button("window-close", "x", "Close", WindowControlArea::Close, 16.0).on_click(|_, window, _| window.remove_window()))
}
