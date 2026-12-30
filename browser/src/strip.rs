//! The window's title bar and its horizontal or vertical tabs.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::shell::{Panel, Place, Shell, Tab};
use crate::store::{TabLayout, store};
use crate::theme::Palette;
use crate::ui::{icon, shadow, site_icon, small, spinner, tip};
use crate::address;

pub const TITLEBAR_HEIGHT: f32 = 42.0;
const CAPTION_WIDTH: f32 = 40.0;
const TAB_MOST: f32 = 224.0;
const TAB_LEAST: f32 = 72.0;
/// The least of the one on screen, that always has its name and its button.
const TAB_SHOWN: f32 = 132.0;
const PINNED: f32 = 42.0;
/// The compact sidebar.
const RAIL: f32 = 52.0;
const SIDE_LEAST: f32 = 160.0;
const SIDE_MOST: f32 = 400.0;

impl TabLayout {
    /// `wide`: how the person left the expanded one.
    pub fn sidebar_width(self, window_width: Pixels, wide: f32) -> Pixels {
        match self {
            Self::Compact => px(RAIL),
            Self::Expanded => px(wide.clamp(SIDE_LEAST, SIDE_MOST)).min(window_width * 0.30),
            Self::Horizontal => px(0.0),
        }
    }
}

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

/// The sidebar's edge, on its way.
pub struct Edge;

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Shell {
    pub fn reveal_active_tab(&mut self, layout: TabLayout, window: &mut Window, cx: &mut Context<Self>) {
        let now = (layout, self.tab().id, self.active, self.tabs.len(), window.viewport_size());
        if self.strip_at == Some(now) {
            return;
        }
        if self.strip_at.is_none_or(|(previous, ..)| (previous == TabLayout::Horizontal) != (layout == TabLayout::Horizontal)) {
            self.strip.set_offset(point(px(0.0), px(0.0)));
        }
        self.strip_at = Some(now);
        // The scroll handle takes its viewport and axis from the first paint of the layout.
        cx.on_next_frame(window, |this, _, cx| {
            this.strip.scroll_to_item(this.active);
            cx.notify();
        });
    }

    pub fn render_titlebar(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let tabs = (0..self.tabs.len()).map(|at| self.render_tab(at, TabLayout::Horizontal, cx));
        div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .h(px(TITLEBAR_HEIGHT))
            .pl(px(if has_traffic_lights(window) { 78.0 } else { 8.0 }))
            .child(drag_area())
            .when(self.private, |el| el.child(private_badge(&p, false).mr(px(8.0))))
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
            .when(self.tabs.len() > 1, |el| {
                el.child(small("search-tabs", "chevron-down", "Search tabs", &p).size(px(28.0)).mr(px(6.0)).occlude().on_click(cx.listener(|this, _, window, cx| this.search_tabs(window, cx))))
            })
            .when(has_captions(window), |el| el.child(captions(window, &p, TITLEBAR_HEIGHT)))
    }

    /// `width`: what it takes of the window; `wide`: how the expanded one is.
    pub fn render_tab_sidebar(&self, layout: TabLayout, width: Pixels, wide: f32, cx: &Context<Self>) -> AnyElement {
        if layout == TabLayout::Expanded {
            return self.render_side(layout, width, cx).into_any_element();
        }
        // The rail keeps its place; open, it lies over the page.
        let peeking = self.peeking;
        let shown = if peeking { TabLayout::Expanded } else { layout };
        let side = self.render_side(shown, if peeking { px(wide.clamp(SIDE_LEAST, SIDE_MOST)) } else { width }, cx);
        div()
            .id("rail")
            .relative()
            .flex_none()
            .w(width)
            .when(!peeking, |el| el.on_hover(cx.listener(|this, on: &bool, _, cx| this.peek(*on, cx))))
            .child(if peeking {
                let side = side.id("rail-open").on_hover(cx.listener(|this, on: &bool, _, cx| this.peek(*on, cx)));
                deferred(side.absolute().top_0().left_0().bottom_0().bg(self.palette.bar).shadow(shadow(&self.palette)).occlude()).with_priority(1).into_any_element()
            } else {
                side.size_full().into_any_element()
            })
            .into_any_element()
    }

    fn render_side(&self, layout: TabLayout, width: Pixels, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let expanded = layout == TabLayout::Expanded;
        let kept = store(cx).read(cx).settings.tab_layout == TabLayout::Expanded;
        let (chevron, label, next) = if kept {
            ("chevron-left", "Collapse tab sidebar", TabLayout::Compact)
        } else {
            ("pin", "Keep tab sidebar open", TabLayout::Expanded)
        };
        let tabs = (0..self.tabs.len()).map(|at| self.render_tab(at, layout, cx));
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .border_r_1()
            .border_color(p.line)
            .child(
                div().flex().px(px(6.0)).py(px(6.0)).child(
                    small("new-tab", "plus", "New tab", &p)
                        .size(px(32.0))
                        .w_full()
                        .when(expanded, |el| el.justify_start().pl(px(10.0)).gap(px(8.0)).text_color(p.muted).child("New tab"))
                        .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
                ),
            )
            .child(
                div()
                    .id("vertical-tabs")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .px(px(6.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.strip)
                    .children(tabs),
            )
            .child(
                div()
                    .flex()
                    .p(px(6.0))
                    .gap(px(4.0))
                    .when(!expanded, |el| el.flex_col())
                    .child(small("search-tabs", "search", "Search tabs", &p).size(px(32.0)).when(!expanded, |el| el.w_full()).on_click(cx.listener(|this, _, window, cx| this.search_tabs(window, cx))))
                    .when(expanded, |el| {
                        el.child(div().flex_1()).child(small("tab-sidebar-toggle", chevron, label, &p).size(px(32.0)).on_click(cx.listener(move |this, _, _, cx| {
                            this.peeking = false;
                            store(cx).update(cx, |store, cx| {
                                store.settings.tab_layout = next;
                                store.save_settings();
                                cx.notify();
                            });
                        })))
                    }),
            )
            // Its edge moves with the pointer.
            .when(expanded && kept, |el| {
                el.child(
                    div()
                        .id("side-edge")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(-3.0))
                        .w(px(6.0))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_drag(Edge, |_, _, _, cx| cx.new(|_| Edge))
                        .on_drag_move(cx.listener(|_, event: &DragMoveEvent<Edge>, window, cx| {
                            let left = crate::frame::left(window);
                            let wide = f32::from(event.event.position.x - left).clamp(SIDE_LEAST, SIDE_MOST);
                            store(cx).update(cx, |store, cx| {
                                store.settings.sidebar = wide;
                                cx.notify();
                            });
                        }))
                        .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                            store(cx).update(cx, |store, cx| {
                                if event.click_count() == 2 {
                                    store.settings.sidebar = crate::store::SIDEBAR;
                                }
                                store.save_settings();
                                cx.notify();
                            });
                        })),
                )
            })
    }

    fn render_tab(&self, at: usize, layout: TabLayout, cx: &Context<Self>) -> AnyElement {
        let p = self.palette;
        let tab = &self.tabs[at];
        let (id, on_screen, pinned) = (tab.id, at == self.active, tab.pinned);
        let horizontal = layout == TabLayout::Horizontal;
        let show_title = layout == TabLayout::Expanded || (horizontal && !pinned);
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
            .map(|el| {
                if horizontal && pinned {
                    el.flex_none().w(px(PINNED))
                } else if horizontal {
                    el.w(px(TAB_MOST)).min_w(px(if on_screen { TAB_SHOWN } else { TAB_LEAST }))
                } else {
                    el.flex_none().w_full()
                }
            })
            .when(show_title, |el| el.pl(px(10.0)).pr(px(5.0)).gap(px(8.0)))
            .when(!show_title, |el| el.justify_center())
            .when(self.panel.is_none() && (!show_title || horizontal), |el| {
                let site = address::host(&tab.url);
                let words: SharedString = if site.is_empty() || !show_title { title.clone() } else { format!("{title}\n{site}").into() };
                el.tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
            })
            .map(|el| {
                if on_screen {
                    let shade = BoxShadow { color: hsla(0.0, 0.0, 0.0, if p.dark { 0.25 } else { 0.10 }), offset: point(px(0.0), px(1.0)), blur_radius: px(3.0), spread_radius: px(0.0), inset: false };
                    el.bg(p.tab).shadow(vec![shade])
                } else {
                    el.hover(move |s| s.bg(hover))
                }
            })
            // A hairline between two tabs neither of which is on screen.
            .when(horizontal && at > 0 && !on_screen && at != self.active + 1, |el| {
                el.child(div().absolute().left(px(-2.5)).top(px(9.0)).w(px(1.0)).h(px(14.0)).bg(p.line))
            })
            .child(face)
            .when(show_title, |el| {
                el.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(if on_screen { p.text } else { p.muted })
                        .child(title.clone()),
                )
                .when(pinned, |el| el.child(icon("pin", 12.0, p.muted)))
                .when(!pinned && (audible || muted), |el| {
                    el.child(small("sound", if muted { "volume-x" } else { "volume-2" }, if muted { "Unmute" } else { "Mute" }, &p).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.mute(id, cx);
                        },
                    )))
                })
                .when(!pinned, |el| el.child(
                    small("close", "x", "Close tab", &p)
                        .size(px(22.0))
                        // Over the end of the title, which has all the room until the pointer comes.
                        .when(!on_screen, |el| el.absolute().right(px(5.0)).bg(p.bar).invisible().group_hover(name, |s| s.visible()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close(id, window, cx);
                        })),
                ))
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
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_panel(Panel::Tab { id, at: event.position }, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<Dragged>, window, cx| {
                // It takes this one's place once past its middle, on the way it goes.
                let from = event.drag(cx).id;
                let (pointer, bounds) = (event.event.position, event.bounds);
                let Some((from_at, to)) = this.tabs.iter().position(|t| t.id == from).zip(this.tabs.iter().position(|t| t.id == id)) else { return };
                let (position, center) = if horizontal { (pointer.x, bounds.center().x) } else { (pointer.y, bounds.center().y) };
                if bounds.contains(&pointer)
                    && this.strip.bounds().contains(&pointer)
                    && ((from_at < to && position > center) || (from_at > to && position < center))
                {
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

pub fn drag_area() -> Stateful<Div> {
    let drag = div().id("move").absolute().inset_0().window_control_area(WindowControlArea::Drag);
    if cfg!(windows) {
        drag
    } else {
        drag.on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count < 2 {
                window.start_window_move();
            } else if cfg!(target_os = "macos") {
                window.titlebar_double_click();
            } else if !varco_ui::wm::maximize() {
                window.zoom_window();
            }
        })
        .on_mouse_down(MouseButton::Right, |event, window, _| window.show_window_menu(event.position))
    }
}

pub fn private_badge(p: &Palette, compact: bool) -> Stateful<Div> {
    div()
        .id("private")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .px(px(if compact { 6.0 } else { 10.0 }))
        .h(px(26.0))
        .rounded(px(13.0))
        .bg(p.wash)
        .text_color(p.accent)
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .child(icon("eye-off", 14.0, p.accent))
        .when(compact, |el| el.occlude().tooltip(tip("Private window")))
        .when(!compact, |el| el.child("Private"))
}

pub fn has_traffic_lights(window: &Window) -> bool {
    cfg!(target_os = "macos") && !window.is_fullscreen()
}

pub fn has_captions(window: &Window) -> bool {
    varco_ui::titlebar::visible(window) || cfg!(windows)
}

pub fn captions_width() -> Pixels {
    px(3.0 * CAPTION_WIDTH)
}

/// Minimise, maximise, close, where the system does not draw them.
pub fn captions(window: &Window, p: &Palette, height: f32) -> impl IntoElement {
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
            .w(px(CAPTION_WIDTH))
            .h(px(height))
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
        .child(button("window-min", "minus", "Minimize", WindowControlArea::Min, 15.0).on_click(|_, window, _| if !varco_ui::wm::minimize() { window.minimize_window() }))
        .child(button("window-max", max, if window.is_maximized() { "Restore" } else { "Maximize" }, WindowControlArea::Max, 12.0).on_click(|_, window, _| if !varco_ui::wm::maximize() { window.zoom_window() }))
        .child(button("window-close", "x", "Close", WindowControlArea::Close, 16.0).on_click(|_, window, _| window.remove_window()))
}
