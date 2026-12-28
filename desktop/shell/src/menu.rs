//! The session launcher shares discovery, search and activation with standalone mode.
use std::ops::Range;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_preferences::Preferences;
use varco_ui::controls::{field, icon, small};
use varco_ui::theme::{self, Palette};

use super::{Entry, Launcher, Target, matches};

pub(super) struct Menu {
    palette: Palette,
    user: String,
    pins: usize,
    column: usize,
    all: bool,
    searching: bool,
}

#[cfg(target_os = "linux")]
pub(super) fn not_builtin(app: &Entry) -> bool {
    let Target::Desktop(file) = &app.target else { return true };
    !matches!(file.file_name().and_then(|s| s.to_str()),
        Some("varco.desktop" | "varco-files.desktop" | "varco-settings.desktop" | "varco-terminal.desktop" | "varco-shell.desktop"))
}

impl Menu {
    pub fn new(apps: &mut Vec<Entry>) -> Self {
        let pins = apps.len();
        apps.push(Entry::new("Home folder", "house", "personal", Target::Place(None)));
        apps.push(Entry::new("File system", "monitor", "computer root /", Target::Place(Some("/"))));
        let prefs = varco_preferences::path().and_then(|path| Preferences::load(&path)).unwrap_or_default();
        let palette = if prefs.light { Palette::light() } else { Palette::dark() };
        let user = std::env::var("USER").ok().filter(|s| !s.trim().is_empty())
            .or_else(|| std::env::home_dir()?.file_name()?.to_str().map(str::to_owned))
            .unwrap_or_else(|| "Varco".into());
        Self { palette, user, pins, column: 0, all: false, searching: false }
    }

    pub fn grid_len(&self) -> usize {
        if self.searching || self.all { 0 } else { self.pins }
    }

    pub fn results(&mut self, apps: &[Entry], query: &str) -> Vec<usize> {
        let searching = !query.trim().is_empty();
        if self.searching != searching { self.column = 0 }
        self.searching = searching;
        let mut ids = matches(apps, query);
        if !self.searching {
            // On a minimal image there may be no third-party desktop files.
            // Keep two useful places here until there are installed apps to show.
            if self.all || apps.iter().any(|a| !a.target.shortcut()) {
                ids.retain(|&id| !matches!(apps[id].target, Target::Place(_)));
            }
            if self.all {
                ids.sort_by_cached_key(|&id| apps[id].label.to_lowercase());
            }
        }
        ids
    }

    pub fn step(&mut self, key: &str, mods: Modifiers, index: usize, count: usize) -> Option<usize> {
        if count == 0 || mods.alt || mods.control || mods.platform { return None }
        let pins = self.grid_len();
        let next = match key {
            "tab" if mods.shift => (index + count - 1) % count,
            "tab" => (index + 1) % count,
            "left" if index < pins => (index + pins - 1) % pins,
            "right" if index < pins => (index + 1) % pins,
            "up" if index < pins => count - 1,
            "up" if pins > 0 && index == pins => self.column,
            "up" => (index + count - 1) % count,
            "down" if index < pins => pins % count,
            "down" => (index + 1) % count,
            _ => return None,
        };
        if index < pins { self.column = index }
        if next < pins { self.column = next }
        Some(next)
    }
}

fn gradient(top: u32, bottom: u32) -> Background {
    linear_gradient(155., linear_color_stop(rgb(top), 0.), linear_color_stop(rgb(bottom), 1.))
}

