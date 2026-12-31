//! The tabs: the column at the left, as high as the window, or the bar across the top.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::{menu, titlebar};

use crate::shell::{Panel, Place, Shell, Tab, item};
use crate::store::{TabLayout, store};
use crate::theme::{Palette, size};
use crate::ui::{icon, key, reachable, shadow, site_icon, small, spinner, tip};
use crate::address;

const TAB_MOST: f32 = 184.0;
const TAB_LEAST: f32 = 64.0;
/// The least of the one on screen, that always has its name and its button.
const TAB_SHOWN: f32 = 120.0;
const PINNED: f32 = 32.0;
/// The column with the icons alone: it has them at the place they have in the wide one.
const RAIL: f32 = 44.0;
const SIDE_LEAST: f32 = 160.0;
const SIDE_MOST: f32 = 400.0;
/// With less room than this the names of the tabs at the side open under the pointer.
pub const NARROW: f32 = 640.0;

impl TabLayout {
    /// How the tabs are in a window as wide as this.
    pub fn within(self, window_width: Pixels) -> Self {
        if self == Self::Expanded && window_width < px(NARROW) { Self::Compact } else { self }
    }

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
            .px(px(10.0))
            .rounded(px(size::RADIUS))
            .bg(p.over)
            .text_color(p.text)
            .text_size(px(size::TEXT))
            .font_family(crate::assets::FONT)
            .border_1()
            .border_color(p.edge)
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

