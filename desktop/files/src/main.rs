//! Varco Files, a keyboard and mouse file browser for the desktop session.

mod folder;

use chrono::{DateTime, Local};
use folder::{Folder, location};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};
use varco_ui::controls::{button, field, icon, small, tip, tool};
use varco_ui::theme::{self, Palette};
use varco_ui::titlebar;
use varco_documents::{Kind, formats::kind_of};

const TITLE: &str = "Varco Files";

#[derive(Clone, Copy, PartialEq)]
enum Edit {
    Location,
    NewFolder,
}

enum Move {
    Visit(PathBuf),
    Parent,
    Back,
    Forward,
    Refresh,
    ToggleHidden,
    Create(String),
}

#[derive(Default)]
struct History {
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
}

impl History {
    // Don't move the history cursor until the requested directory was read successfully.
    fn record(&mut self, from: &Path, to: &Path, action: Move) {
        if from == to { return }
        match action {
            Move::Back => {
                self.back.pop();
                self.forward.push(from.to_owned());
            }
            Move::Forward => {
                self.forward.pop();
                self.back.push(from.to_owned());
            }
            Move::Visit(_) | Move::Parent => {
                self.back.push(from.to_owned());
                self.forward.clear();
            }
            _ => {}
        }
    }
}

struct Files {
    home: PathBuf,
    folder: Folder,
    history: History,
    scroll: UniformListScrollHandle,
    preview_scroll: ScrollHandle,
    focus: FocusHandle,
    input: Entity<InputState>,
    edit: Option<Edit>,
    busy: bool,
    error: Option<String>,
}