/// Draw the same emblems at dock and list sizes, without relying on an icon theme.
fn emblem(symbol: &'static str, edge: f32) -> Div {
    let u = |n: f32| px(n * edge / 40.);
    let centered = || div().flex().items_center().justify_center();
    let square = || centered().size(px(edge)).rounded(u(11.)).border_1().border_color(rgba(0xffffff29));
    let white = rgb(0xffffff).into();
    let image = match symbol {
        "globe" => square().rounded_full().bg(gradient(0x43d7f0, 0x2454e8))
            .child(icon(symbol, edge * 0.81, white)),
        "folder" => div().size(px(edge)).relative()
            .child(div().absolute().left_0().top(u(4.)).w(u(18.)).h(u(14.)).rounded(u(4.)).bg(rgb(0xf8a535)))
            .child(div().absolute().top(u(9.)).w_full().h(u(26.)).rounded(u(4.)).bg(rgb(0xffad27)))
            .child(div().absolute().left(u(3.)).top(u(12.)).w(u(34.)).h(u(14.)).rounded(u(2.)).bg(rgb(0xfff6d5)))
            .child(div().absolute().top(u(15.)).w_full().h(u(22.)).rounded(u(4.)).bg(gradient(0xffe083, 0xffb120))),
        "app-window" => div().relative().w_full().h(u(33.)).rounded(u(6.)).overflow_hidden()
            .bg(gradient(0x293449, 0x0b121e)).border_1().border_color(rgb(0x748298))
            .child(div().absolute().top_0().w_full().h(u(7.)).bg(rgb(0x738399)))
            .child(div().absolute().top(u(12.)).left(u(2.)).child(icon("chevron-right", edge * 0.45, rgb(0x8df5cf).into())))
            .child(div().absolute().left(u(17.)).top(u(26.)).w(u(10.)).h(u(2.)).bg(rgb(0xe4f0ff))),
        "settings" => square().bg(gradient(0xac9dff, 0x6251cf))
            .child(icon(symbol, edge * 0.74, white)),
        _ => {
            let (top, bottom) = match symbol {
                "file" => (0x4ab6fb, 0x3c65e5),
                "volume-2" | "camera" => (0xff7c96, 0xbd3c6c),
                "palette" | "rocket" => (0xaa8cf6, 0x7842c5),
                _ => (0x43cbb7, 0x147988),
            };
            square().bg(gradient(top, bottom)).child(icon(symbol, edge * 0.65, white))
        }
    };
    centered().size(px(edge)).flex_none().child(image)
}

