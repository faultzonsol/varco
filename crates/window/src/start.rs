//! A new tab: the sites one goes to most, and the tabs closed last.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::shell::Shell;
use crate::store::{Known, now, store};
use crate::ui::{icon, site_icon};
use crate::{address, brand};

const COLUMN: f32 = 700.0;

impl Shell {
    pub fn render_start(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let column = div().w_full().max_w(px(COLUMN)).px(px(24.0)).flex().flex_col();
        let mark = |size: f32| svg().path("own/mark.svg").flex_none().size(px(size)).text_color(p.accent);
        let page = div().id("start").size_full().overflow_y_scroll().flex().flex_col().items_center();
        if self.private {
            let line = |name: &'static str, words: &'static str| {
                div().flex().gap(px(12.0)).text_size(px(14.0)).line_height(px(21.0)).child(div().pt(px(2.0)).child(icon(name, 16.0, p.accent))).child(div().flex_1().min_w_0().text_color(p.muted).child(words))
            };
            return page
                .child(
                    column
                        .max_w(px(520.0))
                        .pt(px(110.0))
                        .gap(px(14.0))
                        .child(icon("eye-off", 34.0, p.accent))
                        .child(div().text_size(px(24.0)).font_weight(FontWeight::SEMIBOLD).child("You’re browsing privately"))
                        .child(line("check", "Pages you visit here aren’t saved in your history. Cookies and site data are deleted when you close your last private tab."))
                        .child(line("check", "Files you download and bookmarks you add are kept."))
                        .child(line("info", "You’re not anonymous. Websites, your internet provider, and whoever runs your network can still see your activity.")),
                )
                .into_any_element();
        }
        let (sites, icons, closed) = {
            let the_store = store(cx);
            let sites = often(the_store.read(cx).known.values());
            the_store.update(cx, |store, _| store.load_icons(sites.iter().map(|site| site.url.clone())));
            let icons: Vec<_> = sites.iter().map(|site| the_store.read(cx).icon(&site.url)).collect();
            (sites, icons, self.closed().take(4).cloned().collect::<Vec<_>>())
        };
        let title = |text: &'static str| div().pt(px(34.0)).pb(px(10.0)).text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(p.muted).child(text);
        let tiles: Vec<_> = sites
            .iter()
            .zip(icons)
            .enumerate()
            .map(|(n, (site, icon))| {
                let (url, middle) = (site.url.clone(), site.url.clone());
                let host = address::host(&site.url);
                let hover = p.hover;
                div()
                    .id(("site", n))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .flex_1()
                    .min_w_0()
                    .pt(px(20.0))
                    .pb(px(14.0))
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.card)
                    .hover(move |s| s.bg(hover))
                    .child(site_icon(icon, &host, 30.0, &p))
                    .child(div().w_full().px(px(8.0)).text_center().truncate().text_size(px(12.5)).child(host))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.follow(&url, event, window, cx)))
                    .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.follow(&middle, event, window, cx)))
            })
            .collect();
        // Four to a row; what is left of the last row stays empty.
        let mut tiles = tiles.into_iter();
        let mut rows: Vec<Div> = Vec::new();
        while tiles.len() > 0 {
            let row: Vec<_> = tiles.by_ref().take(4).collect();
            let missing = 4 - row.len();
            rows.push(div().flex().gap(px(12.0)).children(row).children((0..missing).map(|_| div().flex_1())));
        }
        let reopened: Vec<_> = closed
            .iter()
            .enumerate()
            .map(|(n, saved)| {
                let url = saved.url.clone();
                let hover = p.hover;
                let title = if saved.title.is_empty() { address::short(&saved.url) } else { saved.title.clone() };
                div()
                    .id(("closed", n))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .h(px(40.0))
                    // Its icon under the title, its plate a step out.
                    .mx(px(-12.0))
                    .px(px(12.0))
                    .rounded(px(10.0))
                    .hover(move |s| s.bg(hover))
                    .child(site_icon(store(cx).read(cx).icon(&url), &address::host(&url), 18.0, &p))
                    .child(div().flex_none().max_w(relative(0.6)).truncate().child(title))
                    .child(div().flex_1().min_w_0().truncate().text_color(p.muted).text_size(px(13.0)).child(address::short(&url)))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.follow(&url, event, window, cx)))
            })
            .collect();
        page.child(
            column
                .pt(px(72.0))
                .pb(px(40.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(12.0))
                        .child(mark(34.0))
                        .child(div().text_size(px(28.0)).font_weight(FontWeight::SEMIBOLD).child(brand::NAME)),
                )
                .when(sites.is_empty(), |el| {
                    el.child(
                        div()
                            .pt(px(30.0))
                            .text_center()
                            .text_size(px(14.0))
                            .text_color(p.muted)
                            .child("Search or enter an address above to get started. Sites you visit often will appear here."),
                    )
                })
                .when(!rows.is_empty(), |el| el.child(title("Most visited")).child(div().flex().flex_col().gap(px(12.0)).children(rows)))
                .when(!reopened.is_empty(), |el| el.child(title("Recently closed")).children(reopened)),
        )
        .into_any_element()
    }
}

/// The sites gone to most, one page each: the one most seen of it.
fn often<'a>(known: impl Iterator<Item = &'a Known>) -> Vec<Known> {
    let now = now();
    let weight = |k: &Known| k.visits as f32 / (1.0 + (now - k.last).max(0) as f32 / (86_400.0 * 14.0));
    let mut all: Vec<&Known> = known.filter(|k| k.visits > 0).collect();
    all.sort_by(|a, b| weight(b).total_cmp(&weight(a)).then_with(|| a.url.len().cmp(&b.url.len())));
    let mut sites: Vec<Known> = Vec::new();
    for known in all {
        if sites.len() == 8 {
            break;
        }
        if !sites.iter().any(|site| address::host(&site.url) == address::host(&known.url)) {
            sites.push(known.clone());
        }
    }
    sites
}
