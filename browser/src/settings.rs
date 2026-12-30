//! The settings: sections of lines, each a name, what it means, and its control. The search and
//! the list at the side are made from the same sections.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::actions::SHORTCUTS;
use crate::shell::{Clear, Edit, Panel, Shell};
use crate::store::{Appearance, Settings, TabLayout, store};
use crate::theme::size;
use crate::ui::{Reach as _, button, card, heading, icon, key, panel, segmented, setting, small, spinner, switch};
use crate::update::{self, Looking};
use crate::{address, brand};

const ENGINE: &str = if cfg!(feature = "engine") {
    "Built on the Servo engine. Open source, MPL 2.0."
} else if cfg!(feature = "native") {
    "Varco Engine preview. Local documents only. Open source, MPL 2.0."
} else {
    "Window preview with saved pictures. Open source, MPL 2.0."
};

struct Line {
    name: String,
    words: String,
    control: AnyElement,
    /// It takes the width under its name.
    under: bool,
}

struct Section {
    name: &'static str,
    lines: Vec<Line>,
}

fn line(name: impl Into<String>, words: impl Into<String>, control: impl IntoElement) -> Line {
    Line { name: name.into(), words: words.into(), control: control.into_any_element(), under: false }
}

fn under(name: &str, words: &str, control: impl IntoElement) -> Line {
    Line { under: true, ..line(name, words, control) }
}

type Listener = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

fn set(cx: &mut App, act: impl Fn(&mut Settings)) {
    store(cx).update(cx, |store, cx| {
        act(&mut store.settings);
        store.save_settings();
        cx.notify();
    });
}

fn change(act: impl Fn(&mut Settings) + 'static) -> Listener {
    Box::new(move |_, _, cx| set(cx, &act))
}

