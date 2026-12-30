//! A new tab: the field, the person's own shortcuts and the sites one goes to most, and the tabs
//! closed last.

use std::time::Instant;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::shell::{Edit, Own, Panel, Shell};
use crate::store::{Bookmark, Known, ONCE_IN, now, store};
use crate::ui::{Reach as _, button, icon, quiet, rule, site_icon, small, spinner};
use crate::{address, brand, update};

const COLUMN: f32 = 720.0;
/// The tiles, the person's own and the others together.
const TILES: usize = 8;
const CLOSED: usize = 5;

/// A tile: one of the person's own by its place among them, or a site gone to most.
struct Tile {
    own: Option<usize>,
    url: String,
    title: String,
}

impl Shell {
    pub fn render_start(&mut self, width: Pixels, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let small_window = window.viewport_size().height < px(620.0);
        let column = div().w_full().max_w(px(COLUMN)).px(px(24.0)).pt(px(if small_window { 28.0 } else { 88.0 })).pb(px(40.0)).flex().flex_col();
        let mark = svg().path("own/mark.svg").flex_none().size(px(34.0)).text_color(p.accent);
        let name = if self.private { "Private browsing" } else { brand::NAME };
        let head = div().flex().items_center().justify_center().gap(px(12.0)).child(if self.private { icon("eye-off", 30.0, p.accent) } else { mark }).child(div().text_size(px(26.0)).font_weight(FontWeight::SEMIBOLD).child(name));
        let column = column.child(head).child(div().pt(px(26.0)).child(self.render_field(true, cx)));
        let page = div().id("start").size_full().overflow_y_scroll().flex().flex_col().items_center();
        if self.private {
            let line = |name: &'static str, words: &'static str| {
                div().flex().gap(px(12.0)).text_size(px(13.5)).line_height(px(20.0)).child(div().pt(px(2.0)).child(icon(name, 16.0, p.accent))).child(div().flex_1().min_w_0().text_color(p.muted).child(words))
            };
            let lines = div()
                .pt(px(34.0))
                .px(px(10.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(line("check", "Pages you visit here aren’t saved in your history. Cookies and site data are deleted when you close your last private tab, in any window."))
                .child(line("check", "Files you download and bookmarks you add are kept."))
                .child(line("info", "You’re not anonymous. Websites, your internet provider, and whoever runs your network can still see your activity."));
            return page.child(column.child(lines)).into_any_element();
        }
        let (shows_sites, shows_closed) = {
            let settings = &store(cx).read(cx).settings;
            (settings.start_sites, settings.start_closed)
        };
        let tiles = if shows_sites { self.tiles(cx) } else { Vec::new() };
        store(cx).update(cx, |store, _| store.load_icons(tiles.iter().map(|tile| tile.url.clone())));
        let empty = tiles.is_empty();
        let across = if width < px(560.0) { 2 } else { 4 };
        let mut cells: Vec<AnyElement> = tiles.into_iter().enumerate().map(|(n, tile)| self.render_tile(n, tile, cx)).collect();
        if shows_sites && cells.len() < TILES {
            cells.push(self.add_tile(cx));
        }
        // What is left of the last row stays empty.
        let mut cells = cells.into_iter();
        let mut rows: Vec<Div> = Vec::new();
        while cells.len() > 0 {
            let row: Vec<_> = cells.by_ref().take(across).collect();
            let missing = across - row.len();
            rows.push(div().flex().gap(px(12.0)).children(row).children((0..missing).map(|_| div().flex_1())));
        }
        let title = |text: &'static str| div().flex().items_center().pt(px(32.0)).pb(px(8.0)).child(div().flex_1().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(p.muted).child(text));
        let closed: Vec<_> = if shows_closed { self.closed().take(CLOSED).cloned().collect() } else { Vec::new() };
        store(cx).update(cx, |store, _| store.load_icons(closed.iter().map(|saved| saved.url.clone())));
        let last: usize = store(cx).read(cx).last.iter().map(|session| session.tabs.len()).sum();
        let closed: Vec<_> = closed.iter().enumerate().map(|(n, saved)| self.row(("closed", n).into(), &saved.url, &saved.title, cx).mx(px(-12.0))).collect();
        let offer = self.render_offer(cx);
        page.child(
            column
                .when(empty && shows_sites, |el| el.child(div().pt(px(20.0)).text_center().text_size(px(13.5)).text_color(p.muted).child("Sites you visit often will appear here.")))
                .when(!rows.is_empty(), |el| el.child(div().pt(px(30.0)).flex().flex_col().gap(px(12.0)).children(rows)))
                .when(last > 0, |el| {
                    let words = if last == 1 { "Reopen the tab of the last time".to_owned() } else { format!("Reopen the {last} tabs of the last time") };
                    el.child(div().pt(px(26.0)).flex().justify_center().child(button("last", words, false, &p).on_click(cx.listener(|this, _, _, cx| this.open_last(cx)))))
                })
                .when(!closed.is_empty(), |el| {
                    let all = small("all-history", "history", "Show history", &p).on_click(cx.listener(|this, _, window, cx| this.open_own(Own::History, window, cx)));
                    el.child(title("Recently closed").child(all)).children(closed)
                })
                .children(offer),
        )
        .into_any_element()
    }

    fn tiles(&self, cx: &App) -> Vec<Tile> {
        let store = store(cx).read(cx);
        let mut tiles: Vec<Tile> = store.start.pinned.iter().enumerate().map(|(n, b)| Tile { own: Some(n), url: b.url.clone(), title: b.title.clone() }).collect();
        for site in often(store.known.values()) {
            let host = address::host(&site.url);
            let there = store.start.hidden.contains(&host) || store.start.pinned.iter().any(|b| address::host(&b.url) == host);
            if tiles.len() < TILES && !there {
                tiles.push(Tile { own: None, title: site.title, url: site.url });
            }
        }
        tiles
    }

    fn render_tile(&self, n: usize, tile: Tile, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (url, middle) = (tile.url.clone(), tile.url.clone());
        let host = address::host(&tile.url);
        // One's own is called as one called it; the others by their site, with the page under it.
        let (name, more) = if tile.own.is_some() { (tile.title, host.clone()) } else { (host.clone(), tile.title) };
        let menu = move |this: &mut Self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>| this.open_panel(Panel::Shortcut { n, at }, window, cx);
        div()
            .id(("site", n))
            .group("tile")
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .flex_1()
            .min_w_0()
            .pt(px(18.0))
            .pb(px(12.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(p.line)
            .bg(p.card)
            .hover(move |s| s.border_color(p.faint.opacity(0.6)))
            .reach(&p)
            .child(site_icon(store(cx).read(cx).icon(&tile.url), &host, 28.0, &p))
            .child(div().w_full().pt(px(10.0)).px(px(10.0)).text_center().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(name))
            .child(div().w_full().h(px(17.0)).px(px(10.0)).text_center().truncate().text_size(px(11.5)).text_color(p.muted).child(more))
            .child(div().absolute().top(px(4.0)).right(px(4.0)).child(quiet(small(("tile-more", n), "ellipsis", "More", &p), "tile", &p).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                menu(this, event.position(), window, cx);
            }))))
            .when(tile.own.is_some(), |el| el.child(div().absolute().top(px(9.0)).left(px(9.0)).child(icon("pin", 11.0, p.faint))))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                menu(this, event.position, window, cx);
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.follow(&url, event, window, cx)))
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| if event.is_middle_click() { this.follow(&middle, event, window, cx) }))
            .into_any_element()
    }

    fn add_tile(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        div()
            .id("site-add")
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .flex_1()
            .min_w_0()
            .min_h(px(100.0))
            .rounded(px(12.0))
            .border_1()
            .border_dashed()
            .border_color(p.faint.opacity(0.5))
            .text_size(px(12.5))
            .text_color(p.muted)
            .hover(move |s| s.bg(p.hover))
            .reach(&p)
            .child(icon("plus", 18.0, p.muted))
            .child("Add shortcut")
            .on_click(cx.listener(|this, _, window, cx| this.edit(Edit::Shortcut(None), window, cx)))
            .into_any_element()
    }

    pub fn render_shortcut_menu(&mut self, n: usize, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let Tile { own, url, title } = self.tiles(cx).into_iter().nth(n)?;
        let host = address::host(&url);
        let menu = self.open_rows(&url, cx).child(rule(&p));
        let pinned = move |cx: &mut Context<Self>, act: &dyn Fn(&mut Vec<Bookmark>)| store(cx).update(cx, |store, cx| {
            act(&mut store.start.pinned);
            store.save_start();
            cx.notify();
        });
        Some(match own {
            Some(at) => menu
                .child(self.item("s-edit", "pencil", "Edit…", "", cx, move |this, window, cx| this.edit(Edit::Shortcut(Some(at)), window, cx)))
                .when(at > 0, |el| el.child(self.item("s-left", "arrow-left", "Move back", "", cx, move |_, _, cx| pinned(cx, &|all| all.swap(at, at - 1)))))
                .child(self.item("s-gone", "trash", "Remove", "", cx, move |_, _, cx| pinned(cx, &|all| {
                    all.remove(at);
                }))),
            None => menu
                .child(self.item("s-keep", "pin", "Keep here", "", cx, move |_, _, cx| {
                    let name = if title.is_empty() { address::host(&url) } else { title.clone() };
                    pinned(cx, &|all| all.push(Bookmark { url: url.clone(), title: name.clone(), folder: String::new() }));
                }))
                .child(self.item("s-hide", "x", "Don’t show this site", "", cx, move |this, _, cx| {
                    let hide = |host: String, on: bool, cx: &mut App| store(cx).update(cx, |store, cx| {
                        store.start.hidden.retain(|one| *one != host);
                        if on {
                            store.start.hidden.push(host);
                        }
                        store.save_start();
                        cx.notify();
                    });
                    let back = host.clone();
                    hide(host.clone(), true, cx);
                    this.offer(format!("{host} won’t be shown here"), "Undo", move |_, _, cx| hide(back.clone(), false, cx), cx);
                })),
        })
    }
}

