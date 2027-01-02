//! How the window looks. Nothing in here touches the disk.

use crate::band::{GAP, Grid, PAD};
use crate::folder::{At, Item, Sort, display_size, glyph_of, items_of};
use crate::places::Place;
use crate::quick::{Content, small, vector};
use crate::{Act, Ask, Choose, Edit, Files, quoted};
use chrono::{DateTime, Local, NaiveDateTime};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, SystemTime};
use varco_documents::transfer::{Clash, display_name};
use varco_documents::Kind;
use varco_ui::controls::{Tone, banner, button, danger, dialog, empty, field, foot_action, foot_held, heading, icon, opener, panel, plain, reachable, side, side_over, side_row, small as small_tool, spinner, tip, tool, veil};
use varco_ui::menu::{self, Row};
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;

/// What is being dragged: the selection, or the one item under the pointer.
#[derive(Clone)]
pub struct Dragged(Rc<Vec<(PathBuf, bool)>>);

struct DragView {
    label: String,
    at: Point<Pixels>,
}

impl Render for DragView {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        div().pl(self.at.x + px(12.)).pt(self.at.y + px(10.)).child(
            div().px(px(12.)).py(px(6.)).rounded(px(size::RADIUS)).bg(p.fill).text_color(p.on_fill)
                .font_family(varco_ui::assets::FONT).text_size(px(size::TEXT)).child(self.label.clone()))
    }
}

fn day(time: SystemTime) -> String {
    let time = DateTime::<Local>::from(time);
    let today = Local::now().date_naive();
    match (today - time.date_naive()).num_days() {
        0 => time.format("Today, %H:%M").to_string(),
        1 => time.format("Yesterday, %H:%M").to_string(),
        _ if time.date_naive().format("%Y").to_string() == today.format("%Y").to_string() => time.format("%-d %b").to_string(),
        _ => time.format("%-d %b %Y").to_string(),
    }
}

fn thrown(text: &str) -> String {
    let time = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").ok().and_then(|time| time.and_local_timezone(Local).earliest());
    time.map(|time| day(time.into())).unwrap_or_default()
}

/// A file of words, which Notepad opens whatever a double click does with it.
fn written(item: &Item) -> bool {
    !item.folder && matches!(item.kind(), Some(Kind::Html | Kind::Markdown | Kind::Table(_) | Kind::Notebook)) || vector(item) || item.name.ends_with(".txt")
}

type Rows = Vec<Option<Row>>;

impl Files {
    fn folder_title(&self) -> String {
        match &self.at {
            At::Trash => "Trash".into(),
            At::Folder(dir) if dir == Path::new("/") => "Computer".into(),
            At::Folder(dir) => self.name_of(dir),
        }
    }

    // ---- The menus

    fn entry(&self, glyph: &'static str, label: impl Into<SharedString>, key: &'static str, act: Act, cx: &Context<Self>) -> Row {
        let files = cx.entity();
        menu::row(glyph, label, key, move |window, cx| files.update(cx, |files, cx| files.act(act, window, cx)))
    }

    /// What can be done with what is chosen, or with the folder when nothing is.
    fn entries(&self, cx: &Context<Self>) -> Rows {
        let entry = |glyph, label: &'static str, key, act| Some(self.entry(glyph, label, key, act, cx));
        let chosen = self.chosen();
        let many = !matches!(self.choose, Some(Choose::File | Choose::Folder | Choose::Save));
        if self.at == At::Trash {
            if chosen.is_empty() {
                return if self.items.is_empty() { vec![] } else { vec![entry("check-check", "Select all", "Ctrl+A", Act::SelectAll)] };
            }
            let gone = self.entry("trash", "Delete for good…", "Delete", Act::Delete, cx).danger();
            return vec![entry("undo-2", "Restore", "", Act::Restore), entry("eye", "Quick look", "Space", Act::Look), None, Some(gone)];
        }
        if chosen.is_empty() {
            let mut rows = self.making(cx);
            if many && !self.items.is_empty() { rows.push(entry("check-check", "Select all", "Ctrl+A", Act::SelectAll)) }
            rows.push(None);
            if self.choose.is_none() { rows.push(entry("terminal", "Open Terminal here", "Ctrl+T", Act::Terminal)) }
            rows.push(entry("link", "Copy path", "Ctrl+Shift+C", Act::CopyPath));
            return rows;
        }
        let one = if let [one] = &chosen[..] { Some(one) } else { None };
        let mut rows = vec![entry(if one.is_some_and(|one| one.folder) { "folder-open" } else { "external-link" }, "Open", "Enter", Act::Open)];
        if let Some(one) = one {
            if self.choose.is_none() && !one.folder && crate::appimage::matches(&one.path) {
                rows[0] = entry("package", "Review and install…", "Enter", Act::Open);
            }
            rows.push(entry("eye", "Quick look", "Space", Act::Look));
            if written(one) { rows.push(entry("file-pen", "Edit in Notepad", "Ctrl+E", Act::Edit)) }
            if self.search.is_some() { rows.push(entry("folder", "Show in its folder", "", Act::Reveal)) }
            if one.folder {
                if self.pinned.contains(&one.path) { rows.push(entry("pin-off", "Unpin from the side", "", Act::Unpin)) }
                else if !self.personal.iter().any(|place| place.path == one.path) { rows.push(entry("pin", "Pin to the side", "", Act::Pin)) }
            }
        }
        rows.extend([None, entry("scissors", "Cut", "Ctrl+X", Act::Cut), entry("copy", "Copy", "Ctrl+C", Act::Copy), entry("layers", "Duplicate", "Ctrl+D", Act::Duplicate)]);
        if one.is_some() { rows.push(entry("pencil", "Rename", "F2", Act::Rename)) }
        if self.choose.is_none() {
            if chosen.iter().any(Item::archive) { rows.push(entry("folder-open", "Extract here", "Ctrl+Shift+E", Act::Extract)) }
            rows.push(entry("archive", "Compress", "Ctrl+Shift+A", Act::Compress));
        }
        rows.push(None);
        if self.choose.is_none() { rows.push(entry("terminal", "Open Terminal here", "Ctrl+T", Act::Terminal)) }
        rows.extend([entry("link", "Copy path", "Ctrl+Shift+C", Act::CopyPath), None, entry("trash", "Move to the trash", "Delete", Act::Trash)]);
        rows
    }

