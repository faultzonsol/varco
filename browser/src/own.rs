//! The browser's own pages: what they share, and the one of the downloads. The others are in
//! `history.rs`, `bookmarks.rs` and `settings.rs`.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_view::api::DownloadState;

use crate::address;
use crate::history::day_name;
use crate::shell::{Clear, Own, Shell};
use crate::theme::size;
use crate::store::store;
use crate::ui::{Reach as _, button, empty, field, side, side_row, site_icon, small, tip};

/// With less room than this, the navigation shows only icons.
const NARROW: f32 = 860.0;

impl Shell {
    pub fn render_own(&mut self, own: Own, width: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let narrow = width < px(NARROW);
        let mut places: Vec<AnyElement> = Vec::new();
        for one in Own::ALL {
            let row = side_row(one.name(), one.icon(), if narrow { "" } else { one.name() }, one == own, &p);
            places.push(
                row.when(narrow, |el| el.aria_label(one.name()).tooltip(tip(one.name())))
                    .on_click(cx.listener(move |this, _, window, cx| if one != own { this.go(&one.url(), window, cx) }))
                    .into_any_element(),
            );
        }
        if own == Own::Settings && !narrow {
            places.extend(self.settings_places(cx));
        }
        let content = match own {
            Own::History => self.render_history(narrow, cx),
            Own::Bookmarks => vec![self.render_bookmarks(cx)],
            Own::Downloads => vec![self.render_all_downloads(cx)],
            Own::Settings => self.render_settings(cx),
        };
        let head = self.own_head(own, narrow, window, cx);
        // The history draws only the lines in sight, and scrolls by itself.
        let body = if own == Own::History {
            div().flex_1().min_h_0().flex().flex_col().children(content).into_any_element()
        } else {
            div()
                .id("own-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .when(own == Own::Settings, |el| el.track_scroll(&self.sections))
                .children(content.into_iter().map(|part| column(narrow).pb(px(if own == Own::Settings { 26.0 } else { 40.0 })).child(in_column(narrow).child(part))))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .child(
                side(&p)
                    .id("own-side")
                    .overflow_y_scroll()
                    .when(narrow, |el| el.w(px(58.0)))
                    .pt(px(26.0))
                    .children(places),
            )
            .child(div().flex_1().min_w_0().h_full().flex().flex_col().child(column(narrow).flex_none().child(in_column(narrow).child(head))).child(body))
            .into_any_element()
    }

    /// The page's title, its search, and what it does with all it has.
    fn own_head(&mut self, own: Own, narrow: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let looking = self.look.read(cx).focus_handle(cx).is_focused(window);
        let (any_history, any_over) = {
            let store = store(cx).read(cx);
            (!store.history.is_empty(), store.downloads.iter().any(|d| d.state != DownloadState::Running))
        };
        div()
            .flex()
            .items_center()
            .h(px(36.0))
            .mt(px(26.0))
            .mb(px(14.0))
            .gap(px(10.0))
            .child(div().flex_1().min_w_0().truncate().text_size(px(size::PAGE)).font_weight(FontWeight::SEMIBOLD).child(own.name()))
            .child(field(&self.look, Some("search"), looking, &p).min_w_0().w(px(if narrow { 170.0 } else { 250.0 })))
            .when(own == Own::History && any_history, |el| {
                el.child(button("clear-history", "Clear…", false, &p).on_click(cx.listener(|this, _, window, cx| this.ask_clear(Clear::default(), window, cx))))
            })
            .when(own == Own::Bookmarks, |el| el.child(self.render_bookmark_files(cx)))
            .when(own == Own::Downloads, |el| {
                el.child(small("open-folder", "folder-open", "Open folder", &p).size(px(32.0)).on_click(cx.listener(|_, _, _, cx| {
                    let dir = store(cx).read(cx).downloads_dir();
                    cx.open_with_system(&dir);
                })))
                .when(any_over, |el| {
                    el.child(button("clear-downloads", "Clear list", false, &p).on_click(cx.listener(|_, _, _, cx| {
                        store(cx).update(cx, |store, cx| {
                            store.forget_downloads(|_| true);
                            cx.notify();
                        });
                    })))
                })
            })
    }

    pub fn nothing(&self, name: &str, title: &'static str, words: &'static str) -> AnyElement {
        div().pt(px(70.0)).child(empty(name, title, words, &self.palette)).into_any_element()
    }

    pub fn row(&self, id: ElementId, url: &str, title: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let title = if title.is_empty() { address::short(url) } else { title.to_owned() };
        let (go, aside) = (url.to_owned(), url.to_owned());
        let hover = p.hover;
        div()
            .id(id)
            .group("row")
            .flex()
            .items_center()
            .gap(px(12.0))
            .h(px(42.0))
            .px(px(12.0))
            .rounded(px(9.0))
            .hover(move |s| s.bg(hover))
            .reach(&p)
            .child(site_icon(store(cx).read(cx).icon(url), &address::host(url), 18.0, &p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_none().max_w(relative(0.64)).truncate().text_size(px(13.0)).child(title))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.0)).text_color(p.muted).child(address::short(url))),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.follow(&go, event, window, cx)))
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| if event.is_middle_click() { this.follow(&aside, event, window, cx) }))
    }

    fn render_all_downloads(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let look = self.look.read(cx).value().trim().to_lowercase();
        let (found, any): (Vec<(usize, String)>, bool) = {
            let store = store(cx).read(cx);
            let fits = |text: &str| look.is_empty() || text.to_lowercase().contains(&look);
            // What a private window downloaded is seen in private windows alone.
            let mine = store.downloads_in(self.private).map(|n| (n, &store.downloads[n]));
            let found = mine.filter(|(_, d)| fits(&d.path.to_string_lossy()) || fits(&d.url)).map(|(n, d)| (n, day_name(d.at))).collect();
            (found, store.downloads_in(self.private).next().is_some())
        };
        if found.is_empty() {
            return if any && !look.is_empty() { self.nothing("search", "No matching downloads", "Try part of a file’s name, or its site") } else { self.nothing("download", "No downloads yet", "Files you download will appear here") };
        }
        let mut list = div().flex().flex_col();
        let mut day = String::new();
        for (n, this_day) in found {
            if this_day != day {
                list = list.child(div().px(px(12.0)).pt(px(if day.is_empty() { 4.0 } else { 22.0 })).pb(px(6.0)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(p.muted).child(this_day.clone()));
                day = this_day;
            }
            list = list.child(self.render_download(n, cx));
        }
        list.into_any_element()
    }
}

/// The whole width of the page, to scroll from anywhere on it; what is in it is in the middle.
pub fn column(narrow: bool) -> Div {
    div().w_full().flex().justify_center().when(!narrow, |el| el.pr(px(size::SIDE / 2.0)))
}

pub fn in_column(narrow: bool) -> Div {
    div().w_full().max_w(px(800.0)).px(px(if narrow { 16.0 } else { 28.0 }))
}
