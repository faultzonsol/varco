//! The settings: sections of lines, each a name, what it means, and its control. The search and
//! the list at the side are made from the same sections.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::actions::SHORTCUTS;
use crate::shell::{Clear, Edit, Panel, Shell};
use crate::store::{Appearance, Settings, TabLayout, store};
use crate::theme::size;
use crate::ui::{button, choice, group, icon, key, panel, row, setting, small, spinner, switch, veil};
use crate::update::{self, Looking};
use crate::{address, brand};

const ENGINE: &str = if cfg!(feature = "engine") {
    "Built on the Servo engine. Open source, MPL 2.0."
} else if cfg!(feature = "native") {
    "Varco Engine preview. Local documents only. Open source, MPL 2.0."
} else {
    "Window preview with saved pictures. Open source, MPL 2.0."
};

/// The section of the settings that the list at the left leaves to the one before it.
const NEW_TAB: &str = "New tab";

struct Line {
    name: String,
    words: String,
    control: AnyElement,
    /// Lines of its own, under it.
    under: Vec<AnyElement>,
}

struct Section {
    name: &'static str,
    lines: Vec<Line>,
}

fn line(name: impl Into<String>, words: impl Into<String>, control: impl IntoElement) -> Line {
    Line { name: name.into(), words: words.into(), control: control.into_any_element(), under: Vec::new() }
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
    /// The names of the sections, at the left: a click scrolls to one.
    pub fn settings_places(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let shown = self.settings_shown(cx);
        // The last ones never reach the top: the one asked for is the one shown.
        let at = self.section.unwrap_or_else(|| self.sections.top_item());
        let at = (0..=at.min(shown.len().saturating_sub(1))).rev().find(|n| shown.get(*n).is_some_and(|section| section.name != NEW_TAB));
        shown
            .iter()
            .enumerate()
            .filter(|(_, section)| section.name != NEW_TAB)
            .map(|(n, section)| {
                row(section.name, Some(n) == at, &p)
                    .when(Some(n) == at, |el| el.font_weight(FontWeight::MEDIUM))
                    .child(section.name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = Some(n);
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
                    let row = setting("", line.name, line.words, line.control, &p);
                    if line.under.is_empty() { row } else { div().child(row).child(div().pl(px(size::PAD)).pb(px(6.0)).children(line.under)).into_any_element() }
                });
                let title = div().pb(px(6.0)).text_size(px(size::PAGE)).line_height(px(26.0)).font_weight(FontWeight::SEMIBOLD).child(section.name);
                div().child(title).child(group(rows, &p)).into_any_element()
            })
            .collect()
    }

    fn settings_sections(&mut self, cx: &mut Context<Self>) -> Vec<Section> {
        let p = self.palette;
        let settings = store(cx).read(cx).settings.clone();
        let toggle = |id: &'static str, name: &'static str, on: bool, act: fn(&mut Settings)| switch(id, name, on, &p).on_click(change(act));
        let mut sections = Vec::new();

        let start = choice("start", "On startup, open", &["Last tabs", "New tab"], usize::from(!settings.restore), &p, |n, _, cx| set(cx, |s| s.restore = n == 0));
        sections.push(Section { name: "Startup", lines: vec![line("On startup, open", "", start)] });

        // ---- how it looks ----
        const LOOKS: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];
        let at = LOOKS.iter().position(|one| *one == settings.appearance).unwrap_or(0);
        let looks = choice("look", "Theme", &["System", "Light", "Dark"], at, &p, |n, _, cx| set(cx, |s| s.appearance = LOOKS[n]));
        const LAYOUTS: [TabLayout; 3] = [TabLayout::Compact, TabLayout::Expanded, TabLayout::Horizontal];
        let at = LAYOUTS.iter().position(|one| *one == settings.tab_layout).unwrap_or(0);
        let layouts = choice("layout", "Tabs", &["Icons at the side", "Names at the side", "Across the top"], at, &p, |n, _, cx| set(cx, |s| s.tab_layout = LAYOUTS[n]));
        let words = ["The names open under the pointer", "Drag their edge for more room", "In the bar of the window"][at];
        const ZOOMS: [f32; 5] = [0.9, 1.0, 1.1, 1.2, 1.5];
        let at = ZOOMS.iter().position(|step| (settings.zoom - step).abs() < 0.001).unwrap_or(1);
        let shell = cx.weak_entity();
        let zooms = choice("zoom", "Page zoom", &["90%", "100%", "110%", "120%", "150%"], at, &p, move |n, _, cx| {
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
                line("Theme", "Private windows are always dark", looks),
                line("Tabs", words, layouts),
                line("Page zoom", "For sites you have not zoomed yourself", zooms),
                line("Bookmarks bar", "", toggle("bar", "Bookmarks bar", settings.bookmarks_bar, |s| s.bookmarks_bar = !s.bookmarks_bar)),
            ],
        });
        sections.push(Section {
            name: NEW_TAB,
            lines: vec![
                line("Shortcuts and most visited sites", "", toggle("start-sites", "Shortcuts and most visited sites", settings.start_sites, |s| s.start_sites = !s.start_sites)),
                line("Recently closed tabs", "", toggle("start-closed", "Recently closed tabs", settings.start_closed, |s| s.start_closed = !s.start_closed)),
            ],
        });

        // ---- searching ----
        let engines = address::engines(&settings.engines);
        let names: Vec<String> = engines.iter().map(|engine| engine.name.clone()).collect();
        let now = settings.engine().name;
        let at = names.iter().position(|name| *name == now).unwrap_or(0);
        let engine = choice("engine", "Search engine", &names, at, &p, {
            let names = names.clone();
            move |n, _, cx| set(cx, |s| s.search.clone_from(&names[n]))
        });
        let add = button("engine-add", "Add", false, &p).on_click(cx.listener(|this, _, window, cx| this.edit(Edit::Engine, window, cx)));
        let mut lines = vec![
            line("Search engine", "What you type is sent only when you press Enter", engine),
            line("Engines of your own", "Type @ and its keyword to use one. @tabs, @bookmarks and @history look in here", add),
        ];
        for (n, engine) in engines.into_iter().enumerate().skip(address::SEARCH.len()) {
            let gone = engine.name.clone();
            let remove = small(("engine-gone", n), "trash", "Remove", &p).on_click(cx.listener(move |_, _, _, cx| {
                set(cx, |s| s.engines.retain(|engine| engine.name != gone));
            }));
            lines.push(line(engine.name, format!("@{}", engine.keyword), remove));
        }
        sections.push(Section { name: "Search", lines });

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
            let under = kinds.into_iter().map(|(kind, allow)| self.render_answer(origin.clone(), kind, allow, cx)).collect();
            privacy.push(Line { under, ..line(address::host(&origin), "What you let it do, or not", div()) });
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
        if !cfg!(target_os = "macos") {
            sections.push(Section { name: "Default browser", lines: self.computer_lines(cx) });
        }
        sections.push(Section { name: "About", lines: self.about_lines(&settings, cx) });
        sections
    }

    fn computer_lines(&mut self, cx: &mut Context<Self>) -> Vec<Line> {
        let p = self.palette;
        let (is_default, others, importing) = {
            let store = store(cx).read(cx);
            (store.is_default, store.others.clone(), store.importing.clone())
        };
        let make = |label: &'static str| button("default", label, false, &p).when(is_default.is_none(), |el| el.invisible()).on_click(cx.listener(|this, _, _, cx| this.make_default(cx)));
        let links = match is_default {
            Some(true) => line("Default browser", "Links in other programs open in Varco", icon("circle-check", 16.0, p.success)),
            _ if cfg!(windows) => line("Default browser", "On the page that opens, make Varco your default browser", make("Open Windows settings")),
            _ => line("Default browser", "Links in other programs open in another browser", make("Make default")),
        };
        let from_others = if let Some(name) = importing {
            div().flex().items_center().gap(px(8.0)).text_color(p.muted).child(spinner("importing", 16.0, p.muted)).child(format!("Copying from {name}…"))
        } else if others.is_empty() {
            div().text_color(p.muted).child("No other browser found")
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
                .gap(px(12.0))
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
            Some(newer) => button("newer", format!("See {} {newer}", brand::NAME), false, &p).on_click(cx.listener(|this, _, window, cx| this.open_newer(window, cx))),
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
    pub fn render_keys(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let part = |(name, all): &(&'static str, &[(&'static str, &'static str)])| {
            let rows = all.iter().map(|(what, shortcut)| div().flex().items_center().gap(px(12.0)).min_h(px(28.0)).child(div().flex_1().min_w_0().child(*what)).child(key(shortcut, &p)));
            div().flex().flex_col().child(div().pb(px(4.0)).font_weight(FontWeight::SEMIBOLD).child(*name)).children(rows)
        };
        let side = |parts: &[(&'static str, &[(&'static str, &'static str)])]| div().flex_1().min_w(px(270.0)).flex().flex_col().gap(px(16.0)).children(parts.iter().map(part));
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .px(px(20.0))
            .pt(px(14.0))
            .pb(px(8.0))
            .child(div().flex_1().text_size(px(size::TITLE)).line_height(px(20.0)).font_weight(FontWeight::SEMIBOLD).child("Keyboard shortcuts"))
            .child(small("keys-close", "x", "Close  Esc", &p).on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx))));
        let all = div().id("keys").min_h_0().overflow_y_scroll().px(px(20.0)).pb(px(20.0)).flex().flex_wrap().gap(px(32.0)).child(side(&SHORTCUTS[..2])).child(side(&SHORTCUTS[2..]));
        let high = crate::frame::place(window).size.height - px(32.0);
        veil().child(panel(&p).w(px(720.0)).max_w(relative(0.94)).max_h(high).child(head).child(all))
    }
}
