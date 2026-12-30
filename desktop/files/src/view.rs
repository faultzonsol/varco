//! How the window looks. Nothing in here touches the disk.

use crate::band::{STEP, TILE};
use crate::folder::{At, Item, Sort, display_size, glyph_of, items_of};
use crate::places::Place;
use crate::quick::{Content, small, vector};
use crate::{Act, Ask, Choose, Edit, Files, quoted};
use chrono::{DateTime, Local, NaiveDateTime};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, SystemTime};
use varco_documents::transfer::{Clash, display_name};
use varco_documents::Kind;
use varco_ui::controls::{banner, button, danger, empty, field, heading, icon, keys, opener, panel, reachable, side, side_row, small as small_tool, spinner, tip, tool};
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
            div().px(px(12.)).py(px(6.)).rounded(px(size::RADIUS)).bg(p.accent).text_color(p.on_accent)
                .font_family(varco_ui::assets::FONT).text_size(px(size::TEXT)).child(self.label.clone()))
    }
}

fn day(time: SystemTime) -> String {
    let time = DateTime::<Local>::from(time);
    let today = Local::now().date_naive();
    match (today - time.date_naive()).num_days() {
        0 => time.format("Today, %H:%M").to_string(),
        1 => time.format("Yesterday, %H:%M").to_string(),
        _ if time.date_naive().format("%Y").to_string() == today.format("%Y").to_string() => time.format("%-d %b, %H:%M").to_string(),
        _ => time.format("%-d %b %Y").to_string(),
    }
}

fn thrown(text: &str) -> String {
    let time = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").ok().and_then(|time| time.and_local_timezone(Local).earliest());
    time.map(|time| day(time.into())).unwrap_or_default()
}

/// A line of the menu, with its key at the right as in the tooltips.
type Entry = Option<(&'static str, String, &'static str, Act)>;

impl Files {
    fn folder_title(&self) -> String {
        match &self.at {
            At::Trash => "Trash".into(),
            At::Folder(dir) if dir == Path::new("/") => "Computer".into(),
            At::Folder(dir) => self.name_of(dir),
        }
    }

    // ---- The menu

    fn entries(&self) -> Vec<Entry> {
        let entry = |glyph, label: &str, key, act| Some((glyph, label.to_owned(), key, act));
        let chosen = self.chosen();
        if self.at == At::Trash {
            let mut entries = vec![];
            if !chosen.is_empty() {
                entries.extend([entry("undo-2", "Restore", "", Act::Restore), entry("eye", "Quick look", "Space", Act::Look), entry("trash", "Delete for good…", "Delete", Act::Delete), None]);
            }
            if !self.items.is_empty() { entries.push(entry("trash", "Empty the trash…", "", Act::EmptyTrash)); entries.push(entry("", "Select all", "Ctrl+A", Act::SelectAll)) }
            return entries;
        }
        let mut entries = vec![];
        if let [one] = &chosen[..] {
            entries.push(entry(if one.folder { "folder-open" } else { "external-link" }, "Open", "Enter", Act::Open));
            entries.push(entry("eye", "Quick look", "Space", Act::Look));
            if !one.folder && matches!(one.kind(), Some(Kind::Html | Kind::Markdown | Kind::Table(_) | Kind::Notebook)) || crate::quick::vector(one) {
                entries.push(entry("pencil", "Edit in Notepad", "Ctrl+E", Act::Edit));
            }
            if self.search.is_some() { entries.push(entry("folder", "Show in its folder", "", Act::Reveal)) }
            if one.folder {
                entries.push(if self.pinned.contains(&one.path) { entry("pin-off", "Unpin from the side", "", Act::Unpin) } else { entry("pin", "Pin to the side", "", Act::Pin) });
            }
        } else if !chosen.is_empty() {
            entries.push(entry("external-link", "Open", "Enter", Act::Open));
        }
        if !chosen.is_empty() {
            entries.extend([None, entry("scissors", "Cut", "Ctrl+X", Act::Cut), entry("copy", "Copy", "Ctrl+C", Act::Copy)]);
        }
        entries.push(entry("clipboard-paste", "Paste", "Ctrl+V", Act::Paste));
        if !chosen.is_empty() {
            entries.push(entry("layers", "Duplicate", "Ctrl+D", Act::Duplicate));
            if chosen.len() == 1 { entries.push(entry("pencil", "Rename", "F2", Act::Rename)) }
            if self.choose.is_none() {
                entries.push(None);
                if chosen.iter().any(Item::archive) { entries.push(entry("folder-open", "Extract here", "Ctrl+Shift+E", Act::Extract)) }
                entries.push(entry("archive", "Compress", "Ctrl+Shift+A", Act::Compress));
            }
            entries.extend([None, entry("trash", "Move to the trash", "Delete", Act::Trash), None]);
        } else {
            entries.extend([None, entry("folder-plus", "New folder", "Ctrl+Shift+N", Act::NewFolder), entry("file", "New text file", "Ctrl+Alt+N", Act::NewFile), None]);
            if !self.items.is_empty() { entries.push(entry("", "Select all", "Ctrl+A", Act::SelectAll)) }
        }
        if !self.undo.is_empty() { entries.push(entry("undo-2", "Undo", "Ctrl+Z", Act::Undo)) }
        if self.choose.is_none() { entries.push(entry("app-window", "Open Terminal here", "Ctrl+T", Act::Terminal)) }
        entries.push(entry("link", "Copy path", "Ctrl+Shift+C", Act::CopyPath));
        entries
    }

