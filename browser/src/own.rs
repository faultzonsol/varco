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
use crate::ui::{empty, field, heading, plain, row, side_row, site_icon, tool};

/// With less room than this the page has no column at its left: the search is over what it finds.
const NARROW: f32 = 760.0;
/// The column, the gap and the content together.
const WIDE: f32 = 1000.0;
const GAP: f32 = 48.0;
const EDGE: f32 = 24.0;
/// What the eye looks for in a page: its title, 20 high as no other word.
const ABOVE: f32 = 36.0;

impl Shell {
    pub fn render_own(&mut self, own: Own, width: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let narrow = width < px(NARROW);
        let content = match own {
            Own::History => self.render_history(narrow, cx),
            Own::Bookmarks => vec![self.render_bookmarks(cx)],
            Own::Downloads => vec![self.render_all_downloads(cx)],
            Own::Settings => self.render_settings(cx),
        };
        // The history draws only the lines in sight, and scrolls by itself.
        let body = if own == Own::History {
            div().flex_1().min_h_0().flex().flex_col().children(content).into_any_element()
        } else {
            let above = if own != Own::Settings { 0.0 } else if narrow { 16.0 } else { ABOVE };
            div()
                .id("own-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .when(own == Own::Settings, |el| {
                    el.track_scroll(&self.sections).on_scroll_wheel(cx.listener(|this, _, _, cx| {
                        this.section = None;
                        cx.notify();
                    }))
                })
                .children(content.into_iter().map(|part| column().pt(px(above)).child(in_column(narrow).child(part))))
                .child(div().h(px(32.0)))
                .into_any_element()
        };
        let search = {
            let looking = self.look.read(cx).focus_handle(cx).is_focused(window);
            field(&self.look, Some("search"), looking, &self.palette)
        };
        let page = div().relative().size_full().flex().flex_col();
        let head = (own != Own::Settings).then(|| self.own_head(own, cx));
        if narrow {
            let head = div().pt(px(16.0)).child(search).children(head.map(|head| head.pt(px(12.0))));
            return page.child(column().flex_none().child(in_column(true).child(head))).child(body).into_any_element();
        }
        let places = self.places(own, cx);
        let side = div().w(px(size::SIDE)).h_full().pt(px(ABOVE - 3.0)).flex().flex_col().gap(px(1.0)).child(search.flex_none().mb(px(11.0))).children(places);
        page.children(head.map(|head| column().flex_none().pt(px(ABOVE)).child(in_column(false).child(head))))
            .child(body)
            .child(div().absolute().inset_0().flex().justify_center().px(px(EDGE)).child(div().w_full().max_w(px(WIDE)).child(side)))
            .into_any_element()
    }

    /// What the column of a page has: the sections of the settings, or the pages of what one keeps.
    fn places(&mut self, own: Own, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if own == Own::Settings {
            return self.settings_places(cx);
        }
        let p = self.palette;
        let one = |one: Own| side_row(one.name(), one.icon(), one.name(), one == own, &p).on_click(cx.listener(move |this, _, window, cx| if one != own { this.go(&one.url(), window, cx) })).into_any_element();
        [Own::History, Own::Bookmarks, Own::Downloads].map(one).into()
    }

    /// The page's title, and what it does with all it has.
    fn own_head(&self, own: Own, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let (any_history, any_over) = {
            let store = store(cx).read(cx);
            (!store.history.is_empty(), store.downloads.iter().any(|d| d.state != DownloadState::Running))
        };
        let title = div().flex_1().min_w_0().truncate().text_size(px(size::PAGE)).line_height(px(26.0)).font_weight(FontWeight::SEMIBOLD).child(own.name());
        div()
            .flex()
            .items_center()
            .pb(px(10.0))
            .gap(px(4.0))
            .child(title)
            .when(own == Own::History && any_history, |el| {
                el.child(plain("clear-history", "Clear…", &p).on_click(cx.listener(|this, _, window, cx| this.ask_clear(Clear::default(), window, cx))))
            })
            .when(own == Own::Bookmarks, |el| el.child(self.render_bookmark_files(cx)))
            .when(own == Own::Downloads, |el| {
                el.when(any_over, |el| {
                    el.child(plain("clear-downloads", "Clear the list", &p).on_click(cx.listener(|_, _, _, cx| {
                        store(cx).update(cx, |store, cx| {
                            store.forget_downloads(|_| true);
                            cx.notify();
                        });
                    })))
                })
                .child(tool("open-folder", "folder-open", "Open the folder", true, &p).on_click(cx.listener(|_, _, _, cx| {
                    let dir = store(cx).read(cx).downloads_dir();
                    cx.open_with_system(&dir);
                })))
            })
    }

    pub fn nothing(&self, name: &str, title: &'static str, words: &'static str) -> AnyElement {
        div().h(px(300.0)).child(empty(name, title, words, &self.palette)).into_any_element()
    }

    pub fn row(&self, id: ElementId, url: &str, title: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let title = if title.is_empty() { address::short(url) } else { title.to_owned() };
        let (go, aside) = (url.to_owned(), url.to_owned());
        row(id, false, &p)
            .group("row")
            .child(site_icon(store(cx).read(cx).icon(url), &address::host(url), 16.0, &p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_none().max_w(relative(0.64)).truncate().child(title))
                    .child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(address::short(url))),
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
        if store(cx).read(cx).downloads.iter().any(|download| download.fresh) {
            store(cx).update(cx, |store, _| store.downloads_seen());
        }
        let mut list = div().flex().flex_col().mx(px(-10.0));
        let mut day = String::new();
        for (n, this_day) in found {
            if this_day != day {
                list = list.child(heading(this_day.clone(), &p).px(px(10.0)).pt(px(if day.is_empty() { 4.0 } else { 20.0 })).pb(px(6.0)));
                day = this_day;
            }
            list = list.child(self.render_download(n, cx));
        }
        list.into_any_element()
    }
}

/// The whole width of the page, to scroll from anywhere on it; what is in it is in the middle.
pub fn column() -> Div {
    div().w_full().flex().justify_center().px(px(EDGE))
}

/// Beside the column at the left, if there is one.
pub fn in_column(narrow: bool) -> Div {
    div().w_full().max_w(px(WIDE)).when(!narrow, |el| el.pl(px(size::SIDE + GAP)))
}