    fn making(&self, cx: &Context<Self>) -> Rows {
        vec![
            Some(self.entry("folder-plus", "New folder", "Ctrl+Shift+N", Act::NewFolder, cx)),
            Some(self.entry("file", "New text file", "Ctrl+Alt+N", Act::NewFile, cx)),
            Some(self.entry("clipboard-paste", "Paste", "Ctrl+V", Act::Paste, cx)),
            Some(self.entry("undo-2", "Undo", "Ctrl+Z", Act::Undo, cx).off(self.undo.is_empty())),
        ]
    }

    /// Everything that has no place in the bar. In a narrow window that is more.
    fn more(&self, wide: bool, cx: &Context<Self>) -> Rows {
        let entry = |glyph, label: &'static str, key, act| self.entry(glyph, label, key, act, cx);
        let folder = self.at != At::Trash;
        let mut rows: Rows = vec![];
        if !wide {
            let up = matches!(&self.at, At::Folder(dir) if dir.parent().is_some());
            rows.extend([
                Some(entry("arrow-left", "Back", "Alt+←", Act::Back).off(self.back.is_empty())),
                Some(entry("arrow-right", "Forward", "Alt+→", Act::Forward).off(self.forward.is_empty())),
                Some(entry("arrow-up", "Folder above", "Alt+↑", Act::Up).off(!up)),
                Some(entry("folder-input", "Type a path", "Ctrl+L", Act::Location)),
                Some(if self.grid { entry("list", "As a list", "Ctrl+1", Act::List) } else { entry("layout-grid", "As a grid", "Ctrl+2", Act::Grid) }),
                None,
            ]);
        }
        if folder { rows.extend(self.making(cx)); rows.push(None) }
        rows.extend(Sort::ALL.iter().map(|(sort, _)| {
            let (label, one, other) = match sort {
                Sort::Name => ("Sort by name", "A to Z", "Z to A"),
                Sort::Modified => ("Sort by date", "Newest first", "Oldest first"),
                Sort::Size => ("Sort by size", "Largest first", "Smallest first"),
                Sort::Kind => ("Sort by kind", "A to Z", "Z to A"),
            };
            let on = self.sort == *sort;
            Some(entry("", label, if !on { "" } else if self.down { other } else { one }, Act::Order(*sort)).checked(on))
        }));
        if folder {
            let label = if self.hidden > 0 { format!("Hidden files ({})", self.hidden) } else { "Hidden files".into() };
            rows.push(Some(self.entry("", label, "Ctrl+H", Act::Hidden, cx).checked(self.show_hidden)));
        }
        rows.push(None);
        if self.choose.is_none() {
            if folder { rows.push(Some(entry("terminal", "Open Terminal here", "Ctrl+T", Act::Terminal))) }
            rows.push(Some(entry("app-window", "New window", "Ctrl+N", Act::NewWindow)));
        }
        rows.push(Some(entry("refresh-cw", "Refresh", "F5", Act::Refresh)));
        if !wide { rows.extend([None, Some(menu::row("", self.status(), "", |_, _| {}).off(true))]) }
        rows
    }

