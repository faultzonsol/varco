//! The bar: the way back, the address in its middle, which opens to be typed in, the menu.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::{menu, titlebar};

use crate::shell::{ADDRESS_HINT, Own, Panel, Place, Shell, item};
use crate::store::{TabLayout, store};
use crate::strip::{LIGHTS, NARROW, bar, has_traffic_lights};
use crate::suggest::{ACTS, Suggestion};
use crate::ui::{Reach as _, icon, marked, opener, shadow, site_icon, small, tip, tool};
use crate::{address, brand, theme::{Palette, size}};

/// The address in the bar, and the field it becomes.
pub const FIELD_MOST: f32 = 600.0;
/// The bar under the tabs, when these are across the top.
const ROW: f32 = 40.0;
/// A tool and the gap after it.
const STEP: f32 = size::CONTROL + 2.0;
/// The buttons of the window.
const CAPTIONS: f32 = 100.0;

/// Where the tools that open something are, as last drawn.
#[derive(Default, Clone)]
pub struct Places {
    pub back: Rc<Cell<Bounds<Pixels>>>,
    pub volume: Rc<Cell<Bounds<Pixels>>>,
    pub menu: Rc<Cell<Bounds<Pixels>>>,
}

/// Keeps in `place` where the element it is put in is.
fn mark(place: &Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement + use<> {
    let place = place.clone();
    canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().inset_0()
}

impl Shell {
    /// `side`: what the tabs at the left take of the window.
    pub fn render_toolbar(&mut self, layout: TabLayout, side: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let across = layout == TabLayout::Horizontal;
        let room = crate::frame::place(window).size.width;
        let narrow = room < px(NARROW);
        let page = self.page();
        let (back, forward, loading) = page.as_ref().map_or((false, false, false), |page| {
            let page = page.read(cx);
            (page.can_go_back(), page.can_go_forward(), page.is_loading())
        });
        let (downloading, downloads, newer) = {
            let store = store(cx).read(cx);
            let downloading = store.downloading();
            let fresh = store.downloads_in(self.private).any(|n| store.downloads[n].fresh);
            let newer = store.looked.newer().is_some_and(|newer| !self.private && newer != store.looked.seen);
            (downloading, downloading || fresh || self.panel == Some(Panel::Downloads), newer)
        };
        // While something plays, or is not as loud as it came. A tab's menu has it always.
        let level = self.tab().boost.percent();
        let quiet = page.as_ref().is_some_and(|page| page.read(cx).is_muted());
        let plays = page.as_ref().is_some_and(|page| page.read(cx).is_audible());
        let volume = self.has_volume(cx) && (level != 100 || self.panel == Some(Panel::Volume) || plays || quiet);

        let mut left = vec![{
            let open = self.panel == Some(Panel::Trail);
            let back = if open { opener("back", "arrow-left", "Back  Alt+Left", true, &p) } else { tool("back", "arrow-left", "Back  Alt+Left", back, &p) };
            back.occlude()
                .child(mark(&self.places.back))
                .on_click(cx.listener(|this, _, _, cx| this.back(-1, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if this.trail().next().is_some() {
                        this.toggle_panel(Panel::Trail, window, cx);
                    }
                }))
        }];
        if !narrow {
            left.push(tool("forward", "arrow-right", "Forward  Alt+Right", forward, &p).occlude().on_click(cx.listener(|this, _, _, cx| this.back(1, cx))));
            let (glyph, label) = if loading { ("x", "Stop  Esc") } else { ("refresh-cw", "Reload  Ctrl+R") };
            left.push(tool("reload", glyph, label, page.is_some(), &p).occlude().on_click(cx.listener(|this, _, _, cx| this.reload(cx))));
        }
        let mut right: Vec<Stateful<Div>> = Vec::new();
        if self.private {
            right.push(div().id("private").flex().flex_none().items_center().justify_center().size(px(size::CONTROL)).occlude().child(icon("eye-off", 16.0, p.accent)).tooltip(tip("Private window")));
        }
        let mut wider = 0.0;
        if volume {
            let muted = level == 0 || quiet;
            let words = level != 100;
            wider = if words { 36.0 } else { 0.0 };
            right.push(
                opener("volume", if muted { "volume-x" } else { "volume-2" }, "Volume", self.panel == Some(Panel::Volume), &p)
                    .occlude()
                    .child(mark(&self.places.volume))
                    .when(words, |el| {
                        let ink = if level > varco_extensions::volume::STANDARD { p.danger } else { p.muted };
                        el.w(px(size::CONTROL + wider)).gap(px(4.0)).text_size(px(size::SMALL)).text_color(ink).child(format!("{level}%"))
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Volume, window, cx))),
            );
        }
        if downloads {
            right.push(
                opener("downloads", "download", "Downloads  Ctrl+J", self.panel == Some(Panel::Downloads), &p)
                    .occlude()
                    .when(downloading, |el| el.child(div().absolute().bottom(px(3.0)).left(px(7.0)).right(px(7.0)).h(px(2.0)).rounded_full().bg(p.accent)))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Downloads, window, cx))),
            );
        }
        right.push(
            opener("menu", "ellipsis", "Menu  F10", self.menu_open && menu::is_open(window, cx), &p)
                .occlude()
                .child(mark(&self.places.menu))
                .when(newer, |el| el.child(div().absolute().top(px(5.0)).right(px(4.0)).size(px(6.0)).rounded_full().bg(p.accent)))
                .on_click(cx.listener(|this, _, window, cx| this.open_menu(window, cx))),
        );

        // The address is in the middle of the window, or as near as the tools leave it.
        let first = if !across && has_traffic_lights(window) { px(LIGHTS) - side } else { px(0.0) }.max(px(8.0));
        let captions = if across { None } else { titlebar::captions(window, &p, |_, window, _| window.remove_window()) };
        let least = first + px(STEP * left.len() as f32 + 8.0);
        let after = px(STEP * right.len() as f32 + wider + 14.0 + if captions.is_some() { CAPTIONS } else { 0.0 });
        let wide = room - side;
        let width = (wide - after - least).clamp(px(40.0), px(FIELD_MOST));
        let from = (room * 0.5 - side - width * 0.5).min(wide - after - width).max(least);
        let web = !matches!(self.tab().place, Place::Start);
        let address = if !web {
            None
        } else if self.addressing {
            // Where there is little room it goes over the tools.
            let (from, width) = if width < px(FIELD_MOST) { (px(4.0), (wide - px(8.0)).min(px(FIELD_MOST))) } else { (from, width) };
            let most = window.viewport_size().height - px(140.0);
            Some(div().absolute().top(px(if across { 2.0 } else { 4.0 })).left(from).w(width).child(self.render_typing(false, most, cx)).into_any_element())
        } else {
            Some(self.render_address(width, cx).top(px(if across { 5.0 } else { 7.0 })).left(from).into_any_element())
        };
        let whole = if across {
            div().id("bar").relative().flex().flex_none().items_center().gap(px(2.0)).h(px(ROW)).px(px(8.0)).pb(px(2.0))
        } else {
            bar("bar", window, cx).pl(first)
        };
        whole.children(left).child(div().flex_1()).children(right).children(captions).children(address).into_any_element()
    }

    /// The menu of the window, under its button.
    pub fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = None;
        self.menu_open = true;
        let rows = self.menu_rows(window, cx);
        menu::under(self.places.menu.get(), rows, window, cx);
        cx.notify();
    }

    fn menu_rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Option<menu::Row>> {
        let mut rows = Vec::new();
        let newer = {
            let looked = &store(cx).read(cx).looked;
            looked.newer().filter(|newer| !self.private && *newer != looked.seen).map(|newer| format!("{} {newer} is out", brand::NAME))
        };
        if let Some(words) = newer {
            rows.extend([item("rocket", words, "", cx, |this, window, cx| this.open_newer(window, cx)), None]);
        }
        rows.push(item("plus", "New tab", "Ctrl+T", cx, |this, window, cx| this.new_tab(window, cx)));
        rows.push(item("app-window", "New window", "Ctrl+N", cx, |_, _, cx| crate::open_window(false, Default::default(), cx)));
        rows.push(item("eye-off", "New private window", "Ctrl+Shift+N", cx, |_, _, cx| crate::open_window(true, Default::default(), cx)));
        if store(cx).read(cx).settings.tab_layout == TabLayout::Horizontal {
            rows.push(item("search", "Search tabs", "Ctrl+Shift+A", cx, |this, window, cx| this.search_tabs(window, cx)));
        }
        rows.push(None);
        if let Some(page) = self.page() {
            if crate::frame::place(window).size.width < px(NARROW) {
                let (forward, loading) = (page.read(cx).can_go_forward(), page.read(cx).is_loading());
                rows.push(item("arrow-right", "Forward", "Alt+Right", cx, |this, _, cx| this.back(1, cx)).map(|row| row.off(!forward)));
                rows.push(item(if loading { "x" } else { "refresh-cw" }, if loading { "Stop" } else { "Reload" }, "Ctrl+R", cx, |this, _, cx| this.reload(cx)));
            }
            rows.push(Some(self.zoom_row(cx)));
            rows.push(item("search", "Find in page", "Ctrl+F", cx, |this, window, cx| this.open_find(window, cx)));
            if self.tab().readable || self.tab().article.is_some() {
                rows.push(item("book-open", if self.tab().article.is_some() { "Back to the page" } else { "Reading view" }, "F9", cx, |this, window, cx| this.toggle_reading(window, cx)));
            }
            if crate::panels::SAVES {
                rows.push(item("file-down", "Save page", "Ctrl+S", cx, |this, _, cx| this.save_page(cx)));
            }
            rows.push(None);
        }
        let own = |own: Own, key: &'static str, cx: &mut Context<Self>| item(own.icon(), own.name(), key, cx, move |this, window, cx| this.open_own(own, window, cx));
        rows.push(own(Own::History, if cfg!(target_os = "macos") { "Ctrl+Y" } else { "Ctrl+H" }, cx));
        rows.push(own(Own::Bookmarks, "Ctrl+Shift+O", cx));
        rows.push(own(Own::Downloads, "Ctrl+J", cx));
        rows.push(None);
        rows.push(own(Own::Settings, "Ctrl+,", cx));
        rows.push(item("keyboard", "Keyboard shortcuts", "Ctrl+/", cx, |this, window, cx| this.open_panel(Panel::Keys, window, cx)));
        rows.push(item("log-out", "Quit", "Ctrl+Q", cx, |_, _, cx| cx.quit()));
        rows
    }

    /// The zoom of the page, with its buttons: the menu stays while one presses them.
    fn zoom_row(&self, cx: &Context<Self>) -> menu::Row {
        let shell = cx.weak_entity();
        menu::row("zoom-in", "Zoom", "", |_, _| {}).with(move |p, cx| {
            let zoom = shell.upgrade().and_then(|shell| shell.read(cx).page()).map_or(1.0, |page| page.read(cx).zoom());
            let by = |step: i32| {
                let shell = shell.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let _ = shell.update(cx, |shell, cx| shell.zoom_by(step, cx));
                    window.refresh();
                }
            };
            let hover = p.hover;
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(2.0))
                .mr(px(-4.0))
                .child(small("z-out", "minus", "Zoom out  Ctrl+-", p).on_click(by(-1)))
                .child(
                    div()
                        .id("z-reset")
                        .w(px(44.0))
                        .rounded(px(size::RADIUS))
                        .text_center()
                        .hover(move |s| s.bg(hover))
                        .tooltip(tip("Reset zoom  Ctrl+0"))
                        .child(format!("{}%", (zoom * 100.0).round()))
                        .reach(p)
                        .on_click(by(0)),
                )
                .child(small("z-in", "plus", "Zoom in  Ctrl++", p).on_click(by(1)))
                .child(small("z-full", "maximize", "Full screen  F11", p).ml(px(8.0)).on_click(|_, window, cx| {
                    menu::close(window, cx);
                    window.toggle_fullscreen();
                }))
                .into_any_element()
        })
    }

    /// The address while nobody types in it: words alone, on a plate under the pointer.
    fn render_address(&mut self, width: Pixels, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let open = cx.listener(|this: &mut Shell, _: &MouseDownEvent, window, cx| {
            this.focus_address(window, cx);
            // The press does not reach the field that takes this one's place.
            window.prevent_default();
            cx.stop_propagation();
        });
        let hover = p.field;
        let field = div()
            .id("address")
            .role(Role::Button)
            .aria_label("Address")
            .absolute()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .w(width)
            .h(px(size::CONTROL))
            .rounded(px(size::RADIUS))
            .overflow_hidden()
            .whitespace_nowrap()
            .cursor_text()
            .hover(move |s| s.bg(hover))
            .child(mark(&self.field))
            .on_mouse_down(MouseButton::Left, open)
            .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, window, cx| this.address_menu(event, window, cx)));
        let tab = self.tab();
        if let Place::Own(own) = tab.place {
            return field.child(div().font_weight(FontWeight::MEDIUM).child(own.name()));
        }
        let zoom = self.page().map_or(1.0, |page| page.read(cx).zoom());
        let (kept, usual) = {
            let store = store(cx).read(cx);
            (store.is_bookmarked(&tab.url), store.settings.zoom)
        };
        let zoomed = zoom != usual;
        // Where there is little room the address has it: the zoom and the reading view are in the menu.
        let tight = width < px(240.0);
        let zoomed = zoomed && !tight;
        let readable = !tight && (tab.readable || tab.article.is_some());
        // The words stay in the middle: the room of what is at the right is kept at the left too.
        let end = 34.0 + if readable { 28.0 } else { 0.0 } + if zoomed { 50.0 } else { 0.0 };
        let start = if tight { 4.0 } else { end };
        let (site, rest) = address::shown(&tab.url);
        // The end of a site's name says whose it is: a long one is cut at its left.
        let site = varco_view::name_end(&site, ((width.as_f32() - start - end - 30.0) / 7.0).max(8.0) as usize);
        field
            .pl(px(start))
            .pr(px(end))
            .child(self.render_site_button(cx))
            .child(div().flex_none().child(site))
            .when(!tight, |el| el.child(div().min_w_0().truncate().text_color(p.muted).child(rest)))
            .child(
                div()
                    .absolute()
                    .right(px(4.0))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .when(zoomed, |el| {
                        let hover = p.selected;
                        el.child(
                            div()
                                .id("zoom")
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(46.0))
                                .h(px(24.0))
                                .rounded(px(size::RADIUS))
                                .text_size(px(size::SMALL))
                                .text_color(p.muted)
                                .hover(move |s| s.bg(hover))
                                .tooltip(tip("Reset zoom  Ctrl+0"))
                                .child(format!("{}%", (zoom * 100.0).round()))
                                .reach(&p)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(0, cx))),
                        )
                    })
                    .when(readable, |el| {
                        let on = tab.article.is_some();
                        el.child(
                            small("reading", "book-open", if on { "Back to the page  F9" } else { "Reading view  F9" }, &p)
                                .when(on, |el| el.bg(p.selected))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, window, cx| this.toggle_reading(window, cx))),
                        )
                    })
                    .child({
                        let (name, label) = if kept { ("star-filled", "Edit bookmark  Ctrl+D") } else { ("star", "Bookmark this page  Ctrl+D") };
                        small("bookmark", name, label, &p)
                            .when(kept, |el| el.child(icon(name, 16.0, p.warning).absolute()))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, window, cx| this.bookmark_page(window, cx)))
                    }),
            )
    }

    /// What the site is, before its name: a click says more.
    fn render_site_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let tab = self.tab();
        let (secure, failed) = self.page().map_or((false, false), |page| {
            let page = page.read(cx);
            (page.is_secure(), page.failure().is_some())
        });
        let plain = tab.url.starts_with("http://") && !failed;
        let (name, color) = match (secure, plain) {
            _ if failed => ("circle-alert", p.warning),
            (true, _) => ("lock", p.muted),
            (_, true) => ("lock-open", p.warning),
            _ => ("info", p.faint),
        };
        let hover = p.selected;
        div()
            .id("site")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.0))
            .h(px(24.0))
            .px(px(5.0))
            .rounded(px(size::RADIUS))
            .cursor_default()
            .hover(move |s| s.bg(hover))
            .child(icon(name, 14.0, color))
            .when(plain, |el| el.child(div().text_size(px(size::SMALL)).text_color(p.warning).child("Not secure")))
            .map(|el| if self.panel == Some(Panel::Site) || !tab.asks.is_empty() { el.bg(p.selected) } else { el.tooltip(tip("Site information")) })
            .reach(&p)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Site, window, cx)))
    }

    /// The field of a new tab, in its middle.
    pub fn render_field(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let tall = px(48.0);
        let frame = div().relative().w_full().max_w(px(FIELD_MOST)).h(tall);
        if self.addressing {
            let most = (window.viewport_size().height - self.field.get().bottom() - px(24.0)).max(px(120.0));
            return frame.child(div().absolute().top_0().left_0().right_0().child(self.render_typing(true, most, cx))).into_any_element();
        }
        frame
            .child(
                div()
                    .id("address")
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .h(tall)
                    .px(px(16.0))
                    .rounded(px(size::FLOAT))
                    .border_1()
                    .border_color(p.edge)
                    .bg(p.over)
                    .text_color(p.muted)
                    .cursor_text()
                    .child(mark(&self.field))
                    .child(icon("search", 16.0, p.muted))
                    .child(ADDRESS_HINT)
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.focus_address(window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    })),
            )
            .into_any_element()
    }

    /// The field with the keys in it, and under it, on the same plate, what it offers. `large`: in a new tab.
    fn render_typing(&mut self, large: bool, most: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let offers = !self.suggestions.is_empty();
        let rows: Vec<AnyElement> = (0..self.suggestions.len()).map(|n| self.render_suggestion(n, large, &p, cx)).collect();
        let (tall, side) = if large { (46.0, 15.0) } else { (34.0, 14.0) };
        let plate = div()
            .id("address")
            .flex()
            .flex_col()
            .w_full()
            .rounded(px(size::FLOAT))
            .border_1()
            .border_color(p.edge)
            .bg(p.over)
            .when(offers || !large, |el| el.shadow(shadow(&p)))
            .occlude()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let by = match event.keystroke.key.as_str() {
                    "down" => 1,
                    "up" => -1,
                    "delete" if event.keystroke.modifiers.shift && matches!(this.suggestions.get(this.chosen), Some(Suggestion::Page(_))) => {
                        this.forget_suggestion(this.chosen, cx);
                        return cx.stop_propagation();
                    }
                    _ => return,
                };
                this.choose(by, window, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(tall))
                    .pl(px(side))
                    .pr(px(8.0))
                    .child(mark(&self.field))
                    .child(icon("search", 16.0, p.muted))
                    .child(div().flex_1().min_w_0().child(Input::new(&self.address).appearance(false).text_size(px(size::TEXT)))),
            )
            .when(offers, |el| el.child(div().id("suggestions").flex().flex_col().px(px(5.0)).pb(px(5.0)).max_h(most).overflow_y_scroll().children(rows)));
        deferred(plate).with_priority(3).into_any_element()
    }

    fn render_suggestion(&self, n: usize, large: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let chosen = n == self.chosen;
        let sites = store(cx);
        let site = |url: &str| site_icon(sites.read(cx).icon(url), &address::host(url), 16.0, p);
        let glyph = |name: &str| div().flex().flex_none().justify_center().w(px(16.0)).child(icon(name, 16.0, p.muted)).into_any_element();
        let suggestion = &self.suggestions[n];
        let (face, text, more, kept): (AnyElement, String, String, bool) = match suggestion {
            Suggestion::Go(url) => (site(url), address::short(url), String::new(), false),
            Suggestion::Search { engine, words } => (glyph("search"), words.clone(), format!("Search with {}", engine.name), false),
            Suggestion::Page(page) if page.title.is_empty() => (site(&page.url), address::short(&page.url), String::new(), false),
            Suggestion::Page(page) => (site(&page.url), page.title.clone(), address::short(&page.url), page.bookmark),
            Suggestion::Tab { title, url, .. } => (site(url), title.clone(), address::short(url), false),
            Suggestion::Act(act) => {
                let (_, name, title, _) = ACTS.iter().find(|(one, ..)| one == act).unwrap_or(&ACTS[0]);
                (glyph(name), (*title).to_owned(), String::new(), false)
            }
            Suggestion::Scope { keyword, name } => (glyph("search"), format!("@{keyword}"), format!("Search {name}"), false),
            Suggestion::Answer(value) => (glyph("calculator"), format!("= {value}"), "Copy the result".into(), false),
        };
        let switch = matches!(suggestion, Suggestion::Tab { .. });
        let words = !matches!(suggestion, Suggestion::Tab { .. } | Suggestion::Page(_));
        // Only what the history has can be taken off it.
        let forgets = matches!(suggestion, Suggestion::Page(page) if page.visits > 0 && !page.bookmark);
        let typed = if words { "" } else { self.typed.as_str() };
        let hover = p.hover;
        div()
            .id(("suggestion", n))
            .group("suggestion")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .h(px(if large { 38.0 } else { 36.0 }))
            .px(px(10.0))
            .rounded(px(size::RADIUS))
            .when(chosen, |el| el.bg(p.selected))
            .when(!chosen, |el| el.hover(move |s| s.bg(hover)))
            .child(div().flex_none().pr(px(2.0)).child(face))
            .child(div().flex_none().max_w(relative(0.62)).truncate().child(marked(typed, text, p)))
            .child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(marked(typed, more, p)))
            .when(kept, |el| el.child(icon("star-filled", 14.0, p.warning)))
            .when(switch || chosen, |el| el.child(div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(if switch { "Switch to tab" } else { "Enter" })))
            .when(forgets, |el| {
                el.child(
                    small("forget", "x", "Remove from history  Shift+Delete", p)
                        .tab_stop(false)
                        .when(!chosen, |el| el.invisible().group_hover("suggestion", |s| s.visible()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.forget_suggestion(n, cx);
                        })),
                )
            })
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                // The field keeps the keys until the click is done.
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.accept(n, event.modifiers().secondary(), window, cx)))
            .into_any_element()
    }

    /// The right button on the address: the fields' own menu has nothing of this.
    fn address_menu(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        cx.stop_propagation();
        let url = self.tab().url.clone();
        let copied = cx.read_from_clipboard().and_then(|item| item.text()).is_some_and(|text| !text.trim().is_empty());
        let rows = vec![
            item("copy", "Copy address", "", cx, move |this, _, cx| this.copy_address(&url, cx)),
            item("clipboard-paste", "Paste and go", "Ctrl+Shift+V", cx, |this, window, cx| this.paste_and_go(window, cx)).map(|row| row.off(!copied)),
            item("pencil", "Edit address", "Ctrl+L", cx, |this, window, cx| this.focus_address(window, cx)),
        ];
        menu::show(rows, event.position, window, cx);
    }

    /// A link of the browser's own: Ctrl or the middle button opens it in a tab behind.
    pub fn follow(&mut self, url: &str, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.modifiers().secondary() || event.is_middle_click() {
            self.open_tab(url, 0, true, window, cx);
        } else {
            self.go(url, window, cx);
        }
    }

    /// The link under the pointer, in the corner.
    pub fn render_hovered(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let p = self.palette;
        let page = self.page()?;
        let link = page.read(cx).hovered_link()?.to_owned();
        Some(
            div()
                .absolute()
                .left(px(8.0))
                .bottom(px(8.0))
                .max_w(relative(0.5))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(size::RADIUS))
                .border_1()
                .border_color(p.edge)
                .bg(p.over)
                .text_size(px(size::SMALL))
                .text_color(p.muted)
                .child(div().truncate().child({
                    let (site, rest) = address::shown(&link);
                    format!("{}{}", varco_view::name_end(&site, 48), rest.trim_end_matches('/'))
                })),
        )
    }
}