impl Files {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let start = std::env::args_os().nth(1).map(PathBuf::from).unwrap_or_else(|| home.clone());
        let start = std::path::absolute(&start).unwrap_or(start);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(window, cx);
            }
        }).detach();

        let mut files = Self {
            folder: Folder { path: home.clone(), ..Default::default() }, home,
            history: History::default(), scroll: UniformListScrollHandle::new(), preview_scroll: ScrollHandle::new(),
            focus, input, edit: None, busy: false, error: None,
        };
        files.navigate(Move::Visit(start), cx);
        files
    }

    fn navigate(&mut self, action: Move, cx: &mut Context<Self>) {
        if self.busy || self.edit.is_some() { return }
        if self.folder.preview.is_some() && matches!(action, Move::Back) {
            self.folder.preview = None;
            self.error = None;
            cx.notify();
            return;
        }
        let path = match &action {
            Move::Back => self.history.back.last().cloned(),
            Move::Forward => self.history.forward.last().cloned(),
            Move::Parent => self.folder.path.parent().map(Path::to_owned),
            Move::Visit(path) => Some(path.clone()),
            _ => Some(self.folder.path.clone()),
        };
        let Some(path) = path else { return };
        self.busy = true;
        self.error = None;
        let hidden = self.folder.show_hidden ^ matches!(action, Move::ToggleHidden);
        let selection = if path == self.folder.path {
            self.folder.selection().map(Path::to_owned)
        } else {
            Some(self.folder.path.clone())
        };
        let task = cx.background_executor().spawn(async move {
            let result = match &action {
                Move::Create(name) => Folder::create(path, hidden, name),
                _ => Folder::load(path, hidden, selection),
            };
            (result, action)
        });
        cx.spawn(async move |this, cx| {
            let (result, action) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(folder) => {
                        this.history.record(&this.folder.path, &folder.path, action);
                        this.folder = folder;
                        this.scroll.scroll_to_item(this.folder.selected, ScrollStrategy::Nearest);
                        this.preview_scroll.set_offset(point(px(0.), px(0.)));
                    }
                    Err(error) => {
                        // Only dispatch media when a plain text preview is unavailable.
                        if let Move::Visit(path) = &action
                            && matches!(kind_of(&path.to_string_lossy()), Some(Kind::Pdf | Kind::Image | Kind::Audio | Kind::Video))
                            && path.is_file()
                        {
                            this.launch("varco-viewer", path, cx);
                        } else {
                            this.error = Some(error.to_string());
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn launch(&mut self, program: &str, path: &Path, cx: &mut Context<Self>) {
        match std::process::Command::new(program).arg(path).spawn() {
            Ok(mut child) => {
                self.error = None;
                cx.background_executor().spawn(async move { let _ = child.wait(); }).detach();
            }
            Err(error) => self.error = Some(format!("Could not open {program}. {error}")),
        }
        cx.notify();
    }

    fn edit_file(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = &self.folder.preview {
            self.launch("varco-notepad", &preview.path.clone(), cx);
        }
    }

    fn visit(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.navigate(Move::Visit(path), cx);
    }

    fn begin(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return }
        self.edit = Some(edit);
        self.error = None;
        let value = match edit {
            Edit::Location => self.folder.path.to_string_lossy().into_owned(),
            Edit::NewFolder => String::new(),
        };
        self.input.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        self.error = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit else { return };
        let value = self.input.read(cx).value().to_string();
        self.cancel(window, cx);
        let here = self.folder.path.clone();
        match edit {
            Edit::Location => self.visit(location(&value, &here, &self.home), cx),
            Edit::NewFolder => self.navigate(Move::Create(value), cx),
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.folder.selected = index;
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        self.error = None;
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let count = self.folder.items.len();
        let current = self.folder.selected;
        match key {
            "w" if m.control => cx.quit(),
            "escape" if self.edit.is_some() => self.cancel(window, cx),
            _ if self.edit.is_some() || self.busy => return,
            "e" if m.control && self.folder.preview.is_some() => self.edit_file(cx),
            "l" if m.control => self.begin(Edit::Location, window, cx),
            "home" if m.alt => self.visit(self.home.clone(), cx),
            "left" if m.alt => self.navigate(Move::Back, cx),
            "right" if m.alt => self.navigate(Move::Forward, cx),
            "escape" | "backspace" if self.folder.preview.is_some() => self.navigate(Move::Back, cx),
            "up" if m.alt => self.navigate(Move::Parent, cx),
            _ if self.folder.preview.is_some() => {
                let scroll = &self.preview_scroll;
                let top = scroll.offset().y;
                let y = match key {
                    "down" => top - px(36.),
                    "up" => top + px(36.),
                    "pagedown" => top - scroll.bounds().size.height,
                    "pageup" => top + scroll.bounds().size.height,
                    "home" => px(0.),
                    "end" => -scroll.max_offset().y,
                    _ => return,
                };
                scroll.set_offset(point(px(0.), y));
                cx.notify();
            }
            "n" if m.control && m.shift => self.begin(Edit::NewFolder, window, cx),
            "h" if m.control => self.navigate(Move::ToggleHidden, cx),
            "r" if m.control => self.navigate(Move::Refresh, cx),
            "f5" => self.navigate(Move::Refresh, cx),
            "backspace" => self.navigate(Move::Parent, cx),
            "escape" => self.cancel(window, cx),
            _ if count == 0 => return,
            "up" => self.select(current.saturating_sub(1), cx),
            "down" => self.select((current + 1).min(count - 1), cx),
            "home" => self.select(0, cx),
            "end" => self.select(count - 1, cx),
            "enter" => self.visit(self.folder.items[current].path.clone(), cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn toolbar(&self, wide: bool, p: Palette, cx: &Context<Self>) -> Div {
        let back = self.folder.preview.is_some() || !self.history.back.is_empty();
        let hidden = self.folder.show_hidden;
        let mut bar = div().flex().flex_none().items_center().p(px(12.)).gap(px(4.)).border_b_1().border_color(p.line);
        if let Some(edit) = self.edit {
            let (label, action) = if edit == Edit::Location { ("Location", "Go") } else { ("New folder", "Create") };
            return bar.gap(px(8.))
                .when(wide, |bar| bar.child(label))
                .child(field(&self.input, Some("folder"), true, &p).flex_1().min_w_0())
                .child(button("submit", action, true, &p).on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))))
                .child(button("cancel", "Cancel", false, &p).on_click(cx.listener(|this, _, w, cx| this.cancel(w, cx))));
        }
        bar = bar
            .child(tool("back", "arrow-left", "Back  Alt+←", back, &p)
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Move::Back, cx))))
            .child(tool("forward", "arrow-right", "Forward  Alt+→", !self.history.forward.is_empty(), &p)
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Move::Forward, cx))))
            .child(tool("parent", "chevron-up", "Parent folder  Alt+↑", self.folder.path.parent().is_some(), &p)
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Move::Parent, cx))))
            .when(!wide, |bar| bar.child(tool("home", "house", "Home  Alt+Home", true, &p)
                .on_click(cx.listener(|this, _, _, cx| this.visit(this.home.clone(), cx)))))
            .child(div().id("path").flex_1().min_w_0().flex().items_center().gap(px(9.)).mx(px(4.)).px(px(11.)).h(px(34.))
                .bg(p.card).border_1().border_color(p.line).rounded(px(9.)).cursor_text().hover(move |el| el.border_color(p.accent))
                .when(wide, |el| el.child(icon("folder-open", 16., p.accent)))
                .child(div().flex_1().truncate().child(self.folder.path.to_string_lossy().into_owned()))
                .tooltip(tip("Edit location  Ctrl+L"))
                .on_click(cx.listener(|this, _, w, cx| this.begin(Edit::Location, w, cx))));
        if let Some(preview) = &self.folder.preview {
            let path = preview.path.clone();
            let open = match kind_of(&path.to_string_lossy()) {
                Some(Kind::Html) => Some(("varco", "globe")),
                Some(Kind::Image | Kind::Pdf | Kind::Video | Kind::Audio) => Some(("varco-viewer", "camera")),
                _ => None,
            };
            return bar.when_some(open, |bar, (app, glyph)| bar.child(tool("view-file", glyph, "Open in viewer", true, &p)
                    .on_click(cx.listener(move |this, _, _, cx| this.launch(app, &path, cx)))))
                .child(tool("edit-file", "pencil", "Edit in Notepad  Ctrl+E", true, &p)
                    .on_click(cx.listener(|this, _, _, cx| this.edit_file(cx))))
                .child(button("close-preview", "Close", false, &p)
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Move::Back, cx))));
        }
        bar.when(wide, |bar| bar.child(tool("refresh", "rotate-cw", "Refresh  Ctrl+R", true, &p)
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Move::Refresh, cx)))))
            .child(tool("hidden", "eye-off", "Toggle hidden files  Ctrl+H", true, &p)
                .when(hidden, |el| el.bg(p.wash))
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Move::ToggleHidden, cx))))
            .when(wide, |bar| bar.child(button("create", "New folder", true, &p).ml(px(4.)).tooltip(tip("New folder  Ctrl+Shift+N"))
                .on_click(cx.listener(|this, _, w, cx| this.begin(Edit::NewFolder, w, cx)))))
            .when(!wide, |bar| bar.child(tool("create", "square-plus", "New folder  Ctrl+Shift+N", true, &p)
                .on_click(cx.listener(|this, _, w, cx| this.begin(Edit::NewFolder, w, cx)))))
    }

    fn sidebar(&self, p: Palette, cx: &Context<Self>) -> Div {
        let places = [
            ("Home", "house", self.home.clone()),
            ("File system", "monitor", PathBuf::from("/")),
        ];
        div().flex().flex_none().flex_col().w(px(166.)).p(px(12.)).gap(px(4.)).border_r_1().border_color(p.line)
            .child(div().px(px(9.)).mt(px(8.)).mb(px(10.)).text_size(px(12.)).text_color(p.muted).child("Places"))
            .children(places.into_iter().map(|(name, symbol, path)| {
                let active = path == self.folder.path;
                div().id(name).flex().items_center().gap(px(10.)).rounded(px(8.)).h(px(35.)).px(px(10.)).cursor_pointer()
                    .when(active, |el| el.bg(p.wash).text_color(p.accent).font_weight(FontWeight::MEDIUM))
                    .when(!active, |el| el.hover(move |s| s.bg(p.hover)))
                    .child(icon(symbol, 16., if active { p.accent } else { p.muted })).child(name)
                    .on_click(cx.listener(move |this, _, _, cx| this.visit(path.clone(), cx)))
            }))
    }

    fn row(&self, index: usize, details: bool, p: Palette, cx: &Context<Self>) -> Div {
        let entry = &self.folder.items[index];
        let selected = self.folder.selected == index;
        let symbol = if entry.link { "link" } else if entry.folder { "folder" } else { "file" };
        div().h(px(39.)).py(px(1.)).child(
            div().id(index).size_full().flex().items_center().gap(px(10.)).px(px(12.)).rounded(px(8.))
                .when(selected, |row| row.bg(p.wash))
                .when(!selected, |row| row.hover(move |s| s.bg(p.hover)))
                .child(icon(symbol, 17., if entry.folder { p.accent } else { p.muted }))
                .child(div().flex_1().min_w_0().truncate().child(entry.name.clone()))
                .when(details, |row| {
                    let modified = entry.modified.map(|time| DateTime::<Local>::from(time).format("%d %b %Y, %H:%M").to_string());
                    row.child(div().w(px(151.)).text_size(px(13.)).text_color(p.muted).child(modified.unwrap_or_default()))
                })
                .child(div().w(px(81.)).text_right().text_size(px(13.)).text_color(p.muted)
                    .child(entry.bytes.map(display_size).unwrap_or_default()))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if this.edit.is_some() || this.busy { return }
                    this.select(index, cx);
                    if event.click_count() == 2 {
                        this.visit(this.folder.items[index].path.clone(), cx);
                    }
                }))
        )
    }

    fn content(&self, details: bool, p: Palette, cx: &Context<Self>) -> Div {
        let body = div().flex_1().min_h_0().flex().flex_col().bg(p.card).px(px(9.));
        if let Some(preview) = &self.folder.preview {
            return body.p(px(14.)).gap(px(12.))
                .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).truncate().child(preview.name.clone()))
                .child(div().id("preview").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.preview_scroll)
                    .font_family("monospace").line_height(px(21.)).child(preview.text.clone()));
        }
        let count = self.folder.items.len();
        if count == 0 {
            let message = if self.busy { "Loading…" } else if self.error.is_some() { "Folder unavailable" }
                else if self.folder.hidden > 0 { "Only hidden items here" } else { "This folder is empty" };
            return body.items_center().justify_center().gap(px(12.)).text_color(p.muted)
                .child(icon("folder-open", 32., p.faint)).child(message);
        }
        body.child(div().flex().flex_none().items_center().h(px(40.)).gap(px(10.)).px(px(12.)).text_size(px(12.)).text_color(p.muted)
                .child(div().flex_1().child("Name"))
                .when(details, |row| row.child(div().w(px(151.)).child("Modified")))
                .child(div().w(px(81.)).text_right().child("Size")))
            .child(div().flex_1().min_h_0().child(
                uniform_list("files", count, cx.processor(move |this, range: Range<usize>, _, cx| {
                    range.map(|index| this.row(index, details, p, cx)).collect()
                })).track_scroll(&self.scroll).size_full()
            ))
    }

    fn status(&self, wide: bool, p: Palette, cx: &Context<Self>) -> Div {
        let bar = div().flex().flex_none().items_center().gap(px(8.)).px(px(16.)).h(px(36.)).border_t_1().border_color(p.line)
            .text_size(px(12.)).text_color(p.muted);
        if let Some(error) = &self.error {
            return bar.child(icon("circle-alert", 15., p.danger))
                .child(div().flex_1().truncate().text_color(p.danger).child(error.clone()))
                .child(small("dismiss", "x", "Dismiss", &p).on_click(cx.listener(|this, _, w, cx| this.cancel(w, cx))));
        }
        if self.busy { return bar.child("Loading…") }
        if let Some(preview) = &self.folder.preview {
            return bar.child(if preview.truncated { "Read only  ·  First 64 KiB" } else { "Read only  ·  UTF-8" })
                .child(div().flex_1()).when(wide, |bar| bar.child("Ctrl+E  Edit in Notepad     Esc  Close preview"));
        }
        let count = self.folder.items.len();
        let mut info = if count == 1 { "1 item".into() } else { format!("{count} items") };
        if self.folder.show_hidden { info.push_str("  ·  Showing hidden files") }
        else if self.folder.hidden > 0 { info.push_str(&format!("  ·  {} hidden", self.folder.hidden)) }
        bar.child(div().flex_1().truncate().child(info))
            .when(wide && count > 0, |bar| bar.child("Double-click or press Enter to open"))
    }
}