impl Launcher {
    pub(super) fn switch_view(&mut self, all: bool, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            menu.all = all;
            menu.column = 0;
            self.filter(cx);
        }
    }

    fn tile(&self, index: usize, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let id = self.results[index];
        let app = &self.apps[id];
        div().id(("pin", id)).flex_1().min_w_0().h_full().flex().flex_col().items_center()
            .justify_center().gap(px(8.)).rounded(px(11.)).border_1().border_color(transparent_black())
            .cursor_pointer().text_size(px(12.5)).font_weight(FontWeight::MEDIUM)
            .when(index == self.selected, |el| el.bg(p.wash).border_color(p.accent.opacity(0.52)))
            .when(index != self.selected, |el| el.hover(move |s| s.bg(p.hover)))
            .child(emblem(app.icon, 39.))
            .child(div().truncate().w_full().text_center().child(app.label.clone()))
            .on_click(cx.listener(move |this, _, _, cx| this.launch(id, cx)))
    }

    fn app_row(&self, index: usize, p: Palette, cx: &Context<Self>) -> Div {
        let id = self.results[index];
        let app = &self.apps[id];
        let selected = self.selected == index;
        let place = matches!(app.target, Target::Place(_));
        div().h(px(46.)).py(px(1.)).child(
            div().id(("app", id)).flex().items_center().size_full().gap(px(12.)).px(px(12.))
                .rounded(px(9.)).cursor_pointer().text_size(px(13.5))
                .when(selected, |row| row.bg(p.wash).font_weight(FontWeight::MEDIUM))
                .when(!selected, |row| row.hover(move |s| s.bg(p.hover)))
                .child(if place {
                    div().size(px(28.)).flex().items_center().justify_center().rounded(px(8.)).bg(p.hover)
                        .child(icon(app.icon, 17., p.accent))
                } else {
                    emblem(app.icon, 26.)
                })
                .child(div().flex_1().min_w_0().truncate().child(app.label.clone()))
                .when(selected, |row| row.child(div().text_size(px(12.)).text_color(p.accent).child("Open  ↵")))
                .when(!selected && place, |row| row.child(icon("chevron-right", 14., p.faint)))
                .on_click(cx.listener(move |this, _, _, cx| this.launch(id, cx)))
        )
    }

    pub(super) fn start_menu(&self, menu: &Menu, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = menu.palette;
        theme::apply(&p, cx);
        window.set_rem_size(px(14.));
        let first = menu.grid_len();
        let count = self.results.len() - first;
        let places = self.results.get(first).is_some_and(|&id| matches!(self.apps[id].target, Target::Place(_)));
        let title = if menu.searching { "Search results" } else if menu.all { "All apps" }
            else if places { "Quick access" } else { "Installed apps" };
        let heading = || div().flex().flex_none().items_center().h(px(28.)).px(px(6.))
            .font_weight(FontWeight::SEMIBOLD).text_size(px(14.)).gap(px(9.));
        let toggle = |all: bool| {
            div().id("view").flex().items_center().gap(px(5.)).rounded(px(7.)).cursor_pointer()
                .h(px(27.)).px(px(10.)).bg(p.card).border_1().border_color(p.line)
                .text_size(px(12.)).font_weight(FontWeight::MEDIUM).hover(move |el| el.bg(p.pressed))
                .when(!all, |el| el.child(icon("chevron-left", 13., p.muted)))
                .child(if all { "All apps" } else { "Back" })
                .when(all, |el| el.child(icon("chevron-right", 13., p.muted)))
                .on_click(cx.listener(move |this, _, _, cx| this.switch_view(all, cx)))
        };
        let initial = menu.user.chars().next().unwrap_or('V').to_uppercase().to_string();
        let error = self.error.is_some();
        let label = self.error.clone().unwrap_or_else(|| {
            if self.opening { "Opening…".to_owned() } else { menu.user.clone() }
        });
        let surface = if p.dark { gradient(0x242938, 0x1b1e28) } else { gradient(0xf9fbff, 0xeff3fc) };
        let base = if p.dark { rgb(0x171b25) } else { rgb(0xe6ecf7) };
        div().id("start").capture_key_down(cx.listener(Self::key))
            .size_full().overflow_hidden().flex().flex_col().rounded(px(16.)).border_1().border_color(p.line)
            .bg(surface).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(14.))
            .child(
                div().flex().flex_col().flex_1().min_h_0().px(px(21.)).pt(px(21.)).pb(px(10.))
                    .child(field(&self.search, Some("search"), true, &p).flex_none()
                        .rounded(px(20.)).h(px(40.)).pl(px(14.)).pr(px(8.)).border_color(p.accent.opacity(0.7))
                        .when(!self.search.read(cx).value().is_empty(), |el| el.child(
                            small("clear", "circle-x", "Clear search", &p).on_click(cx.listener(|this, _, window, cx| this.clear_search(window, cx))),
                        )))
                    .when(first > 0, |body| body
                        .child(heading().mt(px(18.)).child(div().flex_1().child("Pinned")).child(toggle(true)))
                        .child(div().flex_none().flex().mt(px(9.)).gap(px(5.)).h(px(89.))
                            .children((0..first).map(|i| self.tile(i, p, cx)))))
                    .child(heading().mt(px(17.))
                        .child(title)
                        .when(!places || first == 0, |el| el.child(div().text_size(px(12.)).font_weight(FontWeight::NORMAL)
                            .text_color(p.muted).child(count.to_string())))
                        .child(div().flex_1())
                        .when(menu.all && !menu.searching, |el| el.child(toggle(false))))
                    .child(div().mt(px(6.)).flex_1().min_h_0()
                        .when(count > 0, |el| el.child(
                            uniform_list("menu-list", count, cx.processor(move |this, range: Range<usize>, _, cx| {
                                range.map(|index| this.app_row(first + index, p, cx)).collect()
                            })).track_scroll(&self.scroll).size_full()
                        ))
                        .when(count == 0, |el| el.child(
                            div().size_full().flex().flex_col().items_center().justify_center().gap(px(10.))
                                .text_color(p.muted).child(icon("search", 24., p.faint)).child("No matching apps or places")
                        ))),
            )
            .child(
                div().flex().flex_none().items_center().gap(px(11.)).h(px(56.)).px(px(27.))
                    .bg(base).border_t_1().border_color(p.line)
                    .child(div().flex().items_center().justify_center().size(px(29.)).rounded_full()
                        .bg(gradient(0x6da2ff, 0x6653cf)).text_color(rgb(0xffffff))
                        .font_weight(FontWeight::SEMIBOLD).text_size(px(13.)).child(initial))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM)
                        .when(error, |el| el.text_color(p.danger)).child(label))
                    .child(div().id("dismiss").flex().items_center().cursor_pointer().h(px(30.)).gap(px(6.)).px(px(8.))
                        .rounded(px(7.)).hover(move |el| el.bg(p.hover)).text_color(p.muted).text_size(px(12.))
                        .child("Close")
                        .child(div().px(px(4.)).py(px(1.)).text_size(px(11.)).border_1().border_color(p.line).rounded(px(4.)).child("Esc"))
                        .on_click(|_, _, cx| cx.quit())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Menu, Modifiers, Target};
    use crate::shortcuts;

    #[test]
    fn arrows_navigate_the_grid_and_return_to_the_previous_column() {
        let mut apps = shortcuts(true);
        let mut menu = Menu::new(&mut apps);
        let count = menu.results(&apps, "").len();
        let step = |menu: &mut Menu, key, index| menu.step(key, Modifiers::default(), index, count).unwrap();
        assert_eq!(step(&mut menu, "left", 0), 3);
        assert_eq!(step(&mut menu, "right", 3), 0);
        assert_eq!(step(&mut menu, "right", 0), 1);
        assert_eq!(step(&mut menu, "down", 1), 4);
        assert_eq!(step(&mut menu, "up", 4), 1);
        assert_eq!(step(&mut menu, "down", count - 1), 0);
        assert_eq!(step(&mut menu, "tab", 3), 4);
        assert_eq!(menu.step("tab", Modifiers { shift: true, ..Default::default() }, 0, count), Some(count - 1));
    }

    #[test]
    fn all_apps_excludes_places_and_search_leaves_cursor_keys_to_the_field() {
        let mut apps = shortcuts(true);
        let mut menu = Menu::new(&mut apps);
        assert_eq!(menu.results(&apps, ""), [0, 1, 2, 3, 4, 5]);
        menu.all = true;
        assert_eq!(menu.results(&apps, ""), [1, 3, 2, 0]);
        assert_eq!(menu.grid_len(), 0);
        menu.all = false;
        assert_eq!(menu.results(&apps, "files")[0], 1);
        assert_eq!(menu.results(&apps, "personal"), [4]);
        assert_eq!(menu.grid_len(), 0);
        assert_eq!(menu.step("left", Modifiers::default(), 0, 1), None);
        assert_eq!(menu.step("down", Modifiers::default(), 0, 0), None);
        assert_eq!(menu.results(&apps, "  ").len(), 6);
        assert_eq!(menu.grid_len(), 4);
    }

    #[test]
    fn places_open_in_files_with_a_single_path_argument() {
        let home = Target::Place(None).command(Some("/home/User Name".into())).unwrap();
        assert_eq!(home.get_program(), "varco-files");
        assert_eq!(home.get_args().collect::<Vec<_>>(), [std::ffi::OsStr::new("/home/User Name")]);
        let root = Target::Place(Some("/")).command(None).unwrap();
        assert_eq!(root.get_args().collect::<Vec<_>>(), [std::ffi::OsStr::new("/")]);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn installed_apps_take_the_place_of_the_folder_shortcuts() {
        let mut apps = shortcuts(true);
        let mut menu = Menu::new(&mut apps);
        let installed = |name| Entry::new(name, "monitor", "", Target::Desktop(format!("/usr/share/applications/{name}.desktop").into()));
        apps.extend([installed("Calendar"), installed("varco-terminal")].into_iter().filter(super::not_builtin));
        assert_eq!(menu.results(&apps, ""), [0, 1, 2, 3, 6]);
        assert_eq!(menu.results(&apps, "calendar"), [6]);
        menu.all = true;
        assert_eq!(menu.results(&apps, ""), [6, 1, 3, 2, 0]);
    }
}
