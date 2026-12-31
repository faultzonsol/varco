//! The toolbar: the way back, the address field with what it offers, the menu.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::shell::{ADDRESS_HINT, Panel, Place, Shell};
use crate::store::store;
use crate::strip::{captions, drag_area, has_captions, has_traffic_lights, private_badge};
use crate::suggest::{ACTS, Suggestion};
use crate::ui::{icon, marked, shadow, site_icon, small, tip, opener, tool};
use crate::{address, brand, theme::Palette};

const FIELD_MOST: f32 = 860.0;
pub const TOOLBAR_HEIGHT: f32 = 46.0;

impl Shell {
    pub fn render_toolbar(&mut self, inline: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let own_buttons = inline && has_captions(window);
        let page = self.page();
        let (back, forward, loading) = page.as_ref().map_or((false, false, false), |page| {
            let page = page.read(cx);
            (page.can_go_back(), page.can_go_forward(), page.is_loading())
        });
        let (downloading, any) = {
            let store = store(cx).read(cx);
            (store.downloading(), store.downloads_in(self.private).next().is_some() || self.panel == Some(Panel::Downloads))
        };
        div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(TOOLBAR_HEIGHT))
            .pl(px(if inline && has_traffic_lights(window) { 78.0 } else { 8.0 }))
            .pr(px(if own_buttons { 0.0 } else { 8.0 }))
            .when(inline, |el| el.child(drag_area()))
            .when(!inline, |el| el.pb(px(4.0)))
            .child(if self.panel == Some(Panel::Trail) { opener("back", "arrow-left", "Back", true, &p) } else { tool("back", "arrow-left", "Back", back, &p) }.occlude().on_click(cx.listener(|this, _, _, cx| {
                if let Some(page) = this.page() {
                    page.update(cx, |page, cx| page.back(cx));
                }
            })).when(self.panel == Some(Panel::Trail), |el| el.bg(p.selected)).on_mouse_down(MouseButton::Right, cx.listener(|this, _, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                if this.trail().next().is_some() {
                    this.toggle_panel(Panel::Trail, window, cx);
                }
            })))
            .child(tool("forward", "arrow-right", "Forward", forward, &p).occlude().on_click(cx.listener(|this, _, _, cx| {
                if let Some(page) = this.page() {
                    page.update(cx, |page, cx| page.forward(cx));
                }
            })))
            .child(
                tool("reload", if loading { "x" } else { "rotate-cw" }, if loading { "Stop" } else { "Reload" }, page.is_some(), &p)
                    .occlude()
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            )
            // A new tab has the field in its middle.
            .child(div().flex_1().flex().justify_center().min_w_0().px(px(8.0)).when(!matches!(self.tab().place, Place::Start), |el| el.child(self.render_field(false, cx))))
            .children(self.render_newer(cx))
            .when(inline && self.private, |el| el.child(private_badge(&p, true)))
            // While something plays, or is not as loud as it came. A tab's menu has it always.
            .when(self.has_volume(cx) && (self.tab().boost.percent() != 100 || self.panel == Some(Panel::Volume) || page.as_ref().is_some_and(|page| page.read(cx).is_audible() || page.read(cx).is_muted())), |el| {
                let level = self.tab().boost.percent();
                let muted = level == 0 || page.as_ref().is_some_and(|page| page.read(cx).is_muted());
                el.child(
                    opener("volume", if muted { "volume-x" } else { "volume-2" }, "Volume Booster", self.panel == Some(Panel::Volume), &p)
                        .occlude()
                        .when(self.panel == Some(Panel::Volume), |el| el.bg(p.selected))
                        .when(level != 100, |el| el.w_auto().px(px(7.0)).gap(px(4.0)).bg(p.selected)
                            .text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD)
                            .text_color(if level > varco_extensions::volume::STANDARD { p.danger } else { p.accent }).child(format!("{level}%")))
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Volume, window, cx))),
                )
            })
            // Its place is kept before there is any, so that the field never moves.
            .child(
                opener("downloads", "download", "Downloads", self.panel == Some(Panel::Downloads), &p)
                    .occlude()
                    .when(!any, |el| el.invisible())
                    .when(self.panel == Some(Panel::Downloads), |el| el.bg(p.selected))
                    .when(downloading, |el| el.child(div().absolute().bottom(px(3.0)).left(px(8.0)).right(px(8.0)).h(px(2.0)).rounded(px(1.0)).bg(p.accent)))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Downloads, window, cx))),
            )
            .child(
                opener("menu", "menu", "Menu", self.panel == Some(Panel::Menu), &p)
                    .occlude()
                    .when(self.panel == Some(Panel::Menu), |el| el.bg(p.selected))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Menu, window, cx))),
            )
            .when(own_buttons, |el| el.child(captions(window, &p, TOOLBAR_HEIGHT)))
    }

    /// A newer version, until the person has seen its page.
    fn render_newer(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = self.palette;
        let looked = &store(cx).read(cx).looked;
        let newer = looked.newer().filter(|newer| !self.private && *newer != looked.seen)?;
        let words = format!("{} {newer} is out", brand::NAME);
        Some(
            div()
                .id("newer")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .bg(p.selected)
                .text_color(p.accent)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .occlude()
                .hover(|s| s.opacity(0.8))
                .tooltip(tip("New version"))
                .child(icon("rocket", 14.0, p.accent))
                .child(words)
                .on_click(cx.listener(|this, _, window, cx| this.open_newer(window, cx))),
        )
    }

    /// `large`: in the middle of a new tab.
    pub fn render_field(&mut self, large: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let typing = self.addressing;
        let tab = self.tab();
        let zoom = self.page().map_or(1.0, |page| page.read(cx).zoom());
        let (kept, usual) = {
            let store = store(cx).read(cx);
            (store.is_bookmarked(&tab.url), store.settings.zoom)
        };
        let web = matches!(tab.place, Place::Web(_));
        let (site, rest) = address::shown(&tab.url);
        let field = div()
            .id("address")
            .relative()
            .occlude()
            .flex()
            .items_center()
            .w_full()
            .max_w(px(FIELD_MOST))
            .h(px(if large { 48.0 } else { 34.0 }))
            .px(px(if large { 10.0 } else { 4.0 }))
            .rounded(px(if large { 14.0 } else { 10.0 }))
            .border_1()
            .border_color(if typing { p.accent } else { p.line })
            .bg(if typing || large { p.page } else { p.field })
            .when(large, |el| el.shadow_sm())
            .child({
                let place = self.field.clone();
                canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().inset_0()
            });
        if typing {
            return field
                .child(div().flex().flex_none().justify_center().w(px(28.0)).child(icon("search", 15.0, p.faint)))
                .child(div().flex_1().min_w_0().child(Input::new(&self.address).appearance(false).text_size(px(if large { 15.0 } else { 13.5 }))))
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
                }));
        }
        let open = cx.listener(|this: &mut Shell, _: &MouseDownEvent, window, cx| {
            this.focus_address(window, cx);
            // The press does not reach the field that takes this one's place.
            window.prevent_default();
            cx.stop_propagation();
        });
        field
            .hover(|s| s.border_color(p.faint.opacity(0.5)))
            .child(if web { self.render_site_button(cx).into_any_element() } else { div().flex().flex_none().justify_center().w(px(28.0)).child(icon("search", 15.0, p.faint)).into_any_element() })
            .child(
                div()
                    .id("address-shown")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .pl(px(4.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(13.5))
                    .cursor_text()
                    .map(|el| {
                        if tab.url.is_empty() {
                            el.child(div().text_color(p.muted).child(ADDRESS_HINT))
                        } else {
                            // The end of a site's name says whose it is: a long one is cut at its left.
                            let site = varco_view::name_end(&site, ((self.field.get().size.width.as_f32() - 130.0) / 7.0).max(20.0) as usize);
                            el.child(div().flex().min_w_0().justify_end().overflow_hidden().child(div().flex_none().text_color(p.text).child(site)))
                                .child(div().flex_1().w_0().min_w_0().truncate().text_color(p.muted).child(rest))
                        }
                    })
                    .on_mouse_down(MouseButton::Left, open)
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, window, cx| this.address_menu(event, window, cx))),
            )
            .when(web && zoom != usual, |el| {
                let hover = p.selected;
                el.child(
                    div()
                        .id("zoom")
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(px(24.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(p.hover)
                        .text_size(px(12.0))
                        .text_color(p.muted)
                        .hover(move |s| s.bg(hover))
                        .tooltip(tip("Reset zoom"))
                        .child(format!("{}%", (zoom * 100.0).round()))
                        .on_click(cx.listener(|this, _, _, cx| this.zoom_by(0, cx))),
                )
            })
            .when(tab.readable || tab.article.is_some(), |el| {
                let on = tab.article.is_some();
                el.child(
                    small("reading", "book-open", if on { "Back to the page (F9)" } else { "Reading view (F9)" }, &p)
                        .size(px(26.0))
                        .when(on, |el| el.bg(p.selected).child(icon("book-open", 14.0, p.accent).absolute()))
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_reading(window, cx))),
                )
            })
            .when(web, |el| {
                let (name, label) = if kept { ("star-filled", "Edit bookmark") } else { ("star", "Bookmark this page") };
                el.child(
                    small("bookmark", name, label, &p)
                        .size(px(26.0))
                        .when(kept, |el| el.child(icon(name, 15.0, p.accent).absolute()))
                        .on_click(cx.listener(|this, _, window, cx| this.bookmark_page(window, cx))),
                )
            })
    }

    /// What the site is, at the field's left: a click says more.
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
            .gap(px(6.0))
            .h(px(26.0))
            .px(px(7.0))
            .rounded(px(7.0))
            .hover(move |s| s.bg(hover))
            .child(icon(name, 14.0, color))
            .when(plain, |el| el.child(div().text_size(px(12.0)).text_color(p.warning).child("Not secure")))
            .map(|el| if self.panel == Some(Panel::Site) || !tab.asks.is_empty() { el.bg(p.selected) } else { el.tooltip(tip("Site information")) })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Panel::Site, window, cx)))
    }

    /// Under the field while one types.
    pub fn render_suggestions(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.addressing || self.suggestions.is_empty() {
            return None;
        }
        let p = self.palette;
        let rows: Vec<AnyElement> = (0..self.suggestions.len()).map(|n| self.render_suggestion(n, &p, cx)).collect();
        let list = div()
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(p.line)
            .bg(p.over)
            .shadow(shadow(&p))
            .occlude()
            .id("suggestions")
            .max_h(window.viewport_size().height - self.field.get().bottom() - px(40.0))
            .overflow_y_scroll()
            .children(rows);
        let field = self.field.get();
        let list = list.w(field.size.width).max_w(px(FIELD_MOST));
        let under = point(field.left(), field.bottom() + px(5.0));
        Some(deferred(anchored().position(under).child(list)).with_priority(3).into_any_element())
    }

    fn render_suggestion(&self, n: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let chosen = n == self.chosen;
        let sites = store(cx);
        let site = |url: &str| site_icon(sites.read(cx).icon(url), &address::host(url), 18.0, p);
        let glyph = |name: &str| div().flex().flex_none().justify_center().w(px(18.0)).child(icon(name, 16.0, p.muted)).into_any_element();
        let suggestion = &self.suggestions[n];
        let (face, text, more, tag): (AnyElement, String, String, Option<&str>) = match suggestion {
            Suggestion::Go(url) => (site(url), address::short(url), "Visit site".into(), None),
            Suggestion::Search { engine, words } => (glyph("search"), words.clone(), format!("Search with {}", engine.name), None),
            Suggestion::Page(page) if page.title.is_empty() => (site(&page.url), address::short(&page.url), String::new(), None),
            Suggestion::Page(page) => (site(&page.url), page.title.clone(), address::short(&page.url), page.bookmark.then_some("star-filled")),
            Suggestion::Tab { title, url, .. } => (site(url), title.clone(), address::short(url), Some("app-window")),
            Suggestion::Act(act) => {
                let (_, name, title, _) = ACTS.iter().find(|(one, ..)| one == act).unwrap_or(&ACTS[0]);
                (glyph(name), (*title).to_owned(), String::new(), None)
            }
            Suggestion::Scope { keyword, name } => (glyph("search"), format!("@{keyword}"), format!("Search {name}"), None),
            Suggestion::Answer(value) => (glyph("calculator"), format!("= {value}"), "Copy the result".into(), None),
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
            .gap(px(12.0))
            .h(px(38.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .when(chosen, |el| el.bg(p.selected))
            .when(!chosen, |el| el.hover(move |s| s.bg(hover)))
            .child(face)
            .child(div().flex_none().max_w(relative(0.62)).truncate().text_size(px(13.0)).child(marked(typed, text, p)))
            .child(div().flex_1().min_w_0().truncate().text_size(px(13.0)).text_color(p.muted).child(marked(typed, more, p)))
            .children(tag.map(|name| icon(name, 14.0, p.faint)))
            .when(switch, |el| el.child(div().text_size(px(12.0)).text_color(p.muted).child("Switch to tab")))
            .when(forgets, |el| {
                el.child(
                    small("forget", "x", "Remove from history (Shift+Delete)", p)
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
        self.open_panel(Panel::Address { at: event.position }, window, cx);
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
                .left(px(6.0))
                .bottom(px(6.0))
                .max_w(relative(0.5))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(p.line)
                .bg(p.over)
                .text_size(px(12.0))
                .text_color(p.muted)
                .child(div().truncate().child({
                    let (site, rest) = address::shown(&link);
                    format!("{}{}", varco_view::name_end(&site, 48), rest.trim_end_matches('/'))
                })),
        )
    }
}