fn display_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if value < 1024. { break }
        value /= 1024.;
        unit = next;
    }
    if unit == "B" { format!("{bytes} B") } else { format!("{value:.1} {unit}") }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        if window.focused(cx).is_none() {
            if self.edit.is_some() { self.input.update(cx, |input, cx| input.focus(window, cx)) }
            else { self.focus.focus(window, cx) }
        }
        let width = titlebar::content_bounds(window).size.width;
        let wide = width >= px(740.);
        let body = div().flex_1().min_h_0().flex()
            .when(wide, |root| root.child(self.sidebar(p, cx)))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(self.toolbar(wide, p, cx))
                .child(self.content(width >= px(570.), p, cx))
                .child(self.status(wide, p, cx)));
        div().id("files").track_focus(&self.focus).capture_key_down(cx.listener(Self::key))
            .size_full().flex().flex_col().bg(p.page).text_color(p.text)
            .font_family(varco_ui::assets::FONT).text_size(px(14.))
            .when(titlebar::visible(window), |el| el.child(titlebar::bar(window, cx, &p, "folder", TITLE, None)))
            .child(body)
            .children(titlebar::resize_handles(window))
    }
}

fn main() {
    varco_ui::run(|cx| {
        let bounds = Bounds::centered(None, size(px(920.), px(640.)), cx);
        let options = WindowOptions {
            app_id: Some("varco-files".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(360.), px(250.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            window.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                Files::new(window, cx)
            })
        }).expect("open Varco Files");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::{History, Move, Path, display_size};

    #[test]
    fn back_forward_and_a_new_branch() {
        let mut history = History::default();
        let (a, b, c) = (Path::new("/a"), Path::new("/b"), Path::new("/c"));
        history.record(a, b, Move::Visit(b.to_owned()));
        history.record(b, a, Move::Back);
        assert!(history.back.is_empty());
        assert_eq!(history.forward, [b]);
        history.record(a, b, Move::Forward);
        assert_eq!(history.back, [a]);
        history.record(b, a, Move::Back);
        history.record(a, c, Move::Visit(c.to_owned()));
        assert!(history.forward.is_empty());
        assert_eq!(history.back, [a]);
    }

    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(display_size(1023), "1023 B");
        assert_eq!(display_size(1536), "1.5 KiB");
    }
}
