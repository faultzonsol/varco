//! A launcher that also runs in a window on an existing Linux desktop.

#[cfg(target_os = "linux")]
mod apps;
mod menu;
mod session;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::path::PathBuf;
use std::process::Command;
use varco_ui::controls::{field, icon, small};
use varco_ui::theme::{self, Palette};

struct Entry {
    label: String,
    icon: &'static str,
    search: String,
    target: Target,
}

enum Target {
    Program(&'static str),
    Home,
    Place(Option<&'static str>),
    #[cfg(target_os = "linux")]
    Desktop(PathBuf),
}

impl Target {
    fn command(&self, home: Option<PathBuf>) -> Result<Command, &'static str> {
        match self {
            Self::Program(name) => Ok(Command::new(name)),
            Self::Place(path) => {
                let mut command = Command::new("varco-files");
                if let Some(path) = path {
                    command.arg(path);
                } else {
                    command.arg(home.ok_or("Home directory unavailable")?);
                }
                Ok(command)
            }
            Self::Home => {
                let mut command = Command::new("xdg-open");
                command.arg(home.ok_or("Home directory unavailable")?);
                Ok(command)
            }
            #[cfg(target_os = "linux")]
            Self::Desktop(path) => {
                // GIO handles field codes, terminal selection and D-Bus activation.
                let mut command = Command::new("gio");
                command.arg("launch").arg(path);
                Ok(command)
            }
        }
    }

    fn shortcut(&self) -> bool {
        matches!(self, Self::Program(_) | Self::Home | Self::Place(_))
    }
}

impl Entry {
    fn new(label: &str, icon: &'static str, keywords: &str, target: Target) -> Self {
        Self { label: label.to_owned(), icon, search: format!("{label} {keywords}").to_lowercase(), target }
    }
}

fn shortcuts(session: bool) -> Vec<Entry> {
    let mut shortcuts = vec![
        Entry::new("Varco Browser", "globe", "web", Target::Program("varco")),
        Entry::new("Files", "folder", "home folder varco-files",
            if session { Target::Program("varco-files") } else { Target::Home }),
        Entry::new("Terminal", "app-window", "console shell varco-terminal",
            Target::Program(if session { "varco-terminal" } else { "x-terminal-emulator" })),
    ];
    if session {
        shortcuts.push(Entry::new("Settings", "settings", "varco-settings desktop preferences panel clock", Target::Program("varco-settings")));
    }
    shortcuts
}

fn matches(apps: &[Entry], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let mut result: Vec<_> = (0..apps.len()).filter(|&i| query.split_whitespace().all(|word| apps[i].search.contains(word))).collect();
    if !query.is_empty() {
        // Prefer a name match to a related application with the same keyword.
        result.sort_by_key(|&i| {
            let name = apps[i].label.to_lowercase();
            (!name.starts_with(&query), !name.contains(&query))
        });
    }
    result
}

struct Launcher {
    menu: Option<menu::Menu>,
    search: Entity<InputState>,
    apps: Vec<Entry>,
    results: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
    opening: bool,
    error: Option<String>,
}

impl Launcher {
    fn new(session: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prompt = if session { "Search apps and places" } else { "Search applications" };
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(prompt));
        search.update(cx, |input, cx| input.focus(window, cx));
        cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
            match event {
                InputEvent::Change => this.filter(cx),
                InputEvent::PressEnter { .. } => {
                    if let Some(&app) = this.results.get(this.selected) {
                        this.launch(app, cx);
                    }
                }
                _ => {}
            }
        }).detach();

        #[cfg(target_os = "linux")]
        {
            // Pinned apps are already usable while scanning installed applications.
            let scan = cx.background_executor().spawn(async { apps::installed() });
            cx.spawn(async move |this, cx| {
                let installed = scan.await;
                let _ = this.update(cx, |this, cx| {
                    // Preserve the user's selection if the scan completes between ↓ and Enter.
                    let chosen = this.results.get(this.selected).copied();
                    if this.menu.is_some() {
                        this.apps.extend(installed.into_iter().filter(menu::not_builtin));
                    } else {
                        this.apps.extend(installed);
                    }
                    this.refresh(cx);
                    this.selected = chosen.and_then(|id| this.results.iter().position(|&i| i == id)).unwrap_or(0);
                    this.reveal();
                    cx.notify();
                });
            }).detach();
        }

        let mut apps = shortcuts(session);
        #[cfg(target_os = "linux")]
        if session && !apps::executable("varco") {
            apps.retain(|entry| !matches!(entry.target, Target::Program("varco")));
        }
        let menu = session.then(|| {
            // The initial Wayland configure can arrive before keyboard focus.
            let mut active = window.is_window_active();
            cx.observe_window_activation(window, move |_, window, cx| {
                if active && !window.is_window_active() {
                    cx.quit();
                }
                active = window.is_window_active();
            }).detach();
            menu::Menu::new(&mut apps)
        });
        Self {
            menu, search, results: matches(&apps, ""), apps, selected: 0, scroll: UniformListScrollHandle::new(),
            opening: false, error: None,
        }
    }

    fn refresh(&mut self, cx: &App) {
        let query = self.search.read(cx).value();
        self.results = match &mut self.menu {
            Some(menu) => menu.results(&self.apps, &query),
            None => matches(&self.apps, &query),
        };
    }

    fn reveal(&self) {
        let first = self.menu.as_ref().map_or(0, menu::Menu::grid_len);
        if self.selected < first {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        } else {
            self.scroll.scroll_to_item(self.selected - first, ScrollStrategy::Nearest);
        }
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        // set_value is programmatic and does not send InputEvent::Change.
        self.filter(cx);
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.error = None;
        cx.notify();
    }

    fn launch(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.opening { return }
        let app = &self.apps[index];
        let mut command = match app.target.command(std::env::home_dir()) {
            Ok(command) => command,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        let shortcut = app.target.shortcut();
        let name = app.label.clone();
        self.opening = true;
        self.error = None;
        cx.notify();
        let launched = cx.background_executor().spawn(async move {
            // Applications own their lifetimes. Only the GIO helper should exit after dispatch.
            if shortcut {
                command.spawn().map(|_| true)
            } else {
                command.status().map(|status| status.success())
            }
        });
        cx.spawn(async move |this, cx| {
            let result = launched.await;
            let _ = this.update(cx, |this, cx| {
                this.opening = false;
                match result {
                    Ok(true) => cx.quit(),
                    Ok(false) => this.error = Some(format!("Could not open {name}. Check the installed application.")),
                    Err(error) => this.error = Some(format!("{name}: {error}")),
                }
                cx.notify();
            });
        }).detach();
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.results.len();
        match (event.keystroke.key.as_str(), &mut self.menu) {
            ("escape", _) => cx.quit(),
            (key, Some(menu)) => {
                let mods = event.keystroke.modifiers;
                if mods.alt && matches!(key, "a" | "left") {
                    self.switch_view(key == "a", cx);
                } else if let Some(index) = menu.step(key, mods, self.selected, count) {
                    self.selected = index;
                    self.reveal();
                    self.error = None;
                    cx.notify();
                } else {
                    return;
                }
            }
            ("up" | "down", None) if count > 0 => {
                let step = if event.keystroke.key == "up" { count - 1 } else { 1 };
                self.selected = (self.selected + step) % count;
                self.scroll.scroll_to_item(self.selected, ScrollStrategy::Nearest);
                self.error = None;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn row(&self, index: usize, p: Palette, cx: &Context<Self>) -> Div {
        let id = self.results[index];
        let app = &self.apps[id];
        let selected = self.selected == index;
        let tint = if app.target.shortcut() { p.accent } else { p.muted };
        div().h(px(42.0)).py(px(1.0)).child(
            div().id(id).flex().items_center().size_full().gap(px(12.0)).px(px(12.0)).rounded(px(9.0))
                .cursor_pointer()
                .when(selected, |row| row.bg(p.wash).font_weight(FontWeight::MEDIUM))
                .when(!selected, |row| row.hover(move |s| s.bg(p.hover)))
                .child(icon(app.icon, 18.0, tint))
                .child(div().flex_1().min_w_0().truncate().child(app.label.clone()))
                .when(selected, |row| row.child(div().text_size(px(13.0)).text_color(p.accent).child("Open  ↵")))
                .when(!selected && app.target.shortcut(), |row| row.child(icon("pin", 13.0, p.faint)))
                .on_click(cx.listener(move |this, _, _, cx| this.launch(id, cx)))
        )
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.focused(cx).is_none() {
            self.search.update(cx, |input, cx| input.focus(window, cx));
        }
        if let Some(menu) = &self.menu {
            return self.start_menu(menu, window, cx).into_any_element();
        }
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let count = self.results.len();
        let filtering = !self.search.read(cx).value().is_empty();
        let hint = if self.opening { "Opening…" } else { "↑ ↓  Select      Enter  Open      Esc  Close" };
        div()
            .id("launcher")
            .capture_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .p(px(18.0))
            .gap(px(12.0))
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.0))
            .child(
                div()
                    .flex().flex_none()
                    .items_center()
                    .gap(px(10.0))
                    .child(icon("mark", 22.0, p.accent))
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Varco Desktop"))
                    .child(small("close", "x", "Close", &p).on_click(|_, _, cx| cx.quit())),
            )
            .child(
                field(&self.search, Some("search"), true, &p).flex_none().h(px(40.0)).pr(px(6.0))
                    .when(filtering, |el| el.child(small("clear", "circle-x", "Clear search", &p)
                        .on_click(cx.listener(|this, _, window, cx| this.clear_search(window, cx))))),
            )
            .child(
                div().flex_1().min_h_0().p(px(6.0)).rounded(px(12.0)).border_1().border_color(p.line).bg(p.card)
                    .when(count > 0, |el| el.child(
                        uniform_list("apps", count, cx.processor(move |this, range: Range<usize>, _, cx| {
                            range.map(|index| this.row(index, p, cx)).collect()
                        })).track_scroll(&self.scroll).size_full()
                    ))
                    .when(count == 0, |el| el.child(
                        div().size_full().flex().flex_col().items_center().justify_center().gap(px(12.0))
                            .text_color(p.muted).child(icon("search", 22.0, p.faint)).child("No matching applications")
                    )),
            )
            .child(
                div().flex().flex_none().items_center().gap(px(10.0)).text_size(px(12.0)).text_color(p.muted)
                    .child(div().flex_1().min_w_0().truncate()
                        .when(self.error.is_some(), |el| el.text_color(p.danger))
                        .child(self.error.clone().unwrap_or_else(|| hint.into())))
                    .when(count > 0, |el| el.child(format!("{} / {}", self.selected + 1, count))),
            ).into_any_element()
    }
}

fn main() {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--toggle") {
        return session::toggle_launcher();
    }
    varco_ui::run(|cx| {
        let session = std::env::var_os("VARCO_SESSION").is_some();
        let dimensions = if session { size(px(468.), px(424.)) } else { size(px(500.), px(472.)) };
        let bounds = Bounds::centered(None, dimensions, cx);
        let mut options = WindowOptions {
            app_id: Some("varco-shell".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(380.), px(302.))),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let build = move |window: &mut Window, cx: &mut App| {
            window.set_window_title(if session { "Start" } else { "Varco Desktop" });
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                Launcher::new(session, window, cx)
            })
        };
        if session {
            options.titlebar = None;
            options.window_decorations = Some(WindowDecorations::Client);
            options.window_background = WindowBackgroundAppearance::Transparent;
            options.is_resizable = false;
            options.is_movable = false;
            options.is_minimizable = false;
            // Keep the transparent corners. The standard kit root paints a square background.
            cx.open_window(options, build).expect("open Start");
        } else {
            open_window(options, cx, build).expect("open the launcher");
        }
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::{Entry, PathBuf, Target, matches, shortcuts};

    #[test]
    fn opening_home_preserves_the_path_as_one_argument() {
        let home = PathBuf::from("/home/Example User");
        let command = Target::Home.command(Some(home.clone())).unwrap();
        assert_eq!(command.get_program(), "xdg-open");
        assert_eq!(command.get_args().collect::<Vec<_>>(), [home.as_os_str()]);
        assert!(Target::Home.command(None).is_err());
    }

    #[test]
    fn programs_open_without_a_home_directory_or_a_shell() {
        let command = Target::Program("varco").command(None).unwrap();
        assert_eq!(command.get_program(), "varco");
        assert_eq!(command.get_args().len(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn desktop_entry_launch_uses_the_file_as_one_argument() {
        let path = PathBuf::from("/opt/Apps/Time & Expense.desktop");
        let command = Target::Desktop(path.clone()).command(None).unwrap();
        assert_eq!(command.get_program(), "gio");
        assert_eq!(command.get_args().collect::<Vec<_>>(), ["launch".as_ref(), path.as_os_str()]);
    }

    #[test]
    fn live_shortcuts_use_the_rust_apps() {
        let apps = shortcuts(true);
        for (i, app) in ["varco", "varco-files", "varco-terminal", "varco-settings"].iter().enumerate() {
            assert_eq!(apps[i].target.command(None).unwrap().get_program(), *app);
        }
    }

    #[test]
    fn search_prefers_name_over_keywords_and_preserves_shortcut_order() {
        let mut apps = shortcuts(false);
        apps.push(Entry::new("Console", "monitor", "terminal réseau", Target::Program("console")));
        assert_eq!(matches(&apps, ""), [0, 1, 2, 3]);
        assert_eq!(matches(&apps, "  console "), [3, 2]);
        assert_eq!(matches(&apps, "RÉSEAU Ter"), [3]);
        assert!(matches(&apps, "unknown").is_empty());
    }
}
