//! The page of the history, and the dialog that deletes what was left behind while browsing.

use std::collections::HashSet;
use std::rc::Rc;

use chrono::{DateTime, Local, TimeZone as _};
use gpui_kit::*;
use varco_view::api::Command;

use crate::own::{column, in_column};
use crate::shell::{Clear, Panel, Shell};
use crate::store::{Visit, now, store};
use crate::ui::{button, danger, panel, quiet, segmented, small, switch};

const DAY: i64 = 86_400;

/// A line of the page: a day, or a page seen on it.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Day(String),
    Visit(Visit),
}

/// The lines for what is looked for, made again only when that or the history changes.
#[derive(Default)]
pub struct Rows {
    of: Option<(u64, String, String)>,
    rows: Rc<Vec<Row>>,
    pub scroll: UniformListScrollHandle,
}

/// The last visit first. A page seen many times in a day is there once, when it was seen last.
fn rows(history: &[Visit], look: &str, day_of: impl Fn(i64) -> String) -> Vec<Row> {
    let words: Vec<&str> = look.split_whitespace().collect();
    let mut rows = Vec::new();
    let mut day = String::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for visit in history.iter().rev() {
        if !words.is_empty() {
            let text = format!("{} {}", visit.title, visit.url).to_lowercase();
            if !words.iter().all(|word| text.contains(word)) {
                continue;
            }
        }
        let this_day = day_of(visit.at);
        if this_day != day {
            rows.push(Row::Day(this_day.clone()));
            seen.clear();
            day = this_day;
        }
        if seen.insert(&visit.url) {
            rows.push(Row::Visit(visit.clone()));
        }
    }
    rows
}

fn local(at: i64) -> DateTime<Local> {
    Local.timestamp_opt(at, 0).single().unwrap_or_default()
}

pub fn day_name(at: i64) -> String {
    let (at, today) = (local(at), local(now()).date_naive());
    match (today - at.date_naive()).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => at.format("%A, %B %-d, %Y").to_string(),
    }
}

