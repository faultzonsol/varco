//! The browser's own pages: history, bookmarks, downloads, settings.

use chrono::{DateTime, Local, TimeZone as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_view::api::Command;

use crate::panels::switch;
use crate::shell::{Clearing, Own, Shell};
use crate::store::{Appearance, Settings, TabLayout, now, store};
use crate::ui::{button, danger, field, icon, rule, site_icon, small, spinner, tip};
use crate::update::{self, Looking};
use crate::{address, brand};

/// The visits shown at most: the search finds the others.
const MOST: usize = 400;
const SIDE: f32 = 220.0;
/// With less room than this, the navigation shows only icons.
const NARROW: f32 = 860.0;

const ENGINE: &str = if cfg!(feature = "engine") {
    "Built on the Servo engine. Open source, MPL 2.0."
} else if cfg!(feature = "native") {
    "Varco Engine preview. Local documents only. Open source, MPL 2.0."
} else {
    "Window preview with saved pictures. Open source, MPL 2.0."
};

impl Shell {
    pub fn render_own(&mut self, own: Own, width: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let narrow = width < px(NARROW);
        let side = Own::ALL.map(|one| {
            let hover = p.hover;
            div()
                .id(one.name())
                .flex()
                .items_center()
                .gap(px(12.0))
                .h(px(36.0))
                .px(px(12.0))
                .rounded(px(9.0))
                .text_size(px(13.5))
                .map(|el| if one == own { el.bg(p.wash).text_color(p.accent).font_weight(FontWeight::MEDIUM) } else { el.hover(move |s| s.bg(hover)) })
                .child(icon(one.icon(), 17.0, if one == own { p.accent } else { p.muted }))
                .map(|el| if narrow { el.tooltip(tip(one.name())) } else { el.child(one.name()) })
                .on_click(cx.listener(move |this, _, window, cx| this.go(&one.url(), window, cx)))
        });
        let searches = matches!(own, Own::History | Own::Bookmarks);
        let looking = self.look.read(cx).focus_handle(cx).is_focused(window);
        let content = match own {
            Own::History => self.render_history(cx),
            Own::Bookmarks => self.render_bookmarks(cx),
            Own::Downloads => self.render_all_downloads(cx),
            Own::Settings => self.render_settings(cx),
        };
        div()
            .size_full()
            .flex()
            .child(div().flex_none().w(px(if narrow { 60.0 } else { SIDE })).p(px(if narrow { 10.0 } else { 14.0 })).pt(px(26.0)).flex().flex_col().gap(px(2.0)).children(side))
            .child(
                div().id("own").flex_1().min_w_0().h_full().overflow_y_scroll().flex().flex_col().items_center().when(!narrow, |el| el.pr(px(SIDE / 2.0))).child(
                    div()
                        .w_full()
                        .max_w(px(800.0))
                        .px(px(if narrow { 16.0 } else { 28.0 }))
                        .pt(px(26.0))
                        .pb(px(60.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .h(px(36.0))
                                .mb(px(14.0))
                                .gap(px(10.0))
                                .child(div().flex_1().text_size(px(22.0)).font_weight(FontWeight::SEMIBOLD).child(own.name()))
                                .when(searches, |el| el.child(field(&self.look, Some("search"), looking, &p).min_w_0().w(px(if narrow { 190.0 } else { 270.0 }))))
                                .when(own == Own::History && !store(cx).read(cx).history.is_empty(), |el| el.child(self.clear(Clearing::History, cx))),
                        )
                        .child(content),
                ),
            )
            .into_any_element()
    }

    /// The button that deletes, and the one asked again before it does.
    fn clear(&self, what: Clearing, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let row = div().flex().flex_none().gap(px(8.0));
        if self.clearing != Some(what) {
            return row.child(button(("clear", what as usize), "Clear…", false, &p).on_click(cx.listener(move |this, _, _, cx| {
                this.clearing = Some(what);
                cx.notify();
            })));
        }
        // "Cancel" is where "Clear…" was: a double click there deletes nothing.
        row.flex_row_reverse().child(button("clear-no", "Cancel", false, &p).on_click(cx.listener(|this, _, _, cx| {
            this.clearing = None;
            cx.notify();
        })))
        .child(danger("clear-yes", if what == Clearing::History { "Clear history" } else { "Clear data" }, &p).on_click(cx.listener(move |this, _, _, cx| {
            this.clearing = None;
            match what {
                Clearing::History => store(cx).update(cx, |store, cx| {
                    store.forget(|_| true);
                    store.settings.volume.sites.clear();
                    store.save_settings();
                    cx.notify();
                }),
                Clearing::Sites => {
                    let _ = varco_view::send(Command::ClearData { cookies: true, storage: true, cache: true }, cx);
                }
            }
            cx.notify();
        })))
    }

    fn nothing(&self, name: &str, words: &'static str) -> AnyElement {
        let p = self.palette;
        div().pt(px(90.0)).flex().flex_col().items_center().gap(px(14.0)).child(icon(name, 32.0, p.faint)).child(div().text_size(px(14.0)).text_color(p.muted).child(words)).into_any_element()
    }

    fn row(&self, id: ElementId, url: &str, title: &str, cx: &mut Context<Self>) -> Stateful<Div> {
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
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.follow(&aside, event, window, cx)))
    }

    fn render_history(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let look = self.look.read(cx).value().to_lowercase();
        let visits: Vec<_> = {
            let store = store(cx).read(cx);
            let fits = |text: &str| text.to_lowercase().contains(look.trim());
            store.history.iter().rev().filter(|v| look.is_empty() || fits(&v.url) || fits(&v.title)).take(MOST).cloned().collect()
        };
        if visits.is_empty() {
            return self.nothing("history", if look.is_empty() { "Pages you visit will appear here" } else { "No matching pages" });
        }
        let icons: Vec<String> = visits.iter().map(|v| v.url.clone()).collect();
        store(cx).update(cx, |store, _| store.load_icons(icons));
        let mut list = div().flex().flex_col();
        let mut day = String::new();
        for (n, visit) in visits.iter().enumerate() {
            let at = Local.timestamp_opt(visit.at, 0).single().unwrap_or_default();
            let this_day = day_name(at);
            if this_day != day {
                list = list.child(div().px(px(12.0)).pt(px(if day.is_empty() { 4.0 } else { 26.0 })).pb(px(6.0)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(p.muted).child(this_day.clone()));
                day = this_day;
            }
            let (url, when) = (visit.url.clone(), visit.at);
            list = list.child(
                self.row(("visit", n).into(), &visit.url, &visit.title, cx)
                    .child(div().flex_none().text_size(px(12.5)).text_color(p.muted).child(at.format("%H:%M").to_string()))
                    .child(small("forget", "x", "Remove", &p).invisible().group_hover("row", |s| s.visible()).on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        store(cx).update(cx, |store, cx| {
                            store.forget(|v| v.url == url && v.at == when);
                            cx.notify();
                        });
                    }))),
            );
        }
        list.into_any_element()
    }

    fn render_bookmarks(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let look = self.look.read(cx).value().to_lowercase();
        let bookmarks: Vec<_> = {
            let store = store(cx).read(cx);
            let fits = |text: &str| text.to_lowercase().contains(look.trim());
            store.bookmarks.iter().filter(|b| look.is_empty() || fits(&b.url) || fits(&b.title)).cloned().collect()
        };
        if bookmarks.is_empty() {
            return self.nothing("star", if look.is_empty() { "Click the star in the address bar to bookmark a page" } else { "No matching bookmarks" });
        }
        let rows: Vec<_> = bookmarks
            .iter()
            .enumerate()
            .map(|(n, bookmark)| {
                let url = bookmark.url.clone();
                self.row(("bookmark", n).into(), &bookmark.url, &bookmark.title, cx).child(
                    small("remove", "trash", "Remove", &p).invisible().group_hover("row", |s| s.visible()).on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        store(cx).update(cx, |store, cx| {
                            store.toggle_bookmark(&url, "");
                            cx.notify();
                        });
                    })),
                )
            })
            .collect();
        div().flex().flex_col().children(rows).into_any_element()
    }

    fn render_all_downloads(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let n = store(cx).read(cx).downloads.len();
        if n == 0 {
            return self.nothing("download", "Files you download will appear here");
        }
        let rows: Vec<_> = (0..n).map(|n| self.render_download(n, cx)).collect();
        div().flex().flex_col().gap(px(2.0)).children(rows).into_any_element()
    }

    fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let settings = store(cx).read(cx).settings.clone();
        let change = |act: fn(&mut Settings)| {
            cx.listener(move |_: &mut Shell, _: &ClickEvent, _, cx| {
                store(cx).update(cx, |store, cx| {
                    act(&mut store.settings);
                    store.save_settings();
                    cx.notify();
                });
            })
        };
        let title = |text: &'static str| div().pt(px(26.0)).pb(px(8.0)).px(px(4.0)).text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(p.muted).child(text);
        let card = || div().flex().flex_col().px(px(16.0)).rounded(px(12.0)).border_1().border_color(p.line).bg(p.card);
        let line = |name: &'static str, words: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(16.0))
                .min_h(px(58.0))
                .py(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(px(13.5)).child(name))
                        .when(!words.is_empty(), |el| el.child(div().pt(px(2.0)).text_size(px(12.5)).text_color(p.muted).child(words))),
                )
        };
        let split = || rule(&p).my(px(0.0));
        let segment = |id: &'static str, name: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(7.0))
                .h(px(28.0))
                .px(px(11.0))
                .rounded(px(7.0))
                .text_size(px(12.5))
                .when(on, |el| el.bg(p.card).shadow_sm().font_weight(FontWeight::MEDIUM))
                .when(on && p.dark, |el| el.bg(p.pressed))
                .child(icon(name, 14.0, if on { p.accent } else { p.muted }))
                .child(label)
        };
        let look = settings.appearance;
        let looks = div()
            .flex()
            .p(px(3.0))
            .gap(px(2.0))
            .rounded(px(9.0))
            .bg(p.hover)
            .child(segment("look-system", "monitor", "System", look == Appearance::System).on_click(change(|s| s.appearance = Appearance::System)))
            .child(segment("look-light", "sun", "Light", look == Appearance::Light).on_click(change(|s| s.appearance = Appearance::Light)))
            .child(segment("look-dark", "moon", "Dark", look == Appearance::Dark).on_click(change(|s| s.appearance = Appearance::Dark)));
        let layout = settings.tab_layout;
        let layouts = div()
            .flex()
            .flex_wrap()
            .max_w_full()
            .p(px(3.0))
            .gap(px(2.0))
            .rounded(px(9.0))
            .bg(p.hover)
            .child(segment("tabs-compact", "chevron-left", "Compact", layout == TabLayout::Compact).on_click(change(|s| s.tab_layout = TabLayout::Compact)))
            .child(segment("tabs-expanded", "chevron-right", "Expanded", layout == TabLayout::Expanded).on_click(change(|s| s.tab_layout = TabLayout::Expanded)))
            .child(segment("tabs-horizontal", "panel-top", "Horizontal", layout == TabLayout::Horizontal).on_click(change(|s| s.tab_layout = TabLayout::Horizontal)));
        let engines = address::SEARCH.iter().map(|(name, _)| {
            let on = settings.search == *name;
            let (over, name) = (p.hover, *name);
            div()
                .id(name)
                .flex()
                .items_center()
                .gap(px(7.0))
                .h(px(32.0))
                .px(px(12.0))
                .rounded(px(9.0))
                .border_1()
                .border_color(if on { p.accent } else { p.line })
                .when(on, |el| el.bg(p.wash).text_color(p.accent).font_weight(FontWeight::MEDIUM))
                .when(!on, |el| el.hover(move |s| s.bg(over)))
                .child(name)
                .on_click(cx.listener(move |_, _, _, cx| {
                    store(cx).update(cx, |store, cx| {
                        store.settings.search = name.to_owned();
                        store.save_settings();
                        cx.notify();
                    });
                }))
        });
        let engines = div().flex().flex_wrap().gap(px(8.0)).pb(px(16.0)).children(engines);
        let folder = store(cx).read(cx).downloads_dir().display().to_string();
        let sites: Vec<(String, Vec<(String, bool)>)> =
            store(cx).read(cx).permissions.iter().map(|(origin, kinds)| (origin.clone(), kinds.iter().map(|(k, v)| (k.clone(), *v)).collect())).collect();
        let (is_default, others, importing, looked, looking) = {
            let store = store(cx).read(cx);
            (store.is_default, store.others.clone(), store.importing.clone(), store.looked.clone(), store.looking)
        };
        let from_others = if let Some(name) = importing {
            div().flex().items_center().gap(px(8.0)).child(spinner("importing", 15.0, p.accent)).child(div().text_size(px(12.5)).text_color(p.muted).child(format!("Copying from {name}…")))
        } else if others.is_empty() {
            div().text_size(px(12.5)).text_color(p.muted).child("No other browser found")
        } else {
            div().flex().flex_wrap().justify_end().gap(px(8.0)).max_w(relative(0.5)).children(others.into_iter().enumerate().map(|(n, from)| {
                button(("import", n), format!("From {}", from.name), false, &p).on_click(cx.listener(move |this, _, _, cx| this.import(from.clone(), cx)))
            }))
        };
        let links = match is_default {
            Some(true) => line("Default browser", "Links in other programs open in Varco").child(icon("circle-check", 18.0, p.accent)),
            _ if cfg!(windows) => line("Default browser", "On the page that opens, make Varco your default browser").child(button("default", "Open Windows settings", false, &p).on_click(cx.listener(|this, _, _, cx| this.make_default(cx)))),
            _ => line("Default browser", "Links in other programs open in another browser")
                .child(button("default", "Make default", false, &p).when(is_default.is_none(), |el| el.invisible()).on_click(cx.listener(|this, _, _, cx| this.make_default(cx)))),
        };
        let looks_for = switch("updates", settings.updates == Some(true), &p).on_click(change(|s| s.updates = Some(s.updates != Some(true))));
        let mut extensions = card();
        for (index, extension) in store(cx).read(cx).extensions.iter().enumerate() {
            let id = extension.id.clone();
            let on = varco_extensions::network::enabled(&settings.extensions, &id);
            let description = if id == varco_extensions::ADBLOCK {
                "Blocks ad requests and hides ad slots in all windows. Reload open pages after changing.".to_owned()
            } else {
                format!("Local list · {id} · Can filter network requests in all windows")
            };
            let control = switch(("extension", index), on, &p).on_click(cx.listener(move |_, _, _, cx| {
                store(cx).update(cx, |store, cx| {
                    store.toggle_extension(&id);
                    cx.notify();
                });
            }));
            extensions = extensions.when(index != 0, |el| el.child(split())).child(
                div().flex().items_center().gap(px(16.0)).min_h(px(58.0)).py(px(10.0))
                    .child(div().flex_1().min_w_0()
                        .child(div().text_size(px(13.5)).truncate().child(extension.name.clone()))
                        .child(div().pt(px(2.0)).text_size(px(12.5)).text_color(p.muted).child(description)))
                    .child(control),
            );
        }
        if cfg!(feature = "engine") {
            extensions = extensions.child(split()).child(
                line("Volume Booster", "Adjust each tab’s audio from the toolbar. Site levels stay on this device.")
                    .when(!settings.volume.sites.is_empty(), |el| el.child(
                        button("clear-volume", "Clear saved levels", false, &p).on_click(change(|s| s.volume.sites.clear())),
                    ))
                    .child(switch("volume-enabled", settings.volume.enabled, &p).on_click(change(|s| s.volume.enabled = !s.volume.enabled))),
            );
        }
        extensions = extensions.child(split()).child(
            line("Local filter lists", "Add a folder with a manifest and rules, then reload the lists.")
                .child(button("extensions-folder", "Open folder", false, &p).on_click(cx.listener(|_, _, _, cx| {
                    let folder = crate::store::data_dir().join("extensions");
                    if std::fs::create_dir_all(&folder).is_ok() {
                        cx.open_with_system(&folder);
                    }
                })))
                .child(button("extensions-reload", "Reload lists", false, &p).on_click(cx.listener(|_, _, _, cx| {
                    store(cx).update(cx, |store, cx| {
                        store.reload_extensions();
                        cx.notify();
                    });
                }))),
        );
        let newer = looked.newer().map(str::to_owned);
        let (state, words) = match looking {
            Looking::Failed => ("The latest version is not known", "GitHub did not answer"),
            _ if newer.is_some() => ("There is a newer version", "Its page says what is new, and has the downloads"),
            _ if looked.at > 0 => ("You have the latest version", ""),
            _ => ("Latest version", "Not looked up yet"),
        };
        let look = match newer {
            Some(newer) => button("newer", format!("See {} {newer}", brand::NAME), true, &p).on_click(cx.listener(|this, _, window, cx| this.open_newer(window, cx))),
            None => button("look-now", if looking == Looking::Now { "Looking…" } else { "Look now" }, false, &p).on_click(|_, _, cx| update::look_now(cx)),
        };
        div()
            .flex()
            .flex_col()
            .when(!cfg!(target_os = "macos"), |el| el.child(title("This computer").pt(px(4.0))).child(card().child(links).child(split()).child(
                line("Bookmarks and history from another browser", "They are copied into Varco. Passwords and cookies stay where they are.").child(from_others),
            )))
            .child(title("Appearance"))
            .child(
                card()
                    .child(line("Theme", "").child(looks))
                    .child(split())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .min_h(px(58.0))
                            .py(px(10.0))
                            .child(div().text_size(px(13.5)).child("Tab layout"))
                            .child(layouts),
                    )
                    .child(split())
                    .child(line("Show bookmarks bar", "").child(switch("bar", settings.bookmarks_bar, &p).on_click(change(|s| s.bookmarks_bar = !s.bookmarks_bar)))),
            )
            .child(title("Search"))
            .child(card().child(line("Search engine", "What you type is sent only when you press Enter")).child(engines))
            .child(title("Extensions"))
            .child(extensions)
            .child(title("Tabs and downloads"))
            .child(
                card()
                    .child(line("Reopen windows and tabs on startup", "").child(switch("restore", settings.restore, &p).on_click(change(|s| s.restore = !s.restore))))
                    .child(split())
                    .child(
                        line("Download location", "").child(div().min_w_0().max_w(px(300.0)).truncate().text_size(px(12.5)).text_color(p.muted).child(folder)).child(button("folder", "Change…", false, &p).on_click(cx.listener(
                            |_, _, _, cx| {
                                let asked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
                                cx.spawn(async move |_, cx| {
                                    if let Some(dir) = asked.await.ok().and_then(Result::ok).flatten().and_then(|dirs| dirs.into_iter().next()) {
                                        cx.update(|cx| {
                                            store(cx).update(cx, |store, cx| {
                                                store.settings.downloads = Some(dir);
                                                store.save_settings();
                                                cx.notify();
                                            })
                                        });
                                    }
                                })
                                .detach();
                            },
                        ))),
                    )
                    .child(split())
                    .child(line("Ask where to save each file", "").child(switch("ask", settings.ask_where, &p).on_click(change(|s| s.ask_where = !s.ask_where)))),
            )
            .child(title("Privacy"))
            .child(
                card()
                    .child(line("Browsing history", "Pages you’ve visited, saved only on this device").child(self.clear(Clearing::History, cx)))
                    .child(split())
                    .child(line("Cookies and site data", "Clearing signs you out of most sites").child(self.clear(Clearing::Sites, cx)))
            )
            .when(!sites.is_empty(), |el| el.child(title("Site permissions")).child(card().children(sites.into_iter().enumerate().flat_map(|(n, (origin, kinds))| {
                        let host = address::host(&origin);
                        let mut rows = if n > 0 { vec![split().into_any_element()] } else { vec![] };
                        rows.push(div().pt(px(12.0)).font_weight(FontWeight::MEDIUM).child(host).into_any_element());
                        rows.extend(kinds.into_iter().map(|(kind, allow)| self.render_answer(origin.clone(), kind, allow, cx)));
                        rows.push(div().h(px(8.0)).into_any_element());
                        rows
                    }))))
            .child(title("About"))
            .child(
                card()
                    .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .py(px(16.0))
                        .child(svg().path("own/mark.svg").flex_none().size(px(30.0)).text_color(p.accent))
                        .child(
                            div()
                                .flex_1()
                                .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child(format!("{} {}", brand::NAME, brand::VERSION)))
                                .child(div().pt(px(2.0)).text_size(px(12.5)).text_color(p.muted).child(ENGINE)),
                        )
                        .child(button("source", "Source code", false, &p).on_click(cx.listener(|this, _, window, cx| {
                            this.open_tab(brand::SOURCE, 0, false, window, cx);
                        }))),
                    )
                    .child(split())
                    .child(
                        line("Look for new versions", "Once a day, asks GitHub which one is the latest. Installs nothing by itself.")
                            .child(looks_for),
                    )
                    .child(split())
                    .child(line(state, words).child(look)),
            )
            .into_any_element()
    }
}

fn day_name(at: DateTime<Local>) -> String {
    let today = Local.timestamp_opt(now(), 0).single().unwrap_or_default().date_naive();
    match (today - at.date_naive()).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => at.format("%A, %B %-d, %Y").to_string(),
    }
}