impl Shell {
    /// The names of the sections, under "Settings" at the side: a click scrolls to one.
    pub fn settings_places(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let shown = self.settings_shown(cx);
        shown
            .iter()
            .enumerate()
            .map(|(n, section)| {
                div()
                    .id(section.name)
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(30.0))
                    .ml(px(29.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .text_size(px(12.5))
                    .text_color(p.muted)
                    .hover(move |s| s.bg(p.hover).text_color(p.text))
                    .child(section.name)
                    .reach(&p)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sections.scroll_to_top_of_item(n);
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// The sections with what is looked for, and in them the lines with it.
    fn settings_shown(&mut self, cx: &mut Context<Self>) -> Vec<Section> {
        let look = self.look.read(cx).value().to_lowercase();
        let words: Vec<&str> = look.split_whitespace().collect();
        let mut sections = self.settings_sections(cx);
        for section in &mut sections {
            let name = section.name;
            section.lines.retain(|line| {
                let text = format!("{name} {} {}", line.name, line.words).to_lowercase();
                words.iter().all(|word| text.contains(word))
            });
        }
        sections.retain(|section| !section.lines.is_empty());
        sections
    }

    pub fn render_settings(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let sections = self.settings_shown(cx);
        if sections.is_empty() {
            return vec![self.nothing("search", "No matching settings", "Try another word, such as “tabs” or “cookies”")];
        }
        sections
            .into_iter()
            .map(|section| {
                let rows = section.lines.into_iter().map(|line| {
                    if !line.under {
                        return setting("", line.name, line.words, line.control, &p);
                    }
                    let words = div()
                        .child(line.name)
                        .when(!line.words.is_empty(), |el| el.child(div().text_size(px(size::SMALL)).text_color(p.muted).child(line.words)));
                    div().flex().flex_col().gap(px(10.0)).p(px(size::PAD)).child(words).child(line.control).into_any_element()
                });
                let card = card(rows, &p).text_size(px(size::TEXT));
                let title = heading(section.name, &p).pb(px(8.0)).px(px(4.0));
                div().child(title).child(card).into_any_element()
            })
            .collect()
    }

    fn settings_sections(&mut self, cx: &mut Context<Self>) -> Vec<Section> {
        let p = self.palette;
        let settings = store(cx).read(cx).settings.clone();
        let toggle = |id: &'static str, name: &'static str, on: bool, act: fn(&mut Settings)| switch(id, name, on, &p).on_click(change(act));
        let mut sections = Vec::new();

        // ---- the computer ----
        let mut general = Vec::new();
        if !cfg!(target_os = "macos") {
            general.extend(self.computer_lines(cx));
        }
        let start = segmented("start", &[("", "Last tabs"), ("", "New tab")], usize::from(!settings.restore), &p, |n, _, cx| set(cx, |s| s.restore = n == 0));
        general.push(line("On startup, open", "", start));
        sections.push(Section { name: "General", lines: general });

        // ---- how it looks ----
        let look = settings.appearance;
        const LOOKS: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];
        let at = LOOKS.iter().position(|one| *one == look).unwrap_or(0);
        let looks = segmented("look", &[("monitor", "System"), ("sun", "Light"), ("moon", "Dark")], at, &p, |n, _, cx| set(cx, |s| s.appearance = LOOKS[n]));
        let layouts = [
            (TabLayout::Compact, "Icons at the side", "The names open under the pointer"),
            (TabLayout::Expanded, "Names at the side", "Drag the edge for more room"),
            (TabLayout::Horizontal, "Across the top", "In the title bar"),
        ];
        let layouts = div().flex().gap(px(10.0)).children(layouts.map(|(layout, name, words)| {
            let on = settings.tab_layout == layout;
            div()
                .id(name)
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(10.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(if on { p.accent } else { p.line })
                .map(|el| if on { el.bg(p.wash) } else { el.hover(move |s| s.bg(p.hover)) })
                .child(self.layout_picture(layout))
                .child(div().child(div().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(name)).child(div().truncate().text_size(px(11.5)).text_color(p.muted).child(words)))
                .reach(&p)
                .on_click(change(move |s| s.tab_layout = layout))
        }));
        const ZOOMS: [f32; 5] = [0.9, 1.0, 1.1, 1.2, 1.5];
        let at = ZOOMS.iter().position(|step| (settings.zoom - step).abs() < 0.001).unwrap_or(1);
        let shell = cx.weak_entity();
        let zooms = segmented("zoom", &[("", "90%"), ("", "100%"), ("", "110%"), ("", "120%"), ("", "150%")], at, &p, move |n, _, cx| {
            store(cx).update(cx, |store, cx| {
                store.settings.zoom = ZOOMS[n];
                store.zooms.retain(|_, zoom| *zoom != ZOOMS[n]);
                store.save_settings();
                cx.notify();
            });
            let _ = shell.update(cx, |this, cx| this.apply_zoom(cx));
        });
        sections.push(Section {
            name: "Appearance",
            lines: vec![
                line("Theme", if self.private { "Private windows are always dark" } else { "" }, looks),
                under("Tabs", "", layouts),
                line("Bookmarks bar", "Under the address bar, in every window", toggle("bar", "Bookmarks bar", settings.bookmarks_bar, |s| s.bookmarks_bar = !s.bookmarks_bar)),
                line("Page zoom", "For sites you have not zoomed yourself", zooms),
            ],
        });
        sections.push(Section {
            name: "New tab",
            lines: vec![
                line("Shortcuts and most visited sites", "", toggle("start-sites", "Shortcuts and most visited sites", settings.start_sites, |s| s.start_sites = !s.start_sites)),
                line("Recently closed tabs", "", toggle("start-closed", "Recently closed tabs", settings.start_closed, |s| s.start_closed = !s.start_closed)),
            ],
        });

        // ---- searching ----
        let mut engines = div().flex().flex_col().mx(px(-8.0));
        let ours = address::SEARCH.len();
        for (n, engine) in address::engines(&settings.engines).into_iter().enumerate() {
            let on = settings.engine().name == engine.name;
            let (name, gone) = (engine.name.clone(), engine.name.clone());
            engines = engines.child(
                div()
                    .id(("engine", n))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .h(px(36.0))
                    .px(px(8.0))
                    .rounded(px(8.0))
                    .hover(move |s| s.bg(p.hover))
                    .child(div().flex().flex_none().items_center().justify_center().size(px(16.0)).rounded(px(8.0)).border_1().border_color(if on { p.accent } else { p.faint }).when(on, |el| el.child(div().size(px(8.0)).rounded(px(4.0)).bg(p.accent))))
                    .child(div().flex_1().min_w_0().truncate().when(on, |el| el.font_weight(FontWeight::MEDIUM)).child(engine.name))
                    .child(div().text_size(px(12.5)).text_color(p.muted).child(format!("@{}", engine.keyword)))
                    .child(div().w(px(24.0)).when(n >= ours, |el| {
                        el.child(small(("engine-gone", n), "trash", "Remove", &p).on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            store(cx).update(cx, |store, cx| {
                                store.settings.engines.retain(|engine| engine.name != gone);
                                store.save_settings();
                                cx.notify();
                            });
                        })))
                    }))
                    .reach(&p)
                    .on_click(change(move |s| s.search.clone_from(&name))),
            );
        }
        sections.push(Section {
            name: "Search",
            lines: vec![
                under("Search engine", "What you type is sent only when you press Enter. Type @ in the address bar to search one place: a site, your tabs, bookmarks or history.", engines),
                line("Your own search engine", "Any site with a search can be one", button("engine-add", "Add…", false, &p).on_click(cx.listener(|this, _, window, cx| this.edit(Edit::Engine, window, cx)))),
            ],
        });

        // ---- privacy ----
        let sites: Vec<(String, Vec<(String, bool)>)> = store(cx).read(cx).permissions.iter().map(|(origin, kinds)| (origin.clone(), kinds.iter().map(|(k, v)| (k.clone(), *v)).collect())).collect();
        let clear = button("clear", "Clear…", false, &p).on_click(cx.listener(|this, _, window, cx| this.ask_clear(Clear::default(), window, cx)));
        let clear_sites = button("clear-sites", "Clear…", false, &p).on_click(cx.listener(|this, _, window, cx| this.ask_clear(Clear { since: None, history: false, sites: true, ..Clear::default() }, window, cx)));
        let mut privacy = vec![
            line("Keep history", "The pages you visit, saved only on this device", toggle("keep", "Keep history", settings.keep_history, |s| s.keep_history = !s.keep_history)),
            line("Clear browsing data", "History, downloads, cookies and saved copies of pages", clear),
            line("Cookies and site data", "Clearing signs you out of most sites", clear_sites),
        ];
        for (origin, kinds) in sites {
            let rows = div().flex().flex_col().children(kinds.into_iter().map(|(kind, allow)| self.render_answer(origin.clone(), kind, allow, cx)));
            privacy.push(under(&address::host(&origin), "Permissions you gave or refused", rows));
        }
        sections.push(Section { name: "Privacy", lines: privacy });

        let folder = store(cx).read(cx).downloads_dir().display().to_string();
        let choose = button("folder", "Change…", false, &p).on_click(cx.listener(|_, _, _, cx| {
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
        }));
        sections.push(Section {
            name: "Downloads",
            lines: vec![
                line("Save files in", folder, choose),
                line("Ask where to save each file", "", toggle("ask", "Ask where to save each file", settings.ask_where, |s| s.ask_where = !s.ask_where)),
            ],
        });
        sections.push(Section { name: "Extensions", lines: self.extension_lines(&settings, cx) });
        sections.push(Section { name: "About", lines: self.about_lines(&settings, cx) });
        sections
    }

    /// The window with its tabs where `layout` puts them, in small.
    fn layout_picture(&self, layout: TabLayout) -> Div {
        let p = self.palette;
        let bar = |on: bool| div().rounded(px(2.0)).bg(if on { p.accent } else { p.faint.opacity(0.45) });
        let page = || div().flex_1().bg(p.page).p(px(7.0)).flex().flex_col().gap(px(4.0)).child(div().w(relative(0.5)).h(px(4.0)).rounded(px(2.0)).bg(p.line)).child(div().w(relative(0.85)).h(px(4.0)).rounded(px(2.0)).bg(p.line)).child(div().w(relative(0.7)).h(px(4.0)).rounded(px(2.0)).bg(p.line));
        let field = || div().flex_1().h(px(6.0)).rounded(px(3.0)).bg(p.line);
        let window = div().h(px(64.0)).rounded(px(6.0)).border_1().border_color(p.line).bg(p.bar).overflow_hidden().flex().flex_col();
        let side = |wide: f32| div().flex().flex_col().gap(px(4.0)).p(px(5.0)).children((0..3).map(|n| bar(n == 0).h(px(6.0)).w(px(wide))));
        match layout {
            TabLayout::Compact => window.child(div().flex().p(px(5.0)).child(field())).child(div().flex().flex_1().child(side(6.0)).child(page())),
            TabLayout::Expanded => window.child(div().flex().p(px(5.0)).child(field())).child(div().flex().flex_1().child(side(28.0)).child(page())),
            TabLayout::Horizontal => window.child(div().flex().gap(px(4.0)).px(px(5.0)).pt(px(5.0)).children((0..3).map(|n| bar(n == 0).h(px(6.0)).w(px(26.0))))).child(div().flex().p(px(5.0)).child(field())).child(div().flex().flex_1().child(page())),
        }
    }

    fn computer_lines(&mut self, cx: &mut Context<Self>) -> Vec<Line> {
        let p = self.palette;
        let (is_default, others, importing) = {
            let store = store(cx).read(cx);
            (store.is_default, store.others.clone(), store.importing.clone())
        };
        let make = |label: &'static str| button("default", label, false, &p).when(is_default.is_none(), |el| el.invisible()).on_click(cx.listener(|this, _, _, cx| this.make_default(cx)));
        let links = match is_default {
            Some(true) => line("Default browser", "Links in other programs open in Varco", icon("circle-check", 18.0, p.accent)),
            _ if cfg!(windows) => line("Default browser", "On the page that opens, make Varco your default browser", make("Open Windows settings")),
            _ => line("Default browser", "Links in other programs open in another browser", make("Make default")),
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
        vec![links, line("Bookmarks and history from another browser", "They are copied into Varco. Passwords and cookies stay where they are.", from_others)]
    }

    fn extension_lines(&mut self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Line> {
        let p = self.palette;
        let mut lines = Vec::new();
        for (index, extension) in store(cx).read(cx).extensions.iter().enumerate() {
            let id = extension.id.clone();
            let on = varco_extensions::network::enabled(&settings.extensions, &id);
            let description = if id == varco_extensions::ADBLOCK {
                "Blocks ad requests and hides ad slots in all windows. Reload open pages after changing.".to_owned()
            } else {
                format!("Local list · {id} · Can filter network requests in all windows")
            };
            let control = switch(("extension", index), extension.name.clone(), on, &p).on_click(cx.listener(move |_, _, _, cx| {
                store(cx).update(cx, |store, cx| {
                    store.toggle_extension(&id);
                    cx.notify();
                });
            }));
            lines.push(line(extension.name.clone(), description, control));
        }
        if cfg!(feature = "engine") {
            let control = div()
                .flex()
                .items_center()
                .gap(px(16.0))
                .when(!settings.volume.sites.is_empty(), |el| el.child(button("clear-volume", "Clear saved levels", false, &p).on_click(change(|s| s.volume.sites.clear()))))
                .child(switch("volume-enabled", "Volume Booster", settings.volume.enabled, &p).on_click(change(|s| s.volume.enabled = !s.volume.enabled)));
            lines.push(line("Volume Booster", "Louder or quieter for each tab: from the speaker beside the address while a page plays, or from the tab’s menu. Site levels stay on this device.", control));
        }
        let lists = div()
            .flex()
            .gap(px(8.0))
            .child(button("extensions-folder", "Open folder", false, &p).on_click(|_, _, cx| {
                let folder = crate::store::data_dir().join("extensions");
                if std::fs::create_dir_all(&folder).is_ok() {
                    cx.open_with_system(&folder);
                }
            }))
            .child(button("extensions-reload", "Reload lists", false, &p).on_click(cx.listener(|this, _, _, cx| {
                store(cx).update(cx, |store, cx| {
                    store.reload_extensions();
                    cx.notify();
                });
                this.notify("Filter lists reloaded".into(), cx);
            })));
        lines.push(line("Local filter lists", "Add a folder with a manifest and rules, then reload the lists.", lists));
        lines
    }

    fn about_lines(&mut self, settings: &Settings, cx: &mut Context<Self>) -> Vec<Line> {
        let p = self.palette;
        let (looked, looking) = {
            let store = store(cx).read(cx);
            (store.looked.clone(), store.looking)
        };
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
        let source = button("source", "Source code", false, &p).on_click(cx.listener(|this, _, window, cx| {
            this.open_tab(brand::SOURCE, 0, false, window, cx);
        }));
        vec![
            line(format!("{} {}", brand::NAME, brand::VERSION), ENGINE, source),
            line("Look for new versions", "Once a day, asks GitHub which one is the latest. Installs nothing by itself.", switch("updates", "Look for new versions", settings.updates == Some(true), &p).on_click(change(|s| s.updates = Some(s.updates != Some(true))))),
            line(state, words, look),
            line("Keyboard shortcuts", "", button("shortcuts", "Show", false, &p).on_click(cx.listener(|this, _, window, cx| this.open_panel(Panel::Keys, window, cx)))),
        ]
    }

    /// All the shortcuts, in two columns.
    pub fn render_keys(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let group = |(name, all): &(&'static str, &[(&'static str, &'static str)])| {
            let rows = all.iter().map(|(what, shortcut)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .min_h(px(28.0))
                    .child(div().flex_1().min_w_0().text_size(px(12.5)).child(*what))
                    .child(key(shortcut, &p))
            });
            div().flex().flex_col().child(div().pb(px(4.0)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child(*name)).children(rows)
        };
        let side = |groups: &[(&'static str, &[(&'static str, &'static str)])]| div().flex_1().min_w(px(270.0)).flex().flex_col().gap(px(18.0)).children(groups.iter().map(group));
        panel(&p)
            .w(px(760.0))
            .max_w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(px(22.0))
                    .pt(px(16.0))
                    .pb(px(10.0))
                    .child(div().flex_1().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child("Keyboard shortcuts"))
                    .child(small("keys-close", "x", "Close", &p).size(px(28.0)).on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx)))),
            )
            .child(div().id("keys").max_h(px(560.0)).overflow_y_scroll().px(px(22.0)).pb(px(22.0)).flex().flex_wrap().gap(px(32.0)).child(side(&SHORTCUTS[..2])).child(side(&SHORTCUTS[2..])))
    }
}
