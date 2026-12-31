//! A new tab: the field, the person's own shortcuts and the sites one goes to most, and the tabs
//! closed last.

use std::time::Instant;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::menu;

use crate::shell::{Edit, Shell, item};
use crate::store::{Bookmark, Known, ONCE_IN, now, store};
use crate::theme::size;
use crate::toolbar::FIELD_MOST;
use crate::ui::{Reach as _, button, heading, icon, plain, site_icon, spinner, tip};
use crate::{address, brand, update};

/// The tiles, the person's own and the others together.
const TILES: usize = 8;
const TILE: f32 = 92.0;
const CLOSED: usize = 3;

/// A tile: one of the person's own by its place among them, or a site gone to most.
struct Tile {
    own: Option<usize>,
    url: String,
    title: String,
}

impl Shell {
    pub fn render_start(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        // A little over the middle, where the eye is.
        let above = (crate::frame::place(window).size.height.as_f32() * 0.236).clamp(24.0, 260.0);
        let page = div().id("start").size_full().overflow_y_scroll().flex().flex_col().items_center().px(px(20.0)).pt(px(above)).pb(px(24.0));
        let page = page.child(div().w_full().flex().flex_none().justify_center().child(self.render_field(window, cx)));
        // What is found is under the field: the sites would look out at its sides.
        if !self.suggestions.is_empty() {
            return page.into_any_element();
        }
        let column = || div().flex_none().w_full().max_w(px(FIELD_MOST)).flex().flex_col();
        if self.private {
            let lines = [
                "Pages you visit here aren’t saved in your history. Cookies and site data are deleted when you close your last private tab, in any window.",
                "Files you download and bookmarks you add are kept.",
                "You’re not anonymous. Websites, your internet provider, and whoever runs your network can still see your activity.",
            ];
            let title = div().flex().items_center().gap(px(10.0)).font_weight(FontWeight::MEDIUM).child(icon("eye-off", 16.0, p.accent)).child("Private window");
            return page.child(column().pt(px(32.0)).px(px(16.0)).gap(px(8.0)).child(title).children(lines.map(|line| div().pl(px(26.0)).text_color(p.muted).child(line)))).into_any_element();
        }
        let (shows_sites, shows_closed) = {
            let settings = &store(cx).read(cx).settings;
            (settings.start_sites, settings.start_closed)
        };
        let tiles = if shows_sites { self.tiles(cx) } else { Vec::new() };
        store(cx).update(cx, |store, _| store.load_icons(tiles.iter().map(|tile| tile.url.clone())));
        // One's own is called as one called it; the others by their site.
        let names: Vec<String> = tiles.iter().map(|tile| if tile.own.is_some() { tile.title.clone() } else { site_name(&address::host(&tile.url)) }).collect();
        let mut cells: Vec<AnyElement> = tiles.into_iter().zip(&names).enumerate().map(|(n, (tile, name))| {
            let alone = names.iter().filter(|other| *other == name).count() == 1;
            self.render_tile(n, if alone { name.clone() } else { address::host(&tile.url) }, tile, cx)
        }).collect();
        if shows_sites && cells.len() < TILES {
            cells.push(self.add_tile(cx));
        }
        let closed: Vec<_> = if shows_closed { self.closed().take(CLOSED).cloned().collect() } else { Vec::new() };
        store(cx).update(cx, |store, _| store.load_icons(closed.iter().map(|saved| saved.url.clone())));
        let last: usize = store(cx).read(cx).last.iter().map(|session| session.tabs.len()).sum();
        let closed: Vec<_> = closed.iter().enumerate().map(|(n, saved)| self.row(("closed", n).into(), &saved.url, &saved.title, cx)).collect();
        let offer = self.render_offer(cx);
        page.when(!cells.is_empty(), |el| el.child(div().flex_none().w_full().max_w(px(TILE * TILES as f32)).pt(px(36.0)).flex().flex_wrap().justify_center().children(cells)))
            .when(last > 0, |el| {
                let words = if last == 1 { "Reopen the tab of the last time".to_owned() } else { format!("Reopen the {last} tabs of the last time") };
                let glyph = icon("history", 16.0, p.muted).into_any_element();
                el.child(div().flex_none().pt(px(28.0)).child(plain("last", words, &p).flex_row_reverse().child(glyph).on_click(cx.listener(|this, _, _, cx| this.open_last(cx)))))
            })
            .when(!closed.is_empty(), |el| el.child(column().pt(px(28.0)).child(heading("Recently closed", &p).px(px(10.0)).pb(px(6.0))).children(closed)))
            .children(offer.map(|offer| column().pt(px(32.0)).child(offer)))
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

    fn render_tile(&self, n: usize, name: String, tile: Tile, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (url, middle) = (tile.url.clone(), tile.url.clone());
        let host = address::host(&tile.url);
        let words = if tile.title.is_empty() { host.clone() } else { format!("{}  {host}", tile.title) };
        self.tile(("site", n), name, cx)
            .child(site_icon(store(cx).read(cx).icon(&tile.url), &host, 28.0, &p))
            .tooltip(tip(words))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                menu::show(this.tile_menu(n, cx), event.position, window, cx);
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.follow(&url, event, window, cx)))
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| if event.is_middle_click() { this.follow(&middle, event, window, cx) }))
            .into_any_element()
    }

    fn add_tile(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        self.tile("site-add", "Add".to_owned(), cx)
            .child(div().flex().items_center().justify_center().size(px(28.0)).rounded(px(size::RADIUS)).bg(p.field).child(icon("plus", 16.0, p.muted)))
            .on_click(cx.listener(|this, _, window, cx| this.edit(Edit::Shortcut(None), window, cx)))
            .into_any_element()
    }

    /// A tile with its name: its picture goes over it.
    fn tile(&self, id: impl Into<ElementId>, name: String, _: &App) -> Stateful<Div> {
        let p = self.palette;
        div()
            .id(id)
            .flex()
            .flex_none()
            .flex_col_reverse()
            .items_center()
            .gap(px(8.0))
            .w(px(TILE))
            .py(px(12.0))
            .px(px(6.0))
            .rounded(px(size::RADIUS))
            .hover(move |s| s.bg(p.hover))
            .reach(&p)
            .child(div().w_full().text_center().truncate().text_size(px(size::SMALL)).line_height(px(16.0)).text_color(p.muted).child(name))
    }

    fn tile_menu(&self, n: usize, cx: &mut Context<Self>) -> Vec<Option<menu::Row>> {
        let Some(Tile { own, url, title }) = self.tiles(cx).into_iter().nth(n) else { return Vec::new() };
        let host = address::host(&url);
        let mut rows = self.open_rows(&url, cx);
        rows.push(None);
        let pinned = move |cx: &mut Context<Self>, act: &dyn Fn(&mut Vec<Bookmark>)| store(cx).update(cx, |store, cx| {
            act(&mut store.start.pinned);
            store.save_start();
            cx.notify();
        });
        match own {
            Some(at) => {
                rows.push(item("pencil", "Edit…", "", cx, move |this, window, cx| this.edit(Edit::Shortcut(Some(at)), window, cx)));
                if at > 0 {
                    rows.push(item("arrow-left", "Move back", "", cx, move |_, _, cx| pinned(cx, &|all| all.swap(at, at - 1))));
                }
                rows.push(item("trash", "Remove", "", cx, move |_, _, cx| pinned(cx, &|all| {
                    all.remove(at);
                })));
            }
            None => {
                rows.push(item("pin", "Keep here", "", cx, move |_, _, cx| {
                    let name = if title.is_empty() { address::host(&url) } else { title.clone() };
                    pinned(cx, &|all| all.push(Bookmark { url: url.clone(), title: name.clone(), folder: String::new() }));
                }));
                rows.push(item("x", "Don’t show this site", "", cx, move |this, _, cx| {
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
                }));
            }
        }
        rows.push(item("plus", "Add shortcut…", "", cx, |this, window, cx| this.edit(Edit::Shortcut(None), window, cx)));
        rows
    }

    /// What a person who is new here is asked, one thing at a time and each only once.
    fn render_offer(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let (others, first, importing, offer_import, unasked) = {
            let store = store(cx).read(cx);
            let left: Vec<_> = store.others.iter().filter(|other| !store.imported.contains(&other.name)).cloned().collect();
            (left, store.imported.is_empty(), store.importing.clone(), store.offer_import, store.settings.updates.is_none())
        };
        let card = |title: &'static str, words: &'static str, buttons: Div| {
            div()
                .p(px(16.0))
                .rounded(px(size::FLOAT))
                .bg(p.field)
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(div().text_color(p.muted).child(words))
                .child(buttons.pt(px(12.0)).flex().flex_wrap().items_center().gap(px(size::GAP)))
        };
        if offer_import {
            let row = match importing {
                Some(name) => div().h(px(42.0)).child(spinner("importing", 16.0, p.muted)).child(format!("Copying from {name}…")),
                None => div()
                    .children(others.into_iter().enumerate().map(|(n, from)| {
                        button(("import", n), format!("From {}", from.name), false, &p).on_click(cx.listener(move |this, _, _, cx| this.import(from.clone(), cx)))
                    }))
                    .child(plain("import-no", if first { "No, thanks" } else { "Done" }, &p).on_click(cx.listener(|this, _, _, cx| {
                        this.popped = Instant::now();
                        store(cx).update(cx, |store, cx| {
                            store.offer_import = false;
                            cx.notify();
                        });
                    }))),
            };
            let words = "They are copied into Varco, on this computer. Passwords and cookies stay where they are.";
            return Some(card("Bring your bookmarks and history", words, row));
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
            let no = plain("updates-no", "No, thanks", &p).on_click(answer(false));
            card("Look for new versions?", words, div().child(button("updates-yes", "Yes, look", false, &p).on_click(answer(true))).child(no))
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

/// What a site is called for short: `Wikipedia` for `en.wikipedia.org`.
fn site_name(host: &str) -> String {
    let parts: Vec<&str> = host.split('.').filter(|part| *part != "www").collect();
    let Some((_, before)) = parts.split_last().filter(|(end, before)| !before.is_empty() && !end.chars().all(|c| c.is_ascii_digit())) else { return host.to_owned() };
    // The longest, as `bbc` in `bbc.co.uk`; of two the last, which is whose the site is.
    let name = before.iter().max_by_key(|part| part.chars().count()).copied().unwrap_or(host);
    if name.starts_with("xn--") {
        return host.to_owned();
    }
    let mut letters = name.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    #[test]
    fn a_site_has_a_short_name() {
        let names = [("en.wikipedia.org", "Wikipedia"), ("www.bbc.co.uk", "Bbc"), ("docs.lumen.example", "Lumen"), ("localhost:8080", "localhost:8080"), ("192.168.1.20", "192.168.1.20"), ("x.com", "X")];
        for (host, name) in names {
            assert_eq!(super::site_name(host), name);
        }
    }
}