    fn view_entries(&self) -> Vec<Entry> {
        let mut entries: Vec<Entry> = Sort::ALL.iter().map(|(sort, name)| {
            let glyph = if self.sort != *sort { "" } else if self.down { "arrow-up" } else { "arrow-down" };
            Some((glyph, format!("Sort by {}", name.to_lowercase()), "", Act::Order(*sort)))
        }).collect();
        entries.push(None);
        entries.push(Some((if self.show_hidden { "eye" } else { "eye-off" }, if self.show_hidden { "Leave out hidden files" } else { "Show hidden files" }.into(), "Ctrl+H", Act::Hidden)));
        entries.push(Some(("rotate-cw", "Refresh".into(), "F5", Act::Refresh)));
        if self.choose.is_none() { entries.push(Some(("app-window", "New window".into(), "Ctrl+N", Act::NewWindow))) }
        entries
    }

    pub fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.entries();
        if entries.is_empty() { return }
        self.pop(entries, at, window, cx);
    }

    /// From the keyboard: under the item where the cursor is, or in the corner of the list.
    pub fn menu_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = titlebar::content_bounds(window).origin + point(px(260.), px(150.));
        self.open_menu(place, window, cx);
    }

    fn pop(&mut self, entries: Vec<Entry>, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let p = Palette::system(window.appearance());
        let files = cx.entity();
        let menu = PopupMenu::build(window, cx, |menu, _, _| entries.into_iter().fold(menu.min_w(px(230.)), |menu, entry| {
            let Some((glyph, label, key, act)) = entry else { return menu.separator() };
            let files = files.clone();
            menu.item(PopupMenuItem::element(move |_, _| {
                div().flex().flex_1().items_center().gap(px(10.)).h(px(28.)).text_size(px(size::TEXT))
                    .child(if glyph.is_empty() { div().size(px(16.)).into_any_element() } else { icon(glyph, 16., if act == Act::Trash || act == Act::Delete || act == Act::EmptyTrash { p.danger } else { p.muted }).into_any_element() })
                    .child(div().flex_1().child(label.clone()))
                    .child(div().pl(px(24.)).text_size(px(size::SMALL)).text_color(p.muted).child(keys(key)))
            }).on_click(move |_, window, cx| {
                let files = files.clone();
                // After the menu has given the focus back.
                window.defer(cx, move |window, cx| files.update(cx, |files, cx| {
                    files.menu = None;
                    files.act(act, window, cx);
                }));
            }))
        }));
        let closed = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.menu = None;
            if this.edit.is_none() { this.focus.focus(window, cx) }
            cx.notify();
        });
        // Once the press that opened it is over: the press gives the focus to what is under it.
        let handle = menu.focus_handle(cx);
        window.defer(cx, move |window, cx| handle.focus(window, cx));
        self.menu = Some((at, menu, closed));
        cx.notify();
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
        let (wash, line) = (p.wash, p.accent);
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

    fn sidebar(&self, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let here = if let At::Folder(dir) = &self.at { Some(dir) } else { None };
        let row = |id: String, place: &Place, pinned: bool| {
            let path = place.path.clone();
            let unpin = path.clone();
            let group = SharedString::from(id.clone());
            let row = side_row(SharedString::from(id), place.glyph, place.name.clone(), here == Some(&place.path), p).group(group.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.go(path.clone(), false, cx);
                }))
                .when(pinned, |row| row.child(div().invisible().group_hover(group, |el| el.visible()).child(
                    small_tool("unpin", "x", "Unpin", p).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.pinned.retain(|path| *path != unpin);
                        this.keep(cx);
                        cx.notify();
                    })))));
            self.target(row, Some(place.path.clone()), p, cx)
        };
        let trash = side_row("trash", "trash", "Trash", self.at == At::Trash, p).on_click(cx.listener(|this, _, window, cx| {
            this.focus.focus(window, cx);
            this.show(At::Trash, crate::Step::Visit, vec![], false, cx);
        }));
        side(p).id("places").overflow_y_scroll()
            .children(self.personal.iter().map(|place| row(format!("place-{}", place.name), place, false)))
            .when(!self.pinned.is_empty(), |el| el.child(heading("Pinned", p).px(px(10.)).pt(px(14.)).pb(px(4.))))
            .children(self.pinned.iter().map(|path| {
                row(format!("pin-{}", path.display()), &Place { name: display_name(path), glyph: "folder", path: path.clone() }, true)
            }))
            .child(heading("Disks", p).px(px(10.)).pt(px(14.)).pb(px(4.)))
            .children(self.disks.iter().map(|place| row(format!("disk-{}", place.path.display()), place, false)))
            .when(self.choose.is_none(), |el| el.child(self.target(trash, None, p, cx)))
    }

    /// The folders on the way to this one, each a place to go or to drop on.
    fn crumbs(&self, room: f32, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let bar = div().id("path").flex().flex_1().min_w_0().items_center().h(px(size::CONTROL)).px(px(4.)).rounded(px(size::RADIUS)).bg(p.field).border_1().border_color(p.line).overflow_hidden();
        let At::Folder(dir) = &self.at else {
            return bar.px(px(10.)).gap(px(8.)).child(icon("trash", 16., p.muted)).child("Trash").into_any_element();
        };
        let mut parts: Vec<(String, PathBuf)> = Vec::new();
        for path in dir.ancestors() {
            let start = path == self.home || path == Path::new("/");
            parts.push((if path == self.home { "Home".into() } else if start { "Computer".into() } else { display_name(path) }, path.to_owned()));
            if start { break }
        }
        parts.reverse();
        // As many as fit, the last ones. The first of the others stays reachable behind the dots.
        let width = |name: &str| name.chars().count().min(26) as f32 * 7.6 + 30.;
        let mut used = 60.;
        let mut from = parts.len() - 1;
        while from > 0 && used + width(&parts[from - 1].0) + width(&parts[parts.len() - 1].0) < room {
            from -= 1;
            used += width(&parts[from].0);
        }
        let hover = p.hover;
        let before = (from > 0).then(|| ("…".to_owned(), parts[from - 1].1.clone()));
        let shown: Vec<_> = before.into_iter().chain(parts.into_iter().skip(from)).collect();
        let end = shown.len() - 1;
        bar.cursor_text().tooltip(tip("Type a path  Ctrl+L")).on_click(cx.listener(|this, _, window, cx| this.act(Act::Location, window, cx)))
            .children(shown.into_iter().enumerate().map(|(i, (name, path))| {
                let to = path.clone();
                let part = div().id(("crumb", i)).flex_shrink(if i == end { 1. } else { 0. }).min_w_0().max_w(px(230.)).truncate().px(px(7.)).py(px(3.)).rounded(px(6.)).cursor_pointer()
                    .border_1().border_color(transparent_black())
                    .when(i == end, |el| el.font_weight(FontWeight::MEDIUM)).when(i != end, |el| el.text_color(p.muted))
                    .hover(move |s| s.bg(hover)).child(name)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.focus.focus(window, cx);
                        this.go(to.clone(), false, cx);
                    }));
                div().flex().items_center().min_w_0().when(i != end, |el| el.flex_none())
                    .when(i > 0, |el| el.child(icon("chevron-right", 13., p.faint)))
                    .child(self.target(part, Some(path), p, cx))
            })).into_any_element()
    }

    fn toolbar(&self, width: f32, wide: bool, p: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        let act = |act: Act| cx.listener(move |this: &mut Files, _: &ClickEvent, window: &mut Window, cx: &mut Context<Files>| this.act(act, window, cx));
        let trash = self.at == At::Trash;
        let up = matches!(&self.at, At::Folder(dir) if dir.parent().is_some());
        let bar = div().flex().flex_none().items_center().gap(px(4.)).px(px(12.)).h(px(52.)).border_b_1().border_color(p.line);
        let bar = bar.when(!wide, |bar| bar.child(opener("places-menu", "panel-left", "Places", self.menu.is_some(), p).on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.places_menu(event.position(), window, cx);
            }))))
            .child(tool("back", "arrow-left", "Back  Alt+←", !self.back.is_empty(), p).on_click(act(Act::Back)))
            .child(tool("forward", "arrow-right", "Forward  Alt+→", !self.forward.is_empty(), p).on_click(act(Act::Forward)))
            .child(tool("up", "arrow-up", "Folder above  Alt+↑", up, p).on_click(act(Act::Up)));
        let bar = match (&self.edit, &self.search) {
            (Some(Edit::Location), _) => bar.child(field(&self.input, Some("folder"), true, p).flex_1().min_w_0().mx(px(4.))),
            (_, Some(_)) => bar.child(field(&self.search_input, Some("search"), self.search_input.focus_handle(cx).is_focused(window), p).flex_1().min_w_0().mx(px(4.)))
                .child(tool("close-search", "x", "Close the search  Esc", true, p).on_click(cx.listener(|this, _, window, cx| this.close_search(window, cx)))),
            _ => bar.child(div().flex_1().min_w_0().flex().mx(px(4.)).child(self.crumbs(width - if wide { 330. } else { 370. }, p, cx)))
                .when(!trash, |bar| bar.child(tool("search", "search", "Search  Ctrl+F", true, p).on_click(act(Act::Search)))),
        };
        bar.child(if self.grid { tool("list", "list", "As a list  Ctrl+1", true, p).on_click(act(Act::List)) } else { tool("grid", "layout-grid", "As a grid  Ctrl+2", true, p).on_click(act(Act::Grid)) })
            .child(opener("view", "sliders-horizontal", "Sort and view", self.menu.is_some(), p).on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                let entries = this.view_entries();
                this.pop(entries, event.position() - point(px(180.), px(-14.)), window, cx);
            })))
            .when(!trash, |bar| bar.child(tool("new", "folder-plus", "New folder  Ctrl+Shift+N", true, p).on_click(act(Act::NewFolder))))
            .when(!trash || !self.items.is_empty(), |bar| bar.child(opener("menu", "ellipsis", "More  Shift+F10", self.menu.is_some(), p).on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.open_menu(event.position() - point(px(232.), px(-14.)), window, cx);
            }))))
            .when(trash && !self.items.is_empty(), |bar| bar.child(danger("empty", "Empty", p).ml(px(6.)).on_click(act(Act::EmptyTrash))))
    }

    fn places_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let files = cx.entity();
        let p = Palette::system(window.appearance());
        let mut places: Vec<(Place, At)> = self.personal.iter().chain(&self.disks).map(|place| (place.clone(), At::Folder(place.path.clone()))).collect();
        places.extend(self.pinned.iter().map(|path| (Place { name: display_name(path), glyph: "pin", path: path.clone() }, At::Folder(path.clone()))));
        if self.choose.is_none() { places.push((Place { name: "Trash".into(), glyph: "trash", path: PathBuf::new() }, At::Trash)) }
        let menu = PopupMenu::build(window, cx, |menu, _, _| places.into_iter().fold(menu.min_w(px(190.)), |menu, (place, at)| {
            let files = files.clone();
            menu.item(PopupMenuItem::element(move |_, _| {
                div().flex().items_center().gap(px(10.)).h(px(28.)).text_size(px(size::TEXT)).child(icon(place.glyph, 16., p.muted)).child(place.name.clone())
            }).on_click(move |_, _, cx| files.update(cx, |files, cx| files.show(at.clone(), crate::Step::Visit, vec![], false, cx))))
        }));
        let closed = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.menu = None;
            this.focus.focus(window, cx);
            cx.notify();
        });
        // Once the press that opened it is over: the press gives the focus to what is under it.
        let handle = menu.focus_handle(cx);
        window.defer(cx, move |window, cx| handle.focus(window, cx));
        self.menu = Some((at, menu, closed));
        cx.notify();
    }

    /// What every item answers to, in the list and in the grid.
    fn live(&self, el: Stateful<Div>, index: usize, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let item = &self.items[index];
        let chosen = self.selected.contains(&item.path);
        let hover = p.hover;
        let el = el.border_1().border_color(if index == self.cursor && chosen && self.selected.len() > 1 { p.accent.opacity(0.5) } else { transparent_black() })
            .when(chosen, |el| el.bg(p.wash)).when(!chosen, |el| el.hover(move |s| s.bg(hover)))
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

    fn name(&self, item: &Item) -> Option<AnyElement> {
        let Some(Edit::Rename(path)) = &self.edit else { return None };
        (*path == item.path).then(|| gpui_kit::component::input::Input::new(&self.input).text_size(px(size::TEXT)).h(px(28.)).into_any_element())
    }

    fn row(&self, index: usize, dragged: &Dragged, details: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let item = &self.items[index];
        let note = |text: String| div().flex_none().w(px(140.)).truncate().text_size(px(size::SMALL)).text_color(p.muted).child(text);
        let when = match &item.trashed { Some(trashed) => thrown(&trashed.deleted), None => item.modified.map(day).unwrap_or_default() };
        let glyph = icon(item.glyph(), 18., if item.folder { p.accent } else { p.muted });
        let row = div().id(index).size_full().flex().items_center().gap(px(10.)).px(px(10.)).rounded(px(size::RADIUS))
            .child(div().flex_1().min_w_0().h_full().flex().items_center().gap(px(8.)).child(match self.name(item) {
                Some(input) => div().flex_1().flex().items_center().gap(px(10.)).child(glyph).child(div().flex_1().child(input)).into_any_element(),
                None => self.grip(div().id(("grip", index)).min_w_0().h_full().flex().items_center().gap(px(10.)).child(glyph).child(div().min_w_0().truncate().child(item.name.clone())), index, dragged, cx).into_any_element(),
            }).when(item.link, |el| el.child(icon("link", 12., p.faint)))
              .when_some(item.place.clone().filter(|place| !place.is_empty()), |el, place| el.child(div().flex_1().min_w_0().truncate().text_size(px(size::SMALL)).text_color(p.muted).child(place))))
            .when(details, |row| row.child(note(when)))
            .child(div().flex_none().w(px(76.)).text_right().text_size(px(size::SMALL)).text_color(p.muted).child(item.bytes.map(display_size).unwrap_or_default()));
        div().h(px(size::ROW)).py(px(1.)).child(self.live(row, index, p, cx))
    }

    fn tile(&mut self, index: usize, dragged: &Dragged, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let item = self.items[index].clone();
        let pictured = matches!(item.kind(), Some(Kind::Image | Kind::Video | Kind::Pdf)) && !vector(&item);
        // Asked again only when the file has changed; the old one stays until then, so nothing jumps.
        if pictured && self.small.get(&item.path).is_none_or(|(time, _)| *time != item.modified) {
            let old = self.small.remove(&item.path).and_then(|(_, image)| image);
            self.small.insert(item.path.clone(), (item.modified, old));
            self.wanted.push(item.clone());
            self.draw_small(cx);
        }
        let glyph = icon(item.glyph(), 46., if item.folder { p.accent } else { p.faint }).into_any_element();
        let picture = match self.small.get(&item.path) {
            Some((_, Some(image))) => img(image.clone()).max_w_full().max_h_full().object_fit(ObjectFit::Contain).rounded(px(4.)).into_any_element(),
            _ if vector(&item) => img(item.path.clone()).size(px(72.)).object_fit(ObjectFit::Contain).into_any_element(),
            _ => glyph,
        };
        let naming = self.name(&item);
        let small = !matches!(self.small.get(&item.path), None | Some((_, None)));
        let held = div().id(("grip", index)).max_w_full().flex().flex_col().items_center().gap(px(6.)).when(naming.is_some(), |el| el.w_full())
            .child(div().flex().flex_none().items_center().justify_center().when(small, |el| el.w(px(108.))).h(px(82.)).child(picture))
            .child(match naming {
                Some(input) => div().w_full().child(input),
                None => div().max_w_full().text_center().text_size(px(12.5)).line_height(px(16.)).line_clamp(2).child(item.name.clone()),
            });
        let tile = div().id(index).flex().flex_col().items_center().w(px(TILE.0)).h(px(TILE.1)).p(px(6.)).rounded(px(size::RADIUS)).child(self.grip(held, index, dragged, cx));
        self.live(tile, index, p, cx)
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

    fn content(&mut self, width: f32, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let details = width >= 560.;
        let count = self.items.len();
        let folder = if let At::Folder(dir) = &self.at { Some(dir.clone()) } else { None };
        let body = div().id("content").flex_1().min_h_0().flex().flex_col().px(px(8.)).border_1().border_color(transparent_black())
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
        if count == 0 {
            let button_new = button("first", "New folder", false, p).mt(px(14.)).on_click(cx.listener(|this, _, window, cx| this.act(Act::NewFolder, window, cx)));
            return body.child(match &self.search {
                _ if self.loading => div().size_full().flex().items_center().justify_center().child(spinner("loading", 22., p.muted)),
                Some(search) if search.running => div().size_full().flex().items_center().justify_center().child(spinner("searching", 22., p.muted)),
                Some(search) if !search.words.trim().is_empty() => empty("search", "Nothing found", format!("No name in “{}” or below has these words.", self.folder_title()), p),
                _ if self.at == At::Trash => empty("trash", "The trash is empty", "What you delete comes here first, and can be restored.", p),
                _ if self.hidden > 0 => empty("eye-off", "Only hidden items here", "Their names begin with a dot. Press Ctrl+H to show them.", p),
                _ => empty("folder-open", "This folder is empty", "Drop files here, paste them, or make a folder.", p).child(button_new),
            });
        }
        let dragged = Dragged(Rc::new(self.items.iter().filter(|item| self.selected.contains(&item.path)).map(|item| (item.path.clone(), item.folder)).collect()));
        let p = *p;
        if self.grid {
            self.columns = (((width - 20.) / STEP.0).floor() as usize).max(1);
            let columns = self.columns;
            let grid = uniform_list("grid", count.div_ceil(columns), cx.processor(move |this, range: Range<usize>, _, cx| {
                range.map(|line| div().flex().gap(px(STEP.0 - TILE.0)).pb(px(STEP.1 - TILE.1)).children((line * columns..((line + 1) * columns).min(this.items.len())).map(|index| this.tile(index, &dragged, &p, cx)))).collect()
            })).track_scroll(&self.scroll).size_full();
            return body.pt(px(8.)).child(self.with_band(grid, &p, cx));
        }
        self.columns = 1;
        let head = |sort: Sort, label: &'static str| {
            let on = self.sort == sort;
            let hover = p.text;
            reachable(div().id(label), &p).flex().items_center().gap(px(4.)).rounded(px(4.)).cursor_pointer().hover(move |s| s.text_color(hover)).child(label)
                .when(on, |el| el.child(icon(if self.down { "arrow-up" } else { "arrow-down" }, 12., p.muted)))
                .on_click(cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.order(sort, cx) }))
        };
        let trash = self.at == At::Trash;
        let list = uniform_list("files", count, cx.processor(move |this, range: Range<usize>, _, cx| {
            range.filter(|index| *index < this.items.len()).map(|index| this.row(index, &dragged, details, &p, cx)).collect()
        })).track_scroll(&self.scroll).size_full();
        body.child(div().flex().flex_none().items_center().h(px(34.)).gap(px(10.)).px(px(11.)).text_size(px(size::SMALL)).text_color(p.muted)
                .child(div().flex_1().flex().child(head(Sort::Name, "Name")))
                .when(details, |row| row.child(div().w(px(140.)).flex().child(if trash { div().child("Deleted").into_any_element() } else { head(Sort::Modified, "Modified").into_any_element() })))
                .child(div().w(px(76.)).flex().justify_end().child(head(Sort::Size, "Size"))))
            .child(self.with_band(list, &p, cx))
    }

    fn working(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        // What ends at once needs no bar.
        self.jobs.iter().filter(|job| job.since.elapsed() > Duration::from_millis(400)).map(|job| {
            let progress = job.progress.clone();
            let stopping = progress.cancel.load(Relaxed);
            let (done, total) = (progress.done.load(Relaxed), progress.total.load(Relaxed));
            let name = progress.name.lock().unwrap_or_else(|e| e.into_inner()).clone();
            div().flex().flex_none().items_center().gap(px(12.)).mx(px(12.)).mb(px(8.)).px(px(12.)).py(px(8.)).rounded(px(size::RADIUS)).bg(p.card).border_1().border_color(p.line)
                .child(spinner(("job", job.id), 16., p.accent))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(5.))
                    .child(div().truncate().child(if stopping { "Stopping…".into() } else { job.label.clone() }))
                    .when(total > 0, |el| el
                        .child(div().h(px(4.)).w_full().rounded_full().bg(p.pressed).child(div().h_full().rounded_full().bg(p.accent).w(relative(progress.fraction()))))
                        .child(div().truncate().text_size(px(size::SMALL)).text_color(p.muted).child(format!("{} of {}   {name}", display_size(done), display_size(total))))))
                .child(button(("stop", job.id), "Stop", false, p).on_click(cx.listener(move |_, _, _, cx| { progress.cancel.store(true, Relaxed); cx.notify() })))
                .into_any_element()
        }).collect()
    }

    fn status(&self, p: &Palette) -> Div {
        let chosen: Vec<&Item> = self.items.iter().filter(|item| self.selected.contains(&item.path)).collect();
        let bytes: u64 = chosen.iter().filter_map(|item| item.bytes).sum();
        let mut info = if chosen.len() > 1 {
            format!("{} selected", chosen.len()) + &if bytes > 0 { format!("  ·  {}", display_size(bytes)) } else { String::new() }
        } else {
            match &self.search {
                Some(search) if search.more => format!("The first {} found. Add a word to narrow it", self.items.len()),
                Some(search) if !search.words.trim().is_empty() => format!("{} found{}", self.items.len(), if search.running { ", still looking" } else { "" }),
                _ => items_of(self.items.len()),
            }
        };
        if self.hidden > 0 && chosen.len() < 2 { info.push_str(&format!("  ·  {} hidden", self.hidden)) }
        div().flex().flex_none().items_center().justify_between().gap(px(8.)).px(px(18.)).h(px(30.)).border_t_1().border_color(p.line).text_size(px(size::SMALL)).text_color(p.muted)
            .child(div().min_w_0().truncate().child(info))
            .when_some(self.free, |el, free| el.child(div().flex_none().child(format!("{} free", display_size(free)))))
    }

    /// Below the list while another program waits for an answer.
    fn answer_bar(&self, choose: Choose, p: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        let answer = self.answer(cx);
        let (label, hint) = match choose {
            Choose::File => ("Open", "Choose a file".into()),
            Choose::Files => ("Open", if answer.is_empty() { "Choose one or more files".into() } else { format!("{} selected", items_of(answer.len())) }),
            Choose::Folder => ("Choose", answer.first().map(|path| self.name_of(path)).unwrap_or_default()),
            Choose::Save => ("Save", String::new()),
        };
        let ready = !answer.is_empty();
        let confirm = button("answer", label, true, p).when(!ready, |el| el.opacity(0.45)).on_click(cx.listener(|this, _, window, cx| this.choose_now(window, cx)));
        div().flex().flex_none().items_center().gap(px(8.)).p(px(12.)).border_t_1().border_color(p.line).bg(p.bar)
            .map(|el| if choose == Choose::Save { el.child(field(&self.name_input, None, self.name_input.focus_handle(cx).is_focused(window), p).flex_1().min_w_0().pl(px(4.))) }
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
        facts.extend(item.modified.map(day));
        let note = |glyph: &str, text: String| empty(glyph, text, "", p);
        let body = div().id("quick-body").flex_1().min_h_0().p(px(18.)).track_scroll(&self.quick_scroll);
        let body = match &quick.content {
            Content::Loading => body.flex().items_center().justify_center().child(spinner("looking", 22., p.muted)),
            Content::Text { text, whole } => body.overflow_y_scroll().child(div().font_family(cx.theme().mono_font_family.clone()).text_size(px(13.)).line_height(px(20.)).child(text.clone())).when(!whole, |el| el.child(div().pt(px(14.)).text_color(p.muted).child("Only the beginning is shown here."))),
            Content::Rich(text) => body.overflow_y_scroll().child(TextView::markdown("quick-rich", text.clone())),
            Content::Picture(image, _) => body.flex().items_center().justify_center().child(img(image.clone()).size_full().object_fit(ObjectFit::Contain)),
            Content::Vector => body.flex().items_center().justify_center().child(img(item.path.clone()).size_full().object_fit(ObjectFit::Contain)),
            Content::Folder { files: 0, .. } => body.child(note("folder-open", "No files inside".into())),
            Content::Folder { bytes, files } => body.child(note("folder", format!("{files} files, {}", display_size(*bytes)))),
            Content::Archive { rows, .. } if rows.is_empty() => body.child(note("archive", "Nothing inside".into())),
            Content::Archive { rows, more } => body.overflow_y_scroll().children(rows.iter().map(|row| {
                div().flex().items_center().gap(px(10.)).h(px(28.)).pl(px(row.deep as f32 * 20.))
                    .child(icon(if row.folder { "folder-filled" } else { glyph_of(&row.name) }, 16., if row.folder { p.accent } else { p.muted }))
                    .child(div().flex_1().min_w_0().truncate().child(row.name.clone()))
                    .children(row.bytes.map(|bytes| div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(display_size(bytes))))
            })).when(*more, |el| el.child(div().pt(px(14.)).text_color(p.muted).child("Only the beginning is shown here."))),
            Content::Nothing(why) => body.child(note(item.glyph(), why.to_string())),
        };
        let usual = self.at != At::Trash && self.choose.is_none();
        Some(div().id("quick").absolute().inset_0().flex().items_center().justify_center().p(px(28.)).bg(black().opacity(0.32)).occlude()
            .on_click(cx.listener(|this, _, _, cx| this.close_look(cx)))
            .child(panel(p).size_full().max_w(px(900.)).bg(p.page).rounded(px(size::FLOAT)).overflow_hidden().text_size(px(size::TEXT))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .id("quick-panel").on_click(|_, _, cx| cx.stop_propagation())
                .child(div().flex().flex_none().items_center().gap(px(8.)).h(px(52.)).px(px(14.)).border_b_1().border_color(p.line).bg(p.bar)
                    .child(icon(item.glyph(), 18., if item.folder { p.accent } else { p.muted }))
                    .child(div().flex_1().min_w_0().flex().flex_col()
                        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(item.name.clone()))
                        .child(div().truncate().text_size(px(size::SMALL)).text_color(p.muted).child(facts.join("  ·  "))))
                    .child(tool("look-back", "chevron-left", "Previous  ←", self.cursor > 0, p).on_click(cx.listener(|this, _, _, cx| this.select(this.cursor.saturating_sub(1), cx))))
                    .child(tool("look-on", "chevron-right", "Next  →", self.cursor + 1 < self.items.len(), p).on_click(cx.listener(|this, _, _, cx| this.select((this.cursor + 1).min(this.items.len() - 1), cx))))
                    .when(usual, |el| el.child(button("look-open", if item.archive() { "Extract" } else { "Open" }, true, p).on_click(cx.listener(|this, _, window, cx| this.act(Act::Open, window, cx)))))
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
        let (title, note, buttons) = match ask {
            Ask::Clash { sources, dir, taken, keep, folders } => (
                if taken.len() == 1 { format!("{} is already in {}", quoted(taken), self.name_of(dir)) } else { format!("{} of {} names are already in {}", taken.len(), sources.len(), self.name_of(dir)) },
                if *folders { "Merge makes one folder of the two. In it, new files take the place of those with the same name, which go to the trash.".into() }
                    else { format!("Keep both gives {} a number. What you replace goes to the trash.", if *keep { "the copy" } else { "the one you move" }) },
                {
                    let mut all = vec![cancel, button("skip", "Skip", false, p).on_click(answer(Some(Clash::Skip))), button("replace", "Replace", false, p).on_click(answer(Some(Clash::Replace))), button("both", "Keep both", !folders, p).on_click(answer(Some(Clash::KeepBoth)))];
                    if *folders { all.push(button("merge", "Merge", true, p).on_click(answer(Some(Clash::Merge)))) }
                    all
                },
            ),
            Ask::Delete(items) => (
                format!("Delete {} for good?", quoted(&items.iter().map(|item| item.trashed.as_ref().map_or(&item.path, |trashed| &trashed.original).clone()).collect::<Vec<_>>())),
                "It does not go to the trash and cannot be brought back.".into(),
                vec![cancel, danger("delete", "Delete", p).on_click(answer(None))],
            ),
            Ask::EmptyTrash => (
                format!("Delete {} for good?", items_of(self.items.len())),
                "Everything in the trash goes, and cannot be brought back.".into(),
                vec![cancel, danger("delete", "Empty the trash", p).on_click(answer(None))],
            ),
            Ask::Overwrite(path) => (
                format!("Replace {}?", quoted(std::slice::from_ref(path))),
                "A file with this name is already here. It goes to the trash.".into(),
                vec![cancel, button("replace", "Replace", true, p).on_click(answer(None))],
            ),
        };
        Some(div().absolute().inset_0().flex().items_center().justify_center().p(px(24.)).bg(black().opacity(0.32)).occlude().child(
            panel(p).w(px(440.)).max_w_full().rounded(px(size::FLOAT)).p(px(20.)).gap(px(8.))
                .child(div().text_size(px(size::TITLE)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_color(p.muted).child(note))
                .child(div().flex().flex_wrap().justify_end().gap(px(8.)).pt(px(12.)).children(buttons))))
    }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.retired.drain(..) { let _ = window.drop_image(image); }
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        if let Some(name) = self.take_name.take() { self.name_input.update(cx, |input, cx| input.set_value(name, window, cx)) }
        if window.focused(cx).is_none() && self.menu.is_none() {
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
            self.title = title.clone();
        }
        let full = f32::from(titlebar::content_bounds(window).size.width);
        let wide = full >= 700.;
        let width = if wide { full - size::SIDE } else { full };
        let close = cx.listener(|this, _, _, cx| this.leave(cx));
        let note = self.note.as_ref().map(|note| div().px(px(12.)).pb(px(8.)).child(
            banner(note.tone, note.text.clone(), &p)
                .when(note.undo && !self.undo.is_empty(), |el| el.child(button("undo", "Undo", false, &p).h(px(26.)).tooltip(tip("Undo  Ctrl+Z")).on_click(cx.listener(|this, _, window, cx| this.act(Act::Undo, window, cx)))))
                .child(small_tool("dismiss", "x", "Dismiss", &p).on_click(cx.listener(|this, _, _, cx| { this.note = None; cx.notify() })))));
        let main = div().relative().flex_1().min_w_0().flex().flex_col()
            .child(self.toolbar(width, wide, &p, window, cx))
            .child(self.content(width, &p, cx))
            .children(self.working(&p, cx)).children(note)
            .map(|el| match self.choose { Some(choose) => el.child(self.answer_bar(choose, &p, window, cx)), None => el.child(self.status(&p)) });
        let menu = self.menu.as_ref().map(|(at, menu, _)| deferred(anchored().position(*at).snap_to_window_with_margin(px(8.)).child(menu.clone())).with_priority(2));
        let body = div().relative().flex_1().min_h_0().flex()
            .when(wide, |el| el.child(self.sidebar(&p, cx)))
            .child(main).children(self.sheet(&p, cx)).children(self.question(&p, cx));
        div().id("files").track_focus(&self.focus).capture_key_down(cx.listener(Self::key))
            // The keys at the side of a mouse.
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), cx.listener(|this, _, window, cx| this.act(Act::Back, window, cx)))
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Forward), cx.listener(|this, _, window, cx| this.act(Act::Forward, window, cx)))
            .size_full().flex().flex_col().bg(p.page).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .when(titlebar::visible(window), |el| el.child(titlebar::bar_with_close(window, cx, &p, "folder", title, None, close)))
            .child(body).children(menu)
            .children(titlebar::resize_handles(window))
    }
}