impl Shell {
    pub fn render_history(&mut self, narrow: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = self.look.read(cx).value().trim().to_lowercase();
        let of = (store(cx).read(cx).history_count, look.clone(), day_name(now()));
        if self.history.of.as_ref() != Some(&of) {
            self.history.rows = Rc::new(rows(&store(cx).read(cx).history, &look, day_name));
            self.history.of = Some(of);
        }
        if self.history.rows.is_empty() {
            let keeps = store(cx).read(cx).settings.keep_history;
            return vec![match (look.is_empty(), keeps) {
                (false, _) => self.nothing("search", "No matching pages", "Try part of a title or an address"),
                (true, true) => self.nothing("history", "No history yet", "Pages you visit will appear here"),
                (true, false) => self.nothing("history", "Varco is not keeping your history", "You can change this in Settings, under Privacy"),
            }];
        }
        let rows = self.history.rows.clone();
        let list = uniform_list("history", rows.len(), cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
            let shown = &rows[range.start.min(rows.len())..range.end.min(rows.len())];
            store(cx).update(cx, |store, _| store.load_icons(shown.iter().filter_map(|row| if let Row::Visit(visit) = row { Some(visit.url.clone()) } else { None })));
            shown.iter().enumerate().map(|(n, row)| column(narrow).child(in_column(narrow).child(this.history_row(range.start + n, row, cx)))).collect::<Vec<_>>()
        }))
        .track_scroll(&self.history.scroll)
        .flex_1()
        .min_h_0()
        .pb(px(24.0));
        vec![list.into_any_element()]
    }

    fn history_row(&self, n: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        match row {
            Row::Day(day) => div().flex().items_end().h(px(42.0)).px(px(12.0)).pb(px(8.0)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(p.muted).child(day.clone()).into_any_element(),
            Row::Visit(visit) => {
                let (url, day) = (visit.url.clone(), local(visit.at).date_naive());
                self.row(("visit", n).into(), &visit.url, &visit.title, cx)
                    .child(div().flex_none().text_size(px(12.5)).text_color(p.muted).child(local(visit.at).format("%H:%M").to_string()))
                    .child(quiet(small("forget", "x", "Remove", &p), "row", &p).on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        store(cx).update(cx, |store, cx| {
                            // The line stands for all the times of that day.
                            store.forget(|v| v.url == url && local(v.at).date_naive() == day);
                            cx.notify();
                        });
                    })))
                    .into_any_element()
            }
        }
    }

    // ---- deleting ----

    /// Asks what to delete, with `clear` already chosen.
    pub fn ask_clear(&mut self, clear: Clear, window: &mut Window, cx: &mut Context<Self>) {
        self.clear = clear;
        self.open_panel(Panel::Clear, window, cx);
    }

    pub fn render_clear(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let clear = self.clear;
        const SINCE: [Option<i64>; 4] = [Some(3600), Some(DAY), Some(7 * DAY), None];
        let at = SINCE.iter().position(|since| *since == clear.since).unwrap_or(0);
        let shell = cx.weak_entity();
        let since = segmented("clear-since", &[("", "Last hour"), ("", "Last day"), ("", "Last week"), ("", "All time")], at, &p, move |n, _, cx| {
            let _ = shell.update(cx, |this, cx| {
                this.clear.since = SINCE[n];
                cx.notify();
            });
        });
        let line = |id: &'static str, name: &'static str, words: &'static str, on: bool, flip: fn(&mut Clear)| {
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .min_h(px(46.0))
                .child(div().flex_1().min_w_0().child(div().text_size(px(13.5)).child(name)).child(div().text_size(px(12.0)).text_color(p.muted).child(words)))
                .child(switch(id, name, on, &p).on_click(cx.listener(move |this, _, _, cx| {
                    flip(&mut this.clear);
                    cx.notify();
                })))
        };
        let any = clear.history || clear.downloads || clear.sites || clear.cache;
        panel(&p)
            .w(px(460.0))
            .max_w_full()
            .p(px(20.0))
            .gap(px(12.0))
            .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child("Clear browsing data"))
            .child(div().flex().child(since))
            .child(line("c-history", "Browsing history", "The pages you visited, with the zoom and volume of their sites", clear.history, |c| c.history = !c.history))
            .child(line("c-downloads", "List of downloads", "The files stay where they are", clear.downloads, |c| c.downloads = !c.downloads))
            .child(line("c-sites", "Cookies and site data", "Of all time. Signs you out of most sites", clear.sites, |c| c.sites = !c.sites))
            .child(line("c-cache", "Saved copies of pages", "Of all time. Sites may load slower the next time", clear.cache, |c| c.cache = !c.cache))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(button("clear-no", "Cancel", false, &p).on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx))))
                    .child(if any { danger("clear-yes", "Clear", &p).on_click(cx.listener(|this, _, window, cx| this.clear_now(window, cx))) } else { button("clear-none", "Clear", false, &p).opacity(0.5) }),
            )
    }

    fn clear_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let clear = self.clear;
        let from = clear.since.map_or(i64::MIN, |since| now() - since);
        store(cx).update(cx, |store, cx| {
            if clear.history {
                if clear.since.is_none() { store.forget_all() } else { store.forget(|visit| visit.at >= from) }
            }
            if clear.downloads {
                store.forget_downloads(|download| download.at >= from);
            }
            cx.notify();
        });
        if clear.history {
            self.forget_closed(clear.since.is_none(), cx);
        }
        if clear.sites || clear.cache {
            let _ = varco_view::send(Command::ClearData { cookies: clear.sites, storage: clear.sites, cache: clear.cache }, cx);
        }
        self.close_panel(window, cx);
        self.notify("Browsing data cleared".into(), cx);
    }

    /// The tabs closed whose page was forgotten, or all, are not offered again in any window.
    fn forget_closed(&mut self, all: bool, cx: &mut Context<Self>) {
        let known: HashSet<String> = if all { HashSet::new() } else { store(cx).read(cx).known.keys().cloned().collect() };
        self.keep_closed(&known);
        let me = cx.entity_id();
        let others: Vec<_> = store(cx).read(cx).shells.iter().filter(|(shell, _)| shell.entity_id() != me).cloned().collect();
        for (shell, _) in others {
            let _ = shell.update(cx, |shell, cx| {
                if !shell.private {
                    shell.keep_closed(&known);
                    cx.notify();
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_page_is_there_once_a_day() {
        let visit = |url: &str, title: &str, at| Visit { url: url.into(), title: title.into(), at };
        let history = [visit("https://a.org/", "Old", 5), visit("https://a.org/", "Arch", 11), visit("https://b.org/", "Bridge", 12), visit("https://a.org/", "Arch", 13)];
        let day = |at: i64| format!("day {}", at / 10);
        let all = rows(&history, "", day);
        assert_eq!(all, [Row::Day("day 1".into()), Row::Visit(history[3].clone()), Row::Visit(history[2].clone()), Row::Day("day 0".into()), Row::Visit(history[0].clone())]);
        assert_eq!(rows(&history, "bridge b.org", day), [Row::Day("day 1".into()), Row::Visit(history[2].clone())]);
        assert!(rows(&history, "nothing", day).is_empty());
    }
}