impl Shell {
    /// What a person who is new here is asked, one thing at a time and each only once.
    fn render_offer(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let (others, first, importing, offer_import, unasked) = {
            let store = store(cx).read(cx);
            let left: Vec<_> = store.others.iter().filter(|other| !store.imported.contains(&other.name)).cloned().collect();
            (left, store.imported.is_empty(), store.importing.clone(), store.offer_import, store.settings.updates.is_none())
        };
        let card = |name: &str, title: &'static str, words: &'static str, buttons: Div| {
            div().mt(px(32.0)).flex().gap(px(14.0)).p(px(18.0)).rounded(px(14.0)).border_1().border_color(p.line).bg(p.card).child(div().pt(px(1.0)).child(icon(name, 18.0, p.accent))).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().pt(px(4.0)).text_size(px(13.0)).line_height(px(19.0)).text_color(p.muted).child(words))
                    .child(buttons),
            )
        };
        let buttons = || div().pt(px(14.0)).flex().flex_wrap().gap(px(8.0));
        if offer_import {
            let row = match importing {
                Some(name) => buttons().items_center().h(px(46.0)).child(spinner("importing", 16.0, p.accent)).child(div().text_size(px(13.0)).child(format!("Copying from {name}…"))),
                None => buttons()
                    .children(others.into_iter().enumerate().map(|(n, from)| {
                        button(("import", n), format!("From {}", from.name), n == 0, &p).on_click(cx.listener(move |this, _, _, cx| this.import(from.clone(), cx)))
                    }))
                    .child(button("import-no", if first { "No, thanks" } else { "Done" }, false, &p).on_click(cx.listener(|this, _, _, cx| {
                        this.popped = Instant::now();
                        store(cx).update(cx, |store, cx| {
                            store.offer_import = false;
                            cx.notify();
                        });
                    }))),
            };
            let words = "They are copied into Varco, on this computer. Passwords and cookies stay where they are.";
            return Some(card("bookmark", "Bring your bookmarks and history", words, row));
        }
        unasked.then(|| {
            let answer = |yes: bool| {
                cx.listener(move |this: &mut Shell, _: &ClickEvent, _, cx| {
                    // The second click of two on the card that was here before.
                    if this.popped.elapsed() < ONCE_IN {
                        return;
                    }
                    store(cx).update(cx, |store, cx| {
                        store.settings.updates = Some(yes);
                        store.save_settings();
                        cx.notify();
                    });
                    if yes {
                        update::look_now(cx);
                    }
                })
            };
            let words = "Once a day Varco would ask GitHub which version is the latest. GitHub sees your internet address, and nothing else about you. Nothing is installed by itself.";
            let no = button("updates-no", "No, thanks", false, &p).on_click(answer(false));
            card("rocket", "Look for new versions?", words, buttons().child(button("updates-yes", "Yes, look", true, &p).on_click(answer(true))).child(no))
        })
    }
}

/// The sites gone to most, one page each: the one most seen of it. More than there are tiles, as
/// some may be hidden.
fn often<'a>(known: impl Iterator<Item = &'a Known>) -> Vec<Known> {
    let now = now();
    let weight = |k: &Known| k.visits as f32 / (1.0 + (now - k.last).max(0) as f32 / (86_400.0 * 14.0));
    let mut all: Vec<&Known> = known.filter(|k| k.visits > 0).collect();
    all.sort_by(|a, b| weight(b).total_cmp(&weight(a)).then_with(|| a.url.len().cmp(&b.url.len())));
    let mut sites: Vec<Known> = Vec::new();
    for known in all {
        if sites.len() == TILES * 3 {
            break;
        }
        if !sites.iter().any(|site| address::host(&site.url) == address::host(&known.url)) {
            sites.push(known.clone());
        }
    }
    sites
}