    /// The tabs across the top, in the bar that moves the window.
    pub fn render_tab_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let tabs: Vec<_> = (0..self.tabs.len()).map(|at| self.render_tab(at, TabLayout::Horizontal, cx)).collect();
        bar("tab-bar", window, cx)
            .when(has_traffic_lights(window), |el| el.pl(px(LIGHTS)))
            .child(
                div()
                    .id("tabs")
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .min_w_0()
                    .overflow_x_scroll()
                    .track_scroll(&self.strip)
                    .children(tabs),
            )
            .child(small("new-tab", "plus", "New tab  Ctrl+T", &p).size(px(size::CONTROL)).occlude().on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))))
            // Something to hold the window by, however many the tabs are.
            .child(div().flex_1().min_w(px(24.0)))
            .children(titlebar::captions(window, &p, |_, window, _| window.remove_window()).map(IntoElement::into_any_element))
    }

    /// The tabs at the left. `width`: what they take of the window; `wide`: how the expanded column is.
    pub fn render_tab_sidebar(&self, layout: TabLayout, width: Pixels, wide: f32, window: &Window, cx: &Context<Self>) -> AnyElement {
        let lights = has_traffic_lights(window);
        if layout == TabLayout::Expanded {
            return self.render_side(layout, width, lights, cx).into_any_element();
        }
        // The rail keeps its place; open, it lies over the page.
        let peeking = self.peeking;
        let shown = if peeking { TabLayout::Expanded } else { layout };
        let side = self.render_side(shown, if peeking { px(wide.clamp(SIDE_LEAST, SIDE_MOST)) } else { width }, lights, cx);
        div()
            .id("rail")
            .relative()
            .flex_none()
            .h_full()
            .w(width)
            .when(!peeking, |el| el.on_hover(cx.listener(|this, on: &bool, _, cx| this.peek(*on, cx))))
            .child(if peeking {
                let corners = crate::frame::corners(window);
                let side = side.id("rail-open").on_hover(cx.listener(|this, on: &bool, _, cx| this.peek(*on, cx)));
                let side = side.absolute().top_0().left_0().bottom_0().bg(self.palette.side).shadow(shadow(&self.palette)).occlude();
                deferred(side.rounded_tl(corners.top_left).rounded_bl(corners.bottom_left)).with_priority(1).into_any_element()
            } else {
                side.size_full().into_any_element()
            })
            .into_any_element()
    }

    fn render_side(&self, layout: TabLayout, width: Pixels, lights: bool, cx: &Context<Self>) -> Div {
        let p = self.palette;
        let expanded = layout == TabLayout::Expanded;
        let kept = store(cx).read(cx).settings.tab_layout == TabLayout::Expanded;
        let tabs = (0..self.tabs.len()).map(|at| self.render_tab(at, layout, cx));
        // A line that is not a tab: its icon stands over and under those of the tabs.
        let line = |id: &'static str, glyph: &str, name: &'static str| {
            reachable(div().id(id).role(Role::Button).aria_label(name), &p)
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(10.0))
                .h(px(size::ROW))
                .px(px(8.0))
                .rounded(px(size::RADIUS))
                .hover(move |s| s.bg(p.hover))
                .child(icon(glyph, 16.0, p.text.opacity(0.78)))
                .when(expanded, |el| el.child(div().flex_1().min_w_0().truncate().child(name)))
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .w(width)
            .px(px(6.0))
            .pt(px(if lights { size::BAR } else { 6.0 }))
            .pb(px(6.0))
            .gap(px(1.0))
            .child(
                div().flex().flex_none().child(
                    line("new-tab", "plus", "New tab")
                        .when(expanded, |el| el.child(key("Ctrl+T", &p)))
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
                    .gap(px(1.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.strip)
                    .children(tabs),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.0))
                    .child(line("search-tabs", "search", "Search tabs").on_click(cx.listener(|this, _, window, cx| this.search_tabs(window, cx))))
                    .when(expanded, |el| {
                        let (glyph, label, next) = if kept { ("pin-off", "Show icons only", TabLayout::Compact) } else { ("pin", "Keep names in sight", TabLayout::Expanded) };
                        el.child(small("tab-sidebar-toggle", glyph, label, &p).size(px(size::CONTROL)).on_click(cx.listener(move |this, _, _, cx| {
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
            .when(expanded && kept && !self.peeking, |el| {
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
                            let left = crate::frame::place(window).left();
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
        let face = self.tab_face(tab, loading, on_screen);
        let hover = p.hover;
        let name = SharedString::from(format!("tab-{id}"));
        let dragged = Dragged { id, title: title.clone(), palette: p };
        div()
            .id(("tab", id as usize))
            .role(Role::Tab)
            .aria_label(title.clone())
            .aria_selected(on_screen)
            .group(name.clone())
            .relative()
            .flex()
            .items_center()
            .h(px(size::ROW))
            .rounded(px(size::RADIUS))
            .px(px(8.0))
            .gap(px(10.0))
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
            // At the side the names are what the pointer opens.
            .when(horizontal && self.panel.is_none(), |el| {
                let site = address::host(&tab.url);
                let words: SharedString = if site.is_empty() { title.clone() } else { format!("{title}  {site}").into() };
                el.tooltip(tip(words))
            })
            .map(|el| if on_screen { el.bg(p.selected) } else { el.hover(move |s| s.bg(hover)) })
            .child(face)
            .when(show_title, |el| {
                el.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(horizontal && !on_screen, |el| el.text_color(p.muted))
                        .when(on_screen, |el| el.font_weight(FontWeight::MEDIUM))
                        .child(title.clone()),
                )
                .when(pinned, |el| el.child(icon("pin", 12.0, p.faint)))
                .when(!pinned && (audible || muted), |el| {
                    el.child(small("sound", if muted { "volume-x" } else { "volume-2" }, if muted { "Unmute  Ctrl+M" } else { "Mute  Ctrl+M" }, &p).tab_stop(false).size(px(20.0)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.mute(id, cx);
                        },
                    )))
                })
                .when(!pinned, |el| el.child(
                    small("close", "x", if on_screen { "Close tab  Ctrl+W" } else { "Close tab" }, &p)
                        .tab_stop(false)
                        .size(px(20.0))
                        .mr(px(-2.0))
                        // Over the end of the title, which has all the room until the pointer comes.
                        .when(!on_screen, |el| el.absolute().right(px(8.0)).bg(p.side.blend(p.hover)).invisible().group_hover(name, |s| s.visible()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close(id, window, cx);
                        })),
                ))
            })
            // Shown on the press, as it feels quicker than on the release. The bar does not take it for its own.
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                window.prevent_default();
                this.show_id(id, window, cx);
            }))
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.is_middle_click() {
                    this.close(id, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    menu::show(this.tab_menu(id, cx), event.position, window, cx);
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

    fn tab_face(&self, tab: &Tab, loading: bool, on_screen: bool) -> AnyElement {
        let p = &self.palette;
        let ink = if on_screen { p.text } else { p.muted };
        if loading {
            return spinner(("loading", tab.id as usize), 16.0, p.accent).into_any_element();
        }
        match &tab.place {
            Place::Start => icon("app-window", 16.0, ink).into_any_element(),
            Place::Own(own) => icon(own.icon(), 16.0, ink).into_any_element(),
            Place::Web(_) => site_icon(tab.icon.clone(), &address::host(&tab.url), 16.0, p),
        }
    }

    /// The menu of a tab.
    fn tab_menu(&self, id: u64, cx: &Context<Self>) -> Vec<Option<menu::Row>> {
        let Some(at) = self.tabs.iter().position(|tab| tab.id == id) else { return Vec::new() };
        let tab = &self.tabs[at];
        let (pinned, url) = (tab.pinned, tab.url.clone());
        let muted = tab.page().is_some_and(|page| page.read(cx).is_muted());
        let several = self.tabs.len() > 1;
        let (volume, across) = {
            let settings = &store(cx).read(cx).settings;
            (cfg!(feature = "engine") && settings.volume.enabled, settings.tab_layout == TabLayout::Horizontal)
        };
        let mut rows = Vec::new();
        if tab.page().is_some() {
            rows.push(item("rotate-cw", "Reload", "", cx, move |this, _, cx| {
                if let Some(page) = this.tabs.iter().find(|tab| tab.id == id).and_then(|tab| tab.page()).cloned() {
                    page.update(cx, |page, cx| page.reload(cx));
                }
            }));
            rows.push(item("copy", "Duplicate", "Ctrl+Shift+K", cx, move |this, window, cx| this.duplicate(id, window, cx)));
            rows.push(item(if pinned { "pin-off" } else { "pin" }, if pinned { "Unpin" } else { "Pin" }, "", cx, move |this, window, cx| this.pin(id, window, cx)));
            rows.push(item(if muted { "volume-2" } else { "volume-x" }, if muted { "Unmute" } else { "Mute" }, "Ctrl+M", cx, move |this, _, cx| this.mute(id, cx)));
            if volume {
                rows.push(item("sliders-horizontal", "Volume…", "", cx, move |this, window, cx| {
                    this.show_id(id, window, cx);
                    this.open_panel(Panel::Volume, window, cx);
                }));
            }
            rows.push(item("link", "Copy address", "", cx, move |this, _, cx| this.copy_address(&url, cx)));
            if several {
                rows.push(item("app-window", "Move to new window", "", cx, move |this, window, cx| this.move_to_window(id, window, cx)));
                rows.push(item("bookmark", "Bookmark all tabs", "Ctrl+Shift+D", cx, |this, _, cx| this.bookmark_all(cx)));
            }
            rows.push(None);
        }
        rows.push(item("x", "Close", if at == self.active { "Ctrl+W" } else { "" }, cx, move |this, window, cx| this.close(id, window, cx)));
        if several {
            rows.push(item("circle-x", "Close other tabs", "", cx, move |this, window, cx| this.close_where(|_, tab| tab.id != id, window, cx)));
        }
        if at + 1 < self.tabs.len() {
            let (glyph, label) = if across { ("chevron-right", "Close tabs to the right") } else { ("chevron-down", "Close tabs below") };
            rows.push(item(glyph, label, "", cx, move |this, window, cx| {
                let at = this.tabs.iter().position(|tab| tab.id == id).unwrap_or(0);
                this.close_where(|n, _| n > at, window, cx);
            }));
        }
        if self.can_reopen() {
            rows.push(None);
            rows.push(item("undo-2", "Reopen closed tab", "Ctrl+Shift+T", cx, |this, window, cx| this.reopen(window, cx)));
        }
        rows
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

/// The bar at the top of the window, empty: it moves the window where it has no control.
pub fn bar(id: &'static str, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    if cfg!(target_os = "linux") {
        return titlebar::bar(id, window, cx).relative();
    }
    // Here the system wants to know where one can take the window.
    let drag = div().id("move").absolute().inset_0().window_control_area(WindowControlArea::Drag);
    let drag = if cfg!(windows) {
        drag
    } else {
        drag.on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count < 2 { window.start_window_move() } else { window.titlebar_double_click() }
        })
    };
    div().id(id).relative().flex().flex_none().items_center().gap(px(2.0)).h(px(titlebar::HEIGHT)).px(px(8.0)).child(drag)
}

/// What the buttons of a Mac's window take of its bar.
pub const LIGHTS: f32 = 78.0;

pub fn has_traffic_lights(window: &Window) -> bool {
    cfg!(target_os = "macos") && !window.is_fullscreen()
}