    pub fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        menu::show(self.entries(cx), at, window, cx);
    }

    /// From the keyboard: beside the item where the cursor is, or in the corner of the list.
    pub fn menu_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let area = self.area.get();
        let mut place = area.origin + point(px(44.), px(28.));
        if !self.selected.is_empty() {
            place += self.scroll.0.borrow().base_handle.offset();
            place += match self.tiles {
                Some(grid) => point(px((self.cursor % grid.columns) as f32 * grid.step().0), px((self.cursor / grid.columns) as f32 * grid.step().1)),
                None => point(px(0.), px(self.cursor as f32 * size::ROW)),
            };
        }
        place.y = place.y.clamp(area.top(), area.bottom().max(area.top()));
        self.open_menu(place, window, cx);
    }

    // ---- Dragging

    /// Files dropped on a folder: moved within a disk and copied between two, unless a key says which.
    fn dropped(&mut self, paths: Vec<PathBuf>, dir: PathBuf, inside: bool, window: &Window, cx: &mut Context<Self>) {
        use std::os::unix::fs::MetadataExt;
        if paths.iter().any(|path| *path == dir) || inside && paths.iter().all(|path| path.parent() == Some(&dir)) { return }
        let device = |path: &Path| path.symlink_metadata().ok().map(|meta| meta.dev());
        let m = window.modifiers();
        let keep = m.control || !m.shift && (!inside || paths.first().and_then(|path| device(path)) != std::fs::metadata(&dir).ok().map(|meta| meta.dev()));
        self.transfer(paths, dir, keep, None, cx);
    }

    fn target<E: InteractiveElement + Sized>(&self, el: E, dir: Option<PathBuf>, p: &Palette, cx: &Context<Self>) -> E {
        let (wash, line) = (p.selected, p.accent);
        let light = move |style: StyleRefinement| style.bg(wash).border_color(line);
        let to = dir.clone();
        el.drag_over::<Dragged>(move |style, _, _, _| light(style)).drag_over::<ExternalPaths>(move |style, _, _, _| light(style))
            .on_drop(cx.listener(move |this, dragged: &Dragged, window, cx| {
                cx.stop_propagation();
                let paths = dragged.0.iter().map(|(path, _)| path.clone()).collect();
                match &dir {
                    Some(dir) => this.dropped(paths, dir.clone(), true, window, cx),
                    None if this.at != At::Trash => this.trash(paths, cx),
                    None => {}
                }
            }))
            .on_drop(cx.listener(move |this, dragged: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                let paths = dragged.paths().to_vec();
                match &to {
                    Some(dir) => this.dropped(paths, dir.clone(), false, window, cx),
                    None => this.trash(paths, cx),
                }
            }))
    }

    // ---- The parts of the window

    fn sidebar(&self, p: &Palette, cx: &Context<Self>) -> Div {
        // The place this folder is in: of those above it, the nearest.
        let places = self.personal.iter().chain(&self.disks).map(|place| &place.path).chain(&self.pinned).filter(|path| !path.as_os_str().is_empty());
        let here = if let At::Folder(dir) = &self.at { places.filter(|path| dir.starts_with(path)).max_by_key(|path| path.components().count()) } else { None };
        let row = |id: String, place: &Place, pinned: bool| {
            let path = place.path.clone();
            let (unpin, open) = (path.clone(), path.clone());
            let group = SharedString::from(id.clone());
            let row = side_row(SharedString::from(id), place.glyph, place.name.clone(), here == Some(&place.path), p).group(group.clone())
                .on_click(cx.listener({ let disk = place.disk.clone(); move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    match &disk { Some(disk) if disk.path.is_none() => this.mount(disk.clone(), cx), _ => this.go(path.clone(), false, cx) }
                }}))
                .children(place.disk.clone().filter(|disk| disk.path.is_some()).map(|disk| small_tool("eject", "eject", if disk.away { "Eject" } else { "Let go" }, p)
                    .on_click(cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.eject(disk.clone(), cx); }))))
                .when(place.disk.as_ref().is_some_and(|disk| disk.path.is_some()), |row| row.pr(px(4.)))
                .when(pinned, |row| row.pr(px(4.)).child(div().invisible().group_hover(group, |el| el.visible()).child(
                    small_tool("unpin", "x", "Unpin", p).on_click(cx.listener({ let path = unpin.clone(); move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.unpin(&path, cx);
                    }}))))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |_, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        let (files, other, open, unpin) = (cx.entity(), cx.entity(), open.clone(), unpin.clone());
                        menu::show(vec![
                            Some(menu::row("folder-open", "Open", "", move |_, cx| files.update(cx, |files, cx| files.go(open.clone(), false, cx)))),
                            Some(menu::row("pin-off", "Unpin from the side", "", move |_, cx| other.update(cx, |files, cx| files.unpin(&unpin, cx)))),
                        ], event.position, window, cx);
                    })));
            self.target(row, Some(place.path.clone()).filter(|path| !path.as_os_str().is_empty()), p, cx)
        };
        let wash = p.selected;
        let applications = side_row("applications", "layout-grid", "Applications", false, p)
            .on_click(cx.listener(|this, _, _, cx| this.applications(&[], cx)))
            .drag_over::<Dragged>(move |style, _, _, _| style.bg(wash))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(wash))
            .on_drop(cx.listener(|this, dragged: &Dragged, _, cx| {
                cx.stop_propagation();
                let paths: Vec<_> = dragged.0.iter().map(|(path, _)| path.clone()).collect();
                this.applications(&paths, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                cx.stop_propagation();
                this.applications(paths.paths(), cx);
            }));
        let trash = side_row("trash", "trash", "Trash", self.at == At::Trash, p).on_click(cx.listener(|this, _, window, cx| {
            this.focus.focus(window, cx);
            this.show(At::Trash, crate::Step::Visit, vec![], false, cx);
        }));
        side(p).pr_0()
            .child(div().id("places").flex_1().min_h_0().flex().flex_col().gap(px(1.)).pr(px(8.)).overflow_y_scroll()
                .children(self.personal.iter().map(|place| row(format!("place-{}", place.name), place, false)))
                .when(self.choose.is_none(), |el| el.child(applications))
                .children(self.pinned.iter().map(|path| {
                    row(format!("pin-{}", path.display()), &Place { name: display_name(path), glyph: "folder", path: path.clone(), disk: None }, true)
                }))
                .child(heading("Disks", p).px(px(10.)).pt(px(14.)).pb(px(6.)))
                .children(self.disks.iter().map(|place| row(format!("disk-{}-{}", place.name, place.path.display()), place, false)))
                .when(self.choose.is_none(), |el| el.child(self.target(trash, None, p, cx))))
            .child(div().flex().flex_col().flex_none().gap(px(12.)).pt(px(8.)).pl(px(10.)).pr(px(12.)).pb(px(4.)).text_size(px(size::SMALL)).line_height(px(16.)).text_color(p.muted)
                .children(self.working(p, cx)).child(div().truncate().child(self.status())))
    }

    /// The folders on the way to this one, each a place to go or to drop on.
    fn crumbs(&self, room: f32, active: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let At::Folder(dir) = &self.at else { return div() };
        let mut parts: Vec<(String, PathBuf)> = Vec::new();
        for path in dir.ancestors() {
            // A disk is where its folders begin, as the home is.
            let start = path == self.home || self.disks.iter().any(|disk| disk.path == path);
            parts.push((if path == self.home { "Home".into() } else if start { self.name_of(path) } else { display_name(path) }, path.to_owned()));
            if start { break }
        }
        parts.reverse();
        // As many as fit, the last ones. The first of the others stays reachable behind the dots.
        let width = |name: &str| name.chars().count().min(26) as f32 * 7.4 + 24.;
        let mut used = 24.;
        let mut from = parts.len() - 1;
        while from > 0 && used + width(&parts[from - 1].0) + width(&parts[parts.len() - 1].0) < room {
            from -= 1;
            used += width(&parts[from].0);
        }
        let hover = p.hover;
        let before = (from > 0).then(|| ("…".to_owned(), parts[from - 1].1.clone()));
        let shown: Vec<_> = before.into_iter().chain(parts.into_iter().skip(from)).collect();
        let end = shown.len() - 1;
        div().flex().min_w_0().items_center().gap(px(2.)).px(px(4.)).children(shown.into_iter().enumerate().map(|(i, (name, path))| {
            let to = path.clone();
            let part = reachable(div().id(("crumb", i)), p).role(Role::Button).aria_label(name.clone())
                .min_w_0().max_w(px(230.)).truncate().px(px(5.)).py(px(3.)).rounded(px(size::RADIUS)).cursor_pointer()
                .border_1().border_color(transparent_black())
                .map(|el| if i == end { el.font_weight(FontWeight::SEMIBOLD).when(!active, |el| el.text_color(p.muted)) } else { el.text_color(p.muted) })
                .hover(move |s| s.bg(hover)).child(name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.go(to.clone(), false, cx);
                }));
            div().flex().items_center().gap(px(2.)).min_w_0().when(i != end, |el| el.flex_none())
                .when(i > 0, |el| el.child(icon("chevron-right", 12., p.faint)))
                .child(self.target(part, Some(path), p, cx))
        }))
    }

    /// The one bar: where one is, and what is done most. The rest is behind its dots.
    fn bar(&self, width: f32, wide: bool, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let bar = titlebar::bar("bar", window, cx);
        let (open, active) = (menu::opened("more", window, cx), window.is_window_active());
        let cx = &*cx;
        let act = |act: Act| cx.listener(move |this: &mut Files, _: &ClickEvent, window: &mut Window, cx: &mut Context<Files>| this.act(act, window, cx));
        let trash = self.at == At::Trash;
        let files = cx.entity();
        let more = menu::opens(opener("more", "ellipsis", "More", open, p), move |_, cx| {
            let files = files.clone();
            files.update(cx, |files, cx| files.more(wide, cx))
        });
        let close = cx.listener(|this: &mut Files, _: &ClickEvent, _: &mut Window, cx: &mut Context<Files>| this.leave(cx));
        let captions = if self.choose.is_some() { titlebar::closing(window, p, close) } else { titlebar::captions(window, p, close) };
        let grid = || if self.grid { tool("list", "list", "As a list  Ctrl+1", true, p).on_click(act(Act::List)) } else { tool("grid", "layout-grid", "As a grid  Ctrl+2", true, p).on_click(act(Act::Grid)) };
        let bar = match (&self.edit, &self.search) {
            (Some(Edit::Location), _) => bar.child(field(&self.input, None, true, p).flex_1().min_w_0()),
            (_, Some(_)) => bar.child(titlebar::search(&self.search_input, "", window, cx, p, cx.listener(|this, _, window, cx| this.close_search(window, cx)))),
            _ => {
                let bar = if wide {
                    bar.child(tool("back", "arrow-left", "Back  Alt+←", !self.back.is_empty(), p).on_click(act(Act::Back)))
                        .child(tool("forward", "arrow-right", "Forward  Alt+→", !self.forward.is_empty(), p).on_click(act(Act::Forward)))
                } else {
                    bar.child(tool("places-open", "panel-left", "Places", true, p).on_click(cx.listener(|this, _, _, cx| { this.places = !this.places; cx.notify() })))
                };
                let bar = if trash || !wide { bar.child(titlebar::title(self.folder_title(), window, p)) } else { bar.child(self.crumbs(width - 330., active, p, cx)) };
                // Beside the path one types another. Farther the bar moves the window, as everywhere.
                let bar = bar.when(!trash && wide, |bar| bar.child(div().id("type").flex_1().min_w(px(16.)).max_w(px(140.)).h(px(size::CONTROL)).cursor_text().tooltip(tip("Type a path  Ctrl+L"))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default()).on_click(act(Act::Location))));
                let bar = bar.child(div().flex_1());
                if trash {
                    bar.when(!self.selected.is_empty(), |bar| bar.child(plain("restore", "Restore", p).on_click(act(Act::Restore))))
                        .when(!self.items.is_empty(), |bar| bar.child(danger("empty", "Empty", p).on_click(act(Act::EmptyTrash))))
                } else {
                    bar.child(tool("search", "search", "Search  Ctrl+F", true, p).on_click(act(Act::Search)))
                }
            }
        };
        bar.when(wide, |bar| bar.child(grid())).child(more).children(captions)
    }

    /// What every item answers to, in the list and in the grid.
    fn live(&self, el: Stateful<Div>, index: usize, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let item = &self.items[index];
        let chosen = self.selected.contains(&item.path);
        let hover = p.hover;
        let el = el.border_1().border_color(if index == self.cursor && chosen && self.selected.len() > 1 { p.accent.opacity(0.5) } else { transparent_black() })
            .when(chosen, |el| el.bg(p.selected)).when(!chosen, |el| el.hover(move |s| s.bg(hover)))
            .when(self.cut.contains(&item.path), |el| el.opacity(0.5))
            .role(Role::ListItem).aria_label(item.name.clone()).aria_selected(chosen)
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| {
                // The one under the pointer, unless it is part of what is chosen already.
                if this.items.get(index).is_some_and(|item| !this.selected.contains(&item.path)) { this.select(index, cx) }
                this.on_item = true;
                this.focus.focus(window, cx);
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if this.banded() { return }
                if this.edit.is_none() { this.focus.focus(window, cx) }
                this.click(index, event, window, cx);
            }));
        if item.folder && self.still() { self.target(el, Some(item.path.clone()), p, cx) } else { el }
    }

    /// Items can be dragged, and folders take what is dropped on them.
    fn still(&self) -> bool {
        self.at != At::Trash && self.choose.is_none() && self.edit.is_none()
    }

    /// What an item is dragged by, its picture and its name. From anywhere else the mouse draws a rectangle.
    fn grip(&self, el: Stateful<Div>, index: usize, dragged: &Dragged, cx: &Context<Self>) -> Stateful<Div> {
        if !self.still() { return el }
        let item = &self.items[index];
        let dragged = if self.selected.contains(&item.path) { dragged.clone() } else { Dragged(Rc::new(vec![(item.path.clone(), item.folder)])) };
        el.on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.gripped = true)).on_drag(dragged, |dragged, at, _, cx| {
            let label = quoted(&dragged.0.iter().map(|(path, _)| path.clone()).collect::<Vec<_>>());
            cx.new(|_| DragView { label, at })
        }).external_drag_payload::<Dragged>(|dragged, _, _| Some(ExternalDragPayload::Files(FileDragPaths::new(dragged.0.iter().cloned()))))
    }

    fn name(&self, item: &Item, p: &Palette) -> Option<Div> {
        let Some(Edit::Rename(path)) = &self.edit else { return None };
        (*path == item.path).then(|| field(&self.input, None, true, p).h(px(28.)).w_full().line_height(px(18.)))
    }

    fn row(&self, index: usize, dragged: &Dragged, details: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let item = &self.items[index];
        let note = |text: String| div().flex_none().truncate().text_size(px(size::SMALL)).text_color(p.muted).child(text);
        let when = match &item.trashed { Some(trashed) => thrown(&trashed.deleted), None => item.modified.map(day).unwrap_or_default() };
        let glyph = icon(item.glyph(), 16., if item.folder { p.folder } else { p.muted });
        let row = div().id(index).size_full().flex().items_center().gap(px(10.)).px(px(11.)).rounded(px(size::RADIUS))
            .child(div().flex_1().min_w_0().h_full().flex().items_center().gap(px(8.)).child(match self.name(item, p) {
                Some(input) => div().flex_1().flex().items_center().gap(px(8.)).child(glyph).child(input).into_any_element(),
                None => self.grip(div().id(("grip", index)).min_w_0().h_full().flex().items_center().gap(px(10.)).child(glyph).child(div().min_w_0().truncate().child(item.name.clone())), index, dragged, cx).into_any_element(),
            }).when(item.link, |el| el.child(icon("link", 12., p.faint)))
              .when_some(item.place.clone().filter(|place| !place.is_empty()), |el, place| el.child(div().flex_1().min_w_0().truncate().text_size(px(size::SMALL)).text_color(p.muted).child(place))))
            .when(details, |row| row.child(note(when).w(px(150.))))
            .child(note(item.bytes.map(display_size).unwrap_or_default()).w(px(72.)).text_right());
        div().h(px(size::ROW)).child(self.live(row, index, p, cx))
    }

    fn tile(&mut self, index: usize, grid: Grid, dragged: &Dragged, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let item = self.items[index].clone();
        let pictured = matches!(item.kind(), Some(Kind::Image | Kind::Video | Kind::Pdf)) && !vector(&item);
        // Asked again only when the file has changed; the old one stays until then, so nothing jumps.
        if pictured && self.small.get(&item.path).is_none_or(|(time, _)| *time != item.modified) {
            let old = self.small.remove(&item.path).and_then(|(_, image)| image);
            self.small.insert(item.path.clone(), (item.modified, old));
            self.wanted.push(item.clone());
            self.draw_small(cx);
        }
        let (wide, high) = Grid::picture(grid.tile.0);
        // The plate of the tile has a pixel of its own at the edge.
        let inside = PAD - 1.;
        let picture = match self.small.get(&item.path) {
            Some((_, Some(image))) => img(image.clone()).max_w_full().max_h_full().object_fit(ObjectFit::Contain).rounded(px(4.)).into_any_element(),
            _ if vector(&item) => img(item.path.clone()).size(px(high * 0.8)).object_fit(ObjectFit::Contain).into_any_element(),
            _ => icon(item.glyph(), if item.folder { 64. } else { 40. }, if item.folder { p.folder } else { p.faint }).into_any_element(),
        };
        let naming = self.name(&item, p);
        let long = item.name.chars().count() as f32 * 7. > wide;
        let held = div().id(("grip", index)).w_full().flex().flex_col().items_center().gap(px(PAD))
            .child(div().flex().flex_none().items_center().justify_center().w(px(wide)).h(px(high)).child(picture))
            .child(match naming {
                Some(input) => div().w_full().h(px(18.)).flex().items_center().child(input),
                None => div().max_w_full().h(px(18.)).line_height(px(18.)).truncate().child(item.name.clone()),
            });
        let tile = div().id(index).flex().flex_none().flex_col().items_center().w(px(grid.tile.0)).h(px(grid.tile.1)).p(px(inside)).rounded(px(size::RADIUS)).child(self.grip(held, index, dragged, cx));
        self.live(tile, index, p, cx).when(long, |tile| tile.tooltip(tip(item.name.replace("  ", " "))))
    }

    /// Two at a time: a folder of photographs must not take the whole computer.
    fn draw_small(&mut self, cx: &mut Context<Self>) {
        while self.drawing < 2 && let Some(item) = self.wanted.pop() {
            self.drawing += 1;
            let path = item.path.clone();
            let task = cx.background_executor().spawn(async move { small(&item) });
            cx.spawn(async move |this, cx| {
                let image = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.drawing -= 1;
                    match this.small.get_mut(&path) {
                        Some(slot) => this.retired.extend(std::mem::replace(&mut slot.1, image)),
                        // Another folder is on show by now.
                        None => this.retired.extend(image),
                    }
                    this.draw_small(cx);
                    cx.notify();
                });
            }).detach();
        }
    }

    /// The small pictures far from what is on show go: a folder may have thousands.
    fn forget_far(&mut self, shown: Range<usize>) {
        if self.small.len() < 400 { return }
        let near: HashSet<&PathBuf> = self.items[shown.start.saturating_sub(120)..(shown.end + 120).min(self.items.len())].iter().map(|item| &item.path).collect();
        let far: Vec<PathBuf> = self.small.keys().filter(|path| !near.contains(path)).cloned().collect();
        self.wanted.retain(|item| !far.contains(&item.path));
        self.retired.extend(far.iter().filter_map(|path| self.small.remove(path)?.1));
    }

    fn content(&mut self, width: f32, full: f32, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let details = full >= 520. && width >= 480.;
        let count = self.items.len();
        let folder = if let At::Folder(dir) = &self.at { Some(dir.clone()) } else { None };
        let body = div().id("content").size_full().flex().flex_col().border_1().border_color(transparent_black())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event, _, cx| this.band_from(event, cx)))
            .on_click(cx.listener(|this, _, window, cx| {
                if this.banded() { return }
                this.focus.focus(window, cx);
                if this.edit.is_none() { this.selected.clear() }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                // The item has heard of it before.
                if !std::mem::take(&mut this.on_item) { this.selected.clear() }
                this.open_menu(event.position, window, cx);
            }));
        let body = match folder { Some(dir) if self.choose.is_none() => self.target(body, Some(dir), p, cx), _ => body };
        self.tiles = self.grid.then(|| Grid::of(width - 26.));
        if count == 0 {
            let button_new = button("first", "New folder", false, p).mt(px(12.)).on_click(cx.listener(|this, _, window, cx| this.act(Act::NewFolder, window, cx)));
            let turning = |id: &'static str| div().size_full().flex().items_center().justify_center().child(spinner(id, 20., p.muted));
            return body.child(match &self.search {
                _ if self.loading => turning("loading"),
                Some(search) if search.running => turning("searching"),
                Some(search) if !search.words.trim().is_empty() => empty("search", "Nothing found", format!("No name in “{}” or below has these words.", self.folder_title()), p),
                _ if self.at == At::Trash => empty("trash", "The trash is empty", "What you delete comes here first, and can be restored.", p),
                _ if self.hidden > 0 => empty("eye-off", "Only hidden items here", "Their names begin with a dot. Press Ctrl+H to show them.", p),
                _ => empty("folder", "This folder is empty", "Drop files here, paste them, or make a folder.", p).child(button_new),
            });
        }
        let dragged = Dragged(Rc::new(self.items.iter().filter(|item| self.selected.contains(&item.path)).map(|item| (item.path.clone(), item.folder)).collect()));
        let p = *p;
        if let Some(grid) = self.tiles {
            let columns = grid.columns;
            let list = uniform_list("grid", count.div_ceil(columns), cx.processor(move |this, range: Range<usize>, _, cx| {
                this.forget_far(range.start * columns..range.end * columns);
                range.map(|line| div().flex().gap(px(GAP.0)).pb(px(GAP.1)).children((line * columns..((line + 1) * columns).min(this.items.len())).map(|index| this.tile(index, grid, &dragged, &p, cx)))).collect()
            })).track_scroll(&self.scroll).size_full();
            return body.pt(px(3.)).px(px(11.)).child(self.with_band(list, &p, cx));
        }
        let head = |sort: Sort, label: &'static str| {
            let on = self.sort == sort;
            let hover = p.text;
            reachable(div().id(label), &p).role(Role::Button).aria_label(label).flex().items_center().gap(px(4.)).rounded(px(4.)).cursor_pointer().hover(move |s| s.text_color(hover)).child(label)
                .when(on, |el| el.text_color(p.text).child(icon(if self.down { "arrow-up" } else { "arrow-down" }, 12., p.text)))
                .on_click(cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.order(sort, cx) }))
        };
        let trash = self.at == At::Trash;
        let list = uniform_list("files", count, cx.processor(move |this, range: Range<usize>, _, cx| {
            range.filter(|index| *index < this.items.len()).map(|index| this.row(index, &dragged, details, &p, cx)).collect()
        })).track_scroll(&self.scroll).size_full();
        // In a narrow window the names begin at once, and the order is behind the dots.
        body.when(full >= size::FOLD, |body| body.child(div().flex().flex_none().items_center().h(px(28.)).gap(px(10.)).px(px(19.)).text_size(px(size::SMALL)).text_color(p.muted)
                .border_b_1().border_color(if self.scrolled() { p.line } else { transparent_black() })
                .child(div().flex_1().flex().child(head(Sort::Name, "Name")))
                .when(details, |row| row.child(div().w(px(150.)).flex().child(if trash { div().child("Deleted").into_any_element() } else { head(Sort::Modified, "Modified").into_any_element() })))
                .child(div().w(px(72.)).flex().justify_end().child(head(Sort::Size, "Size")))))
            .child(div().flex_1().min_h_0().flex().flex_col().px(px(7.)).pb(px(4.)).child(self.with_band(list, &p, cx)))
    }

    fn scrolled(&self) -> bool {
        titlebar::scrolled(&self.scroll.0.borrow().base_handle)
    }

    /// What ends at once needs no bar.
    fn slow(&self) -> impl Iterator<Item = &crate::Job> {
        self.jobs.iter().filter(|job| job.since.elapsed() > Duration::from_millis(400))
    }

    fn working(&self, p: &Palette, cx: &Context<Self>) -> Vec<Div> {
        self.slow().map(|job| {
            let progress = job.progress.clone();
            let stopping = progress.cancel.load(Relaxed);
            let (done, total) = (progress.done.load(Relaxed), progress.total.load(Relaxed));
            div().flex().flex_col().gap(px(4.))
                .child(div().flex().items_center().gap(px(4.))
                    .child(div().flex_1().min_w_0().line_clamp(2).text_color(p.text).child(if stopping { "Stopping…".into() } else { job.label.clone() }))
                    .child(small_tool(("stop", job.id), "x", "Stop", p).mr(px(-4.)).on_click(cx.listener(move |_, _, _, cx| { progress.cancel.store(true, Relaxed); cx.notify() }))))
                .child(div().h(px(4.)).w_full().rounded_full().bg(p.selected).child(div().h_full().rounded_full().bg(p.accent).w(relative(job.progress.fraction()))))
                .when(total > 0, |el| el.child(div().truncate().child(format!("{} of {}", display_size(done), display_size(total)))))
        }).collect()
    }

    /// What just happened, or in a narrow window what is going on, over the foot of the list.
    fn message(&self, wide: bool, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        if let Some(note) = self.note.as_ref().filter(|note| matches!(note.tone, Tone::Good | Tone::Info)) {
            let undo = (note.undo && !self.undo.is_empty()).then(|| foot_action("undo", "Undo", p).tooltip(tip("Undo  Ctrl+Z")).on_click(cx.listener(|this, _, window, cx| this.act(Act::Undo, window, cx))));
            return Some(foot_held(note.text.clone(), undo, p, cx.listener(|this, over: &bool, _, _| if let Some(note) = &mut this.note { note.held = *over })));
        }
        let job = self.slow().next().filter(|_| !wide)?;
        let progress = job.progress.clone();
        let text = if progress.cancel.load(Relaxed) { "Stopping…".into() } else if progress.total.load(Relaxed) > 0 { format!("{:.0}%  ·  {}", progress.fraction() * 100., job.label) } else { job.label.clone() };
        Some(foot_held(text, [foot_action("stop", "Stop", p).on_click(cx.listener(move |_, _, _, cx| { progress.cancel.store(true, Relaxed); cx.notify() }))], p, |_, _, _| {}))
    }

    /// What went wrong stays until it is read.
    fn trouble(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let note = self.note.as_ref().filter(|note| matches!(note.tone, Tone::Warning | Tone::Bad))?;
        Some(div().flex_none().px(px(8.)).pb(px(4.)).child(banner(note.tone, note.text.clone(), p)
            .when(note.undo && !self.undo.is_empty(), |el| el.child(plain("undo", "Undo", p).tooltip(tip("Undo  Ctrl+Z")).on_click(cx.listener(|this, _, window, cx| this.act(Act::Undo, window, cx)))))
            .child(small_tool("dismiss", "x", "Dismiss  Esc", p).on_click(cx.listener(|this, _, _, cx| { this.note = None; cx.notify() })))))
    }

    /// `9 items · 120 GB free`, or what is chosen.
    fn status(&self) -> String {
        let chosen: Vec<&Item> = self.items.iter().filter(|item| self.selected.contains(&item.path)).collect();
        if !chosen.is_empty() {
            let sizes: Vec<u64> = chosen.iter().filter_map(|item| item.bytes).collect();
            return format!("{} selected", chosen.len()) + &if sizes.is_empty() { String::new() } else { format!(" · {}", display_size(sizes.iter().sum())) };
        }
        match &self.search {
            Some(search) if search.more => format!("The first {} found", self.items.len()),
            Some(search) if !search.words.trim().is_empty() => format!("{} found{}", self.items.len(), if search.running { ", still looking" } else { "" }),
            _ => items_of(self.items.len()) + &self.free.map(|free| format!(" · {} free", display_size(free))).unwrap_or_default(),
        }
    }

    /// Below the list while another program waits for an answer.
    fn answer_bar(&self, choose: Choose, p: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        let answer = self.answer(cx);
        let (label, hint) = match choose {
            Choose::File | Choose::Files => ("Open", String::new()),
            Choose::Folder => ("Choose", answer.first().map(|path| self.name_of(path)).unwrap_or_default()),
            Choose::Save => ("Save", String::new()),
        };
        let ready = !answer.is_empty();
        let confirm = button("answer", label, true, p).when(!ready, |el| el.opacity(0.4)).on_click(cx.listener(|this, _, window, cx| this.choose_now(window, cx)));
        div().flex().flex_none().items_center().gap(px(8.)).px(px(12.)).h(px(52.)).border_t_1().border_color(p.line)
            .map(|el| if choose == Choose::Save { el.child(field(&self.name_input, None, self.name_input.focus_handle(cx).is_focused(window), p).flex_1().min_w_0()) }
                else { el.child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(hint)) })
            .child(button("leave", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| this.leave(cx))))
            .child(confirm)
    }

    fn sheet(&self, p: &Palette, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let quick = self.quick.as_ref()?;
        let item = self.items.iter().find(|item| item.path == quick.path)?;
        let mut facts = vec![item.kind_name()];
        match &quick.content {
            Content::Folder { bytes, files } => facts.push(format!("{} files, {}", files, display_size(*bytes))),
            Content::Archive { rows, more: false } => facts.push(items_of(rows.iter().filter(|row| !row.folder).count())),
            Content::Picture(_, Some((w, h))) => facts.push(format!("{w} × {h}")),
            _ => {}
        }
        facts.extend(item.bytes.map(display_size));
        facts.extend(item.modified.map(|time| DateTime::<Local>::from(time).format("%-d %b %Y, %H:%M").to_string()));
        let note = |glyph: &str, text: String| empty(glyph, text, "", p);
        let body = div().id("quick-body").flex_1().min_h_0().px(px(20.)).pb(px(20.)).pt(px(4.)).track_scroll(&self.quick_scroll);
        let body = match &quick.content {
            Content::Loading => body.flex().items_center().justify_center().child(spinner("looking", 20., p.muted)),
            Content::Text { text, whole } => body.overflow_y_scroll().child(div().font_family(cx.theme().mono_font_family.clone()).text_size(px(13.)).line_height(px(20.)).child(text.clone())).when(!whole, |el| el.child(div().pt(px(14.)).text_color(p.muted).child("Only the beginning is shown here."))),
            Content::Rich(text) => body.overflow_y_scroll().child(TextView::markdown("quick-rich", text.clone()).style(theme::reading(14., p, cx))),
            Content::Picture(image, _) => body.flex().items_center().justify_center().child(img(image.clone()).size_full().object_fit(ObjectFit::Contain)),
            Content::Vector => body.flex().items_center().justify_center().child(img(item.path.clone()).size_full().object_fit(ObjectFit::Contain)),
            Content::Folder { files: 0, .. } => body.child(note("folder-open", "No files inside".into())),
            Content::Folder { bytes, files } => body.child(note("folder", format!("{files} files, {}", display_size(*bytes)))),
            Content::Archive { rows, .. } if rows.is_empty() => body.child(note("archive", "Nothing inside".into())),
            Content::Archive { rows, more } => body.overflow_y_scroll().children(rows.iter().map(|row| {
                div().flex().items_center().gap(px(10.)).h(px(size::ROW)).pl(px(row.deep as f32 * 20.))
                    .child(icon(if row.folder { "folder-filled" } else { glyph_of(&row.name) }, 16., if row.folder { p.folder } else { p.muted }))
                    .child(div().flex_1().min_w_0().truncate().child(row.name.clone()))
                    .children(row.bytes.map(|bytes| div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(display_size(bytes))))
            })).when(*more, |el| el.child(div().pt(px(14.)).text_color(p.muted).child("Only the beginning is shown here."))),
            Content::Nothing(why) => body.child(note(item.glyph(), why.to_string())),
        };
        let usual = self.at != At::Trash && self.choose.is_none();
        Some(veil().id("quick").p(px(24.))
            .on_click(cx.listener(|this, _, _, cx| this.close_look(cx)))
            .child(panel(p).id("quick-panel").size_full().max_w(px(900.)).overflow_hidden().on_click(|_, _, cx| cx.stop_propagation())
                .child(div().flex().flex_none().items_center().gap(px(2.)).h(px(size::BAR)).pl(px(20.)).pr(px(7.))
                    .child(div().flex_1().min_w_0().flex().items_baseline().gap(px(10.))
                        .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(item.name.clone()))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(size::SMALL)).text_color(p.muted).child(facts.join(" · "))))
                    .child(tool("look-back", "chevron-left", "Previous  ←", self.cursor > 0, p).on_click(cx.listener(|this, _, _, cx| this.select(this.cursor.saturating_sub(1), cx))))
                    .child(tool("look-on", "chevron-right", "Next  →", self.cursor + 1 < self.items.len(), p).on_click(cx.listener(|this, _, _, cx| this.select((this.cursor + 1).min(this.items.len() - 1), cx))))
                    .when(usual, |el| el.child(button("look-open", if item.archive() { "Extract" } else { "Open" }, true, p).mx(px(6.)).on_click(cx.listener(|this, _, window, cx| this.act(Act::Open, window, cx)))))
                    .child(tool("look-close", "x", "Close  Space", true, p).on_click(cx.listener(|this, _, _, cx| this.close_look(cx)))))
                .child(body)))
    }

    fn question(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let ask = self.ask.as_ref()?;
        let answer = |clash: Option<Clash>| cx.listener(move |this: &mut Files, _: &ClickEvent, window: &mut Window, cx: &mut Context<Files>| this.reply(clash, window, cx));
        let cancel = button("ask-cancel", "Cancel", false, p).on_click(cx.listener(|this, _, window, cx| {
            this.ask = None;
            this.focus.focus(window, cx);
            cx.notify();
        }));
        Some(match ask {
            Ask::Clash { sources, dir, taken, keep, folders } => {
                let title = if taken.len() == 1 { format!("{} is already in {}", quoted(taken), self.name_of(dir)) } else { format!("{} of {} names are already in {}", taken.len(), sources.len(), self.name_of(dir)) };
                let both = button("both", "Keep both", !folders, p).on_click(answer(Some(Clash::KeepBoth)));
                let skip = |el: Stateful<Div>| el.on_click(answer(Some(Clash::Skip)));
                let replace = |el: Stateful<Div>| el.on_click(answer(Some(Clash::Replace)));
                if *folders {
                    // Five answers do not stand in one line: the two that are asked for least are words above.
                    let other = div().flex().gap(px(2.)).ml(px(-6.)).child(skip(plain("skip", "Skip", p))).child(replace(plain("replace", "Replace", p))).into_any_element();
                    dialog(title, "Merge makes one folder of the two. In it, new files take the place of those with the same name, which go to the trash.", Some(other),
                        [cancel, both, button("merge", "Merge", true, p).on_click(answer(Some(Clash::Merge)))], p)
                } else {
                    dialog(title, format!("Keep both gives {} a number. What you replace goes to the trash.", if *keep { "the copy" } else { "the one you move" }), None,
                        [cancel, skip(button("skip", "Skip", false, p)), replace(button("replace", "Replace", false, p)), both], p)
                }
            }
            Ask::Delete(items) => dialog(
                format!("Delete {} for good?", quoted(&items.iter().map(|item| item.trashed.as_ref().map_or(&item.path, |trashed| &trashed.original).clone()).collect::<Vec<_>>())),
                "It does not go to the trash and cannot be brought back.", None, [cancel, danger("delete", "Delete", p).on_click(answer(None))], p),
            Ask::EmptyTrash => dialog(
                format!("Delete {} for good?", items_of(self.items.len())),
                "Everything in the trash goes, and cannot be brought back.", None, [cancel, danger("delete", "Empty the trash", p).on_click(answer(None))], p),
            Ask::Overwrite(path) => dialog(
                format!("Replace {}?", quoted(std::slice::from_ref(path))),
                "A file with this name is already here. It goes to the trash.", None, [cancel, button("replace", "Replace", true, p).on_click(answer(None))], p),
        })
    }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.retired.drain(..) { let _ = window.drop_image(image); }
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        if let Some(name) = self.take_name.take() { self.name_input.update(cx, |input, cx| input.set_value(name, window, cx)) }
        if window.focused(cx).is_none() {
            if self.edit.is_some() { self.input.update(cx, |input, cx| input.focus(window, cx)) } else { self.focus.focus(window, cx) }
        }
        let title = match self.choose {
            None => format!("{} - Files", self.folder_title()),
            Some(Choose::File) => "Open a file".into(),
            Some(Choose::Files) => "Open files".into(),
            Some(Choose::Folder) => "Choose a folder".into(),
            Some(Choose::Save) => "Save as".into(),
        };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let full = f32::from(titlebar::content_bounds(window).size.width);
        let wide = full >= size::FOLD;
        if wide { self.places = false }
        let width = if wide { full - size::SIDE } else { full };
        let content = self.content(width, full, &p, cx);
        // Where the heads of the columns are, the line is under them.
        let line = self.scrolled() && !self.items.is_empty() && (self.grid || !wide);
        let main = div().flex_1().min_w_0().h_full().flex().flex_col()
            .child(self.bar(width, wide, &p, window, cx).when(line, |bar| bar.border_color(p.line)))
            .children(self.trouble(&p, cx))
            .child(div().relative().flex_1().min_h_0().child(content).children(self.message(wide, &p, cx)))
            .when_some(self.choose, |el, choose| el.child(self.answer_bar(choose, &p, window, cx)));
        let files = cx.entity();
        let places = self.places.then(|| side_over(self.sidebar(&p, cx), &p, move |_, cx| files.update(cx, |files, cx| { files.places = false; cx.notify() })));
        div().id("files").track_focus(&self.focus).capture_key_down(cx.listener(Self::key))
            // The keys at the side of a mouse.
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), cx.listener(|this, _, window, cx| this.act(Act::Back, window, cx)))
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Forward), cx.listener(|this, _, window, cx| this.act(Act::Forward, window, cx)))
            .relative().size_full().flex().bg(p.page).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .when(wide, |el| el.child(self.sidebar(&p, cx)))
            .child(main).children(places).children(self.sheet(&p, cx)).children(self.question(&p, cx))
            .children(titlebar::frame(window, cx, &p))
    }
}
