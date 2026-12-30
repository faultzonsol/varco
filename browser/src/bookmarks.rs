//! Bookmarks: the card under the star, the bar, the page with all of them, and the dialog that
//! changes one, a folder, a shortcut or a search engine.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::address::{self, Engine};
use crate::bookmarks_file;
use crate::panels::CARD;
use crate::shell::{Edit, Own, Panel, Shell};
use crate::store::{Bookmark, store};
use crate::ui::{Reach as _, button, face_row, field, icon, panel, quiet, rule, site_icon, small, tip};

/// A bookmark on its way to another place.
#[derive(Clone)]
struct Carried {
    url: String,
    title: SharedString,
    ground: Hsla,
    ink: Hsla,
}

impl Render for Carried {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(220.0))
            .px(px(12.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .bg(self.ground.opacity(0.95))
            .text_color(self.ink)
            .text_size(px(12.5))
            .font_family(crate::assets::FONT)
            .shadow_md()
            .child(div().truncate().child(self.title.clone()))
    }
}

/// An address as a person writes it: `servo.org` is one.
fn whole(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.contains("://") { url::Url::parse(typed).ok().map(|u| u.to_string()) } else { address::as_url(typed) }
}

impl Shell {
    fn set_fields(&mut self, with: [(&str, &str); 3], window: &mut Window, cx: &mut Context<Self>) {
        self.wrong = None;
        for (input, (hint, text)) in self.fields.clone().iter().zip(with) {
            input.update(cx, |input, cx| {
                input.set_placeholder(hint.to_owned(), window, cx);
                input.set_value(text.to_owned(), window, cx);
            });
        }
        self.fields[0].update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn typed_in(&self, n: usize, cx: &App) -> String {
        self.fields[n].read(cx).value().trim().to_owned()
    }

    /// Keeps the page on screen, and shows the card where its name and its folder are.
    pub fn bookmark_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page().is_none() {
            return;
        }
        if self.panel == Some(Panel::Bookmark) {
            return self.close_panel(window, cx);
        }
        let (url, title) = (self.tab().url.clone(), self.tab().title.clone());
        let bookmark = store(cx).update(cx, |store, cx| {
            store.add_bookmark(&url, &title, "");
            cx.notify();
            store.bookmarks.iter().find(|b| b.url == url).cloned()
        });
        let Some(bookmark) = bookmark else { return };
        self.open_panel(Panel::Bookmark, window, cx);
        self.set_fields([("Name", &bookmark.title), ("", ""), ("New folder", "")], window, cx);
    }

    pub fn render_bookmark_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let url = self.tab().url.clone();
        let (bookmark, folders) = {
            let store = store(cx).read(cx);
            (store.bookmarks.iter().find(|b| b.url == url).cloned()?, store.folders())
        };
        let gone = url.clone();
        Some(
            panel(&p)
                .w(px(CARD))
                .p(px(16.0))
                .gap(px(12.0))
                .child(div().flex().items_center().gap(px(8.0)).child(icon("star-filled", 16.0, p.accent)).child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("Bookmarked")))
                .child(self.edit_field(0, "Name", window, cx))
                .child(self.folder_choice(&bookmark.folder, folders, window, cx))
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(button("b-remove", "Remove", false, &p).on_click(cx.listener(move |this, _, window, cx| {
                            this.close_panel(window, cx);
                            this.remove_bookmark(&gone, cx);
                        })))
                        .child(div().flex_1())
                        .child(button("b-done", "Done", true, &p).on_click(cx.listener(|this, _, window, cx| this.keep_edit(window, cx)))),
                ),
        )
    }

    /// The folder a bookmark is in: those there are, and a field for a new one.
    fn folder_choice(&mut self, chosen: &str, folders: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let named = !self.typed_in(2, cx).is_empty();
        let chip = |n: usize, label: String, folder: String| {
            let on = !named && folder == chosen;
            div()
                .id(("folder", n))
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .max_w(px(200.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .text_size(px(12.5))
                .border_1()
                .border_color(if on { p.accent } else { p.line })
                .map(|el| if on { el.bg(p.wash).text_color(p.accent) } else { el.hover(move |s| s.bg(p.hover)) })
                .child(div().truncate().child(label))
                .reach(&p)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.fields[2].update(cx, |input, cx| input.set_value("", window, cx));
                    this.put_in_folder(&folder, cx);
                }))
        };
        let chips: Vec<_> = std::iter::once(("No folder".to_owned(), String::new())).chain(folders.into_iter().map(|f| (f.clone(), f))).enumerate().map(|(n, (label, folder))| chip(n, label, folder)).collect();
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(div().text_size(px(12.0)).text_color(p.muted).child("Folder"))
            .child(div().id("folders").flex().flex_wrap().gap(px(6.0)).max_h(px(130.0)).overflow_y_scroll().children(chips))
            .child(self.plain_field(2, Some("folder-plus"), window, cx))
    }

    fn plain_field(&self, n: usize, name: Option<&str>, window: &Window, cx: &App) -> Div {
        let input: &Entity<InputState> = &self.fields[n];
        field(input, name, input.read(cx).focus_handle(cx).is_focused(window), &self.palette)
    }

    fn edit_field(&self, n: usize, label: &'static str, window: &Window, cx: &App) -> Div {
        div().flex().flex_col().gap(px(6.0)).child(div().text_size(px(12.0)).text_color(self.palette.muted).child(label)).child(self.plain_field(n, None, window, cx))
    }

    /// The bookmark being edited, by its address.
    fn edited(&self, cx: &App) -> Option<Bookmark> {
        let store = store(cx).read(cx);
        match self.panel? {
            Panel::Bookmark => store.bookmarks.iter().find(|b| b.url == self.tab().url).cloned(),
            Panel::Edit(Edit::Bookmark(n)) => store.bookmarks.get(n).cloned(),
            _ => None,
        }
    }

    fn put_in_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        if let Some(bookmark) = self.edited(cx) {
            let url = bookmark.url.clone();
            store(cx).update(cx, |store, cx| {
                store.edit_bookmark(&url, Bookmark { folder: folder.to_owned(), ..bookmark });
                cx.notify();
            });
        }
    }

    pub fn remove_bookmark(&mut self, url: &str, cx: &mut Context<Self>) {
        let url = url.to_owned();
        self.remove_bookmarks("Bookmark removed".into(), move |b| b.url == url, cx);
    }

    fn remove_bookmarks(&mut self, words: String, gone: impl Fn(&Bookmark) -> bool, cx: &mut Context<Self>) {
        let removed = store(cx).update(cx, |store, cx| {
            cx.notify();
            store.remove_bookmarks(gone)
        });
        if !removed.is_empty() {
            self.offer(words, "Undo", move |_, _, cx| {
                store(cx).update(cx, |store, cx| {
                    store.put_back(removed.clone());
                    cx.notify();
                });
            }, cx);
        }
    }

    // ---- the dialog ----

    pub fn edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let texts = {
            let store = store(cx).read(cx);
            match edit {
                Edit::Bookmark(n) => store.bookmarks.get(n).map(|b| (b.title.clone(), b.url.clone())),
                Edit::Folder(n) => store.folders().get(n).map(|name| (name.clone(), String::new())),
                Edit::Shortcut(Some(n)) => store.start.pinned.get(n).map(|b| (b.title.clone(), b.url.clone())),
                Edit::Shortcut(None) | Edit::Engine => Some(Default::default()),
            }
        };
        let Some((name, url)) = texts else { return };
        self.open_panel(Panel::Edit(edit), window, cx);
        let hints = match edit {
            Edit::Engine => ("example.org/search?q=%s", "Optional"),
            _ => ("https://", "New folder"),
        };
        self.set_fields([("Name", &name), (hints.0, &url), (hints.1, "")], window, cx);
    }

    pub fn render_edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let title = match edit {
            Edit::Bookmark(_) => "Edit bookmark",
            Edit::Folder(_) => "Rename folder",
            Edit::Shortcut(None) => "Add shortcut",
            Edit::Shortcut(Some(_)) => "Edit shortcut",
            Edit::Engine => "Add search engine",
        };
        let words = |text: &'static str| div().text_size(px(12.5)).line_height(px(18.0)).text_color(p.muted).child(text);
        let mut card = panel(&p).w(px(420.0)).max_w_full().p(px(20.0)).gap(px(14.0)).child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child(title)).child(self.edit_field(0, "Name", window, cx));
        if !matches!(edit, Edit::Folder(_)) {
            card = card.child(self.edit_field(1, "Address", window, cx));
        }
        if matches!(edit, Edit::Bookmark(_)) {
            let (folder, folders) = (self.edited(cx).map(|b| b.folder).unwrap_or_default(), store(cx).read(cx).folders());
            card = card.child(self.folder_choice(&folder, folders, window, cx));
        }
        if edit == Edit::Engine {
            card = card
                .child(words("Search for “words” on the site, copy the address of the results, and put %s where “words” was."))
                .child(self.edit_field(2, "Keyword", window, cx))
                .child(words("Type @keyword and a space in the address bar to search there."));
        }
        card.children(self.wrong.map(|why| div().flex().items_center().gap(px(8.0)).text_size(px(12.5)).text_color(p.danger).child(icon("circle-alert", 14.0, p.danger)).child(why))).child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .child(button("e-no", "Cancel", false, &p).on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx))))
                .child(button("e-yes", if matches!(edit, Edit::Engine | Edit::Shortcut(None)) { "Add" } else { "Save" }, true, &p).on_click(cx.listener(|this, _, window, cx| this.keep_edit(window, cx)))),
        )
    }

    /// Keeps what the fields have, or says why it can't.
    pub fn keep_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let [name, url, more] = std::array::from_fn(|n| self.typed_in(n, cx));
        let kept: Result<(), &'static str> = match self.panel {
            Some(Panel::Bookmark | Panel::Edit(Edit::Bookmark(_))) => {
                let card = self.panel == Some(Panel::Bookmark);
                match (self.edited(cx), if card { Some(self.tab().url.clone()) } else { whole(&url) }) {
                    (Some(old), Some(new)) => {
                        let title = if name.is_empty() { address::short(&new) } else { name };
                        let folder = if more.is_empty() { old.folder } else { more };
                        store(cx).update(cx, |store, _| store.edit_bookmark(&old.url, Bookmark { url: new, title, folder }));
                        Ok(())
                    }
                    (_, None) => Err("That is not a web address"),
                    (None, _) => Ok(()),
                }
            }
            Some(Panel::Edit(Edit::Folder(_))) if name.is_empty() => Err("Give it a name"),
            Some(Panel::Edit(Edit::Folder(n))) => {
                store(cx).update(cx, |store, _| {
                    if let Some(old) = store.folders().get(n) {
                        store.rename_folder(old, &name);
                    }
                });
                Ok(())
            }
            Some(Panel::Edit(Edit::Shortcut(n))) => match whole(&url) {
                Some(url) => {
                    let title = if name.is_empty() { address::host(&url) } else { name };
                    store(cx).update(cx, |store, _| {
                        let new = Bookmark { url, title, folder: String::new() };
                        match n.and_then(|n| store.start.pinned.get_mut(n)) {
                            Some(old) => *old = new,
                            None => store.start.pinned.push(new),
                        }
                        store.save_start();
                    });
                    Ok(())
                }
                None => Err("That is not a web address"),
            },
            Some(Panel::Edit(Edit::Engine)) => Engine::made(&name, &more, &url).and_then(|engine| {
                store(cx).update(cx, |store, _| {
                    let all = address::engines(&store.settings.engines);
                    if all.iter().any(|one| one.name == engine.name || one.keyword == engine.keyword) {
                        return Err("There is one with this name or keyword already");
                    }
                    store.settings.engines.push(engine);
                    store.save_settings();
                    Ok(())
                })
            }),
            _ => return,
        };
        match kept {
            Ok(()) => {
                store(cx).update(cx, |_, cx| cx.notify());
                self.close_panel(window, cx);
            }
            Err(why) => {
                self.wrong = Some(why);
                cx.notify();
            }
        }
    }

    // ---- the bar ----

    pub fn render_bookmarks_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let (loose, folders) = {
            let store = store(cx).read(cx);
            let loose: Vec<(usize, Bookmark)> = store.bookmarks.iter().cloned().enumerate().filter(|(_, b)| b.folder.is_empty()).collect();
            (loose, store.folders())
        };
        let empty = loose.is_empty() && folders.is_empty();
        let item = |id: ElementId| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.0))
                .h(px(28.0))
                .max_w(px(190.0))
                .px(px(8.0))
                .rounded(px(7.0))
                .text_size(px(12.5))
                .text_color(p.text.opacity(0.85))
                .hover(move |s| s.bg(p.hover))
                .reach(&p)
        };
        let folders = folders.into_iter().enumerate().map(|(n, name)| {
            item(("bar-folder", n).into())
                .child(icon("folder", 15.0, p.muted))
                .child(div().min_w_0().truncate().child(name))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.open_panel(Panel::Folder { n, at: event.position() + point(px(-12.0), px(14.0)) }, window, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.open_panel(Panel::FolderMenu { n, at: event.position }, window, cx);
                }))
                .into_any_element()
        });
        let folders: Vec<AnyElement> = folders.collect();
        let loose: Vec<AnyElement> = loose
            .into_iter()
            .map(|(n, bookmark)| {
                let (url, aside) = (bookmark.url.clone(), bookmark.url.clone());
                let words: SharedString = format!("{}\n{}", bookmark.title, address::short(&url)).into();
                self.carries(item(("bookmark", n).into()), &bookmark, cx)
                    .child(site_icon(store(cx).read(cx).icon(&url), &address::host(&url), 15.0, &p))
                    .child(div().min_w_0().truncate().child(bookmark.title))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(words.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.follow(&url, event, window, cx)))
                    .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| if event.is_middle_click() { this.follow(&aside, event, window, cx) }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.open_panel(Panel::BookmarkMenu { n, at: event.position }, window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .id("bookmarks")
            .flex_none()
            .flex()
            .items_center()
            .h(px(34.0))
            .px(px(8.0))
            .pb(px(6.0))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                this.open_panel(Panel::BarMenu { at: event.position }, window, cx);
            }))
            .child(
                div()
                    .id("bookmarks-shown")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .overflow_x_scroll()
                    .when(empty, |el| el.child(div().px(px(8.0)).text_size(px(12.5)).text_color(p.muted).child("Bookmarks you add will appear here")))
                    .children(folders)
                    .children(loose),
            )
            .when(!empty, |el| el.child(small("bar-all", "ellipsis", "All bookmarks", &p).size(px(28.0)).on_click(cx.listener(|this, _, window, cx| this.open_own(Own::Bookmarks, window, cx)))))
    }

    /// `el` can be taken to the place of another bookmark, and others to its own.
    fn carries(&self, el: Stateful<Div>, bookmark: &Bookmark, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let here = bookmark.url.clone();
        let carried = Carried { url: here.clone(), title: bookmark.title.clone().into(), ground: p.over, ink: p.text };
        el.on_drag(carried, |carried, _, _, cx| cx.new(|_| carried.clone())).drag_over::<Carried>(move |s, _, _, _| s.bg(p.wash)).on_drop(cx.listener(move |_, carried: &Carried, _, cx| {
            cx.stop_propagation();
            store(cx).update(cx, |store, cx| {
                store.move_bookmark(&carried.url, &here);
                cx.notify();
            });
        }))
    }

    pub fn render_bar_menu(&mut self, cx: &mut Context<Self>) -> Div {
        panel(&self.palette)
            .w(px(250.0))
            .p(px(6.0))
            .child(self.item("bar-manage", "star", "All bookmarks", "Ctrl+Shift+O", cx, |this, window, cx| this.open_own(Own::Bookmarks, window, cx)))
            .child(self.item("bar-hide", "eye-off", "Hide bookmarks bar", "Ctrl+Shift+B", cx, |_, _, cx| Self::toggle_bar(cx)))
    }

    /// What a folder has, as a menu.
    pub fn render_folder(&mut self, n: usize, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let (name, inside) = {
            let store = store(cx).read(cx);
            let name = store.folders().get(n)?.clone();
            let inside: Vec<Bookmark> = store.bookmarks.iter().filter(|b| b.folder == name).cloned().collect();
            (name, inside)
        };
        store(cx).update(cx, |store, _| store.load_icons(inside.iter().map(|b| b.url.clone())));
        let several = inside.len() > 1;
        let rows: Vec<_> = inside.iter().enumerate().map(|(i, b)| self.page_row(("in-folder", i), &b.url, &b.title, cx)).collect();
        Some(
            panel(&p)
                .w(px(300.0))
                .p(px(6.0))
                .child(div().id("in-folder-list").flex().flex_col().max_h(px(420.0)).overflow_y_scroll().children(rows))
                .when(several, |el| el.child(rule(&p)).child(self.item("folder-open", "layers", "Open all in tabs", "", cx, move |this, window, cx| this.open_folder(&name, window, cx)))),
        )
    }

    fn open_folder(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let urls: Vec<String> = store(cx).read(cx).bookmarks.iter().filter(|b| b.folder == folder).map(|b| b.url.clone()).collect();
        for url in urls {
            self.open_tab(&url, 0, true, window, cx);
        }
    }

    pub fn render_folder_menu(&mut self, n: usize, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let name = store(cx).read(cx).folders().get(n)?.clone();
        let count = store(cx).read(cx).bookmarks.iter().filter(|b| b.folder == name).count();
        let (open, loose, gone) = (name.clone(), name.clone(), name);
        let words = if count == 1 { "1 bookmark removed".to_owned() } else { format!("{count} bookmarks removed") };
        Some(
            panel(&p)
                .w(px(250.0))
                .p(px(6.0))
                .child(self.item("f-open", "layers", "Open all in tabs", "", cx, move |this, window, cx| this.open_folder(&open, window, cx)))
                .child(self.item("f-name", "pencil", "Rename…", "", cx, move |this, window, cx| this.edit(Edit::Folder(n), window, cx)))
                .child(rule(&p))
                .child(self.item("f-loose", "folder-open", "Ungroup", "", cx, move |_, _, cx| {
                    store(cx).update(cx, |store, cx| {
                        store.rename_folder(&loose, "");
                        cx.notify();
                    });
                }))
                .child(self.item("f-gone", "trash", "Remove folder and bookmarks", "", cx, move |this, _, cx| {
                    let gone = gone.clone();
                    this.remove_bookmarks(words.clone(), move |b| b.folder == gone, cx);
                })),
        )
    }

    pub fn render_bookmark_menu(&mut self, n: usize, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let url = store(cx).read(cx).bookmarks.get(n)?.url.clone();
        let (gone, copied) = (url.clone(), url.clone());
        Some(
            self.open_rows(&url, cx)
                .child(rule(&p))
                .child(self.item("k-copy", "link", "Copy address", "", cx, move |this, _, cx| this.copy_address(&copied, cx)))
                .child(self.item("k-edit", "pencil", "Edit…", "", cx, move |this, window, cx| this.edit(Edit::Bookmark(n), window, cx)))
                .child(self.item("k-gone", "trash", "Remove", "", cx, move |this, _, cx| this.remove_bookmark(&gone, cx))),
        )
    }

    /// A menu that begins with the ways to open `url`.
    pub fn open_rows(&self, url: &str, cx: &mut Context<Self>) -> Div {
        let (tab, apart, private) = (url.to_owned(), url.to_owned(), url.to_owned());
        panel(&self.palette)
            .w(px(250.0))
            .p(px(6.0))
            .child(self.item("o-tab", "plus", "Open in new tab", "", cx, move |this, window, cx| {
                this.open_tab(&tab, 0, true, window, cx);
            }))
            .child(self.item("o-window", "app-window", "Open in new window", "", cx, move |this, _, cx| this.open_apart(&apart, this.private, cx)))
            .child(self.item("o-private", "eye-off", "Open in private window", "", cx, move |this, _, cx| this.open_apart(&private, true, cx)))
    }

    // ---- the page of all of them ----

    pub fn render_bookmarks(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let look = self.look.read(cx).value().trim().to_lowercase();
        let (found, folders, any) = {
            let store = store(cx).read(cx);
            let fits = |text: &str| text.to_lowercase().contains(&look);
            let found: Vec<(usize, Bookmark)> = store.bookmarks.iter().cloned().enumerate().filter(|(_, b)| look.is_empty() || fits(&b.url) || fits(&b.title) || fits(&b.folder)).collect();
            (found, store.folders(), !store.bookmarks.is_empty())
        };
        if found.is_empty() {
            return if any { self.nothing("search", "No matching bookmarks", "Try part of a title, an address or a folder") } else { self.nothing("star", "No bookmarks yet", "Click the star in the address bar to bookmark a page, or import a file from another browser") };
        }
        store(cx).update(cx, |store, _| store.load_icons(found.iter().map(|(_, b)| b.url.clone())));
        let mut list = div().flex().flex_col();
        for (n, bookmark) in found.iter().filter(|(_, b)| b.folder.is_empty()) {
            list = list.child(self.bookmark_line(*n, bookmark, cx));
        }
        for (n, folder) in folders.iter().enumerate() {
            let inside: Vec<_> = found.iter().filter(|(_, b)| b.folder == *folder).collect();
            if inside.is_empty() {
                continue;
            }
            let shut = look.is_empty() && self.shut.contains(folder);
            let key = folder.clone();
            list = list.child(
                face_row(("folder-head", n), &p)
                    .group("row")
                    .mt(px(10.0))
                    .h(px(36.0))
                    .child(icon(if shut { "chevron-right" } else { "chevron-down" }, 14.0, p.faint))
                    .child(icon(if shut { "folder" } else { "folder-open" }, 16.0, p.muted))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(folder.clone()))
                    .child(div().text_size(px(12.0)).text_color(p.muted).child(inside.len().to_string()))
                    .child(div().flex_1())
                    .child(small(("folder-more", n), "ellipsis", "More", &p).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_panel(Panel::FolderMenu { n, at: event.position() }, window, cx);
                    })))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        this.open_panel(Panel::FolderMenu { n, at: event.position }, window, cx);
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.shut.remove(&key) {
                            this.shut.insert(key.clone());
                        }
                        cx.notify();
                    })),
            );
            if !shut {
                let mut rows = div().pl(px(24.0)).flex().flex_col();
                for (n, bookmark) in inside {
                    rows = rows.child(self.bookmark_line(*n, bookmark, cx));
                }
                list = list.child(rows);
            }
        }
        list.into_any_element()
    }

    fn bookmark_line(&self, n: usize, bookmark: &Bookmark, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let gone = bookmark.url.clone();
        let row = self.row(("bookmark", n).into(), &bookmark.url, &bookmark.title, cx);
        self.carries(row, bookmark, cx)
            .child(quiet(small("edit", "pencil", "Edit", &p), "row", &p).on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.edit(Edit::Bookmark(n), window, cx);
            })))
            .child(quiet(small("remove", "trash", "Remove", &p), "row", &p).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.remove_bookmark(&gone, cx);
            })))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                this.open_panel(Panel::BookmarkMenu { n, at: event.position }, window, cx);
            }))
            .into_any_element()
    }

    /// Bookmarks in and out of a file, beside the page's title.
    pub fn render_bookmark_files(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let any = !store(cx).read(cx).bookmarks.is_empty();
        div()
            .flex()
            .flex_none()
            .gap(px(8.0))
            .child(button("bookmarks-in", "Import…", false, &p).tooltip(tip("From an HTML file")).on_click(cx.listener(|_, _, _, cx| {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
                cx.spawn(async move |this, cx| {
                    let Some(file) = asked.await.ok().and_then(Result::ok).flatten().and_then(|files| files.into_iter().next()) else { return };
                    let read = cx.background_executor().spawn(async move { std::fs::read(file).map(|bytes| bookmarks_file::read(&String::from_utf8_lossy(&bytes))) }).await;
                    let _ = this.update(cx, |this, cx| {
                        let words = match read {
                            Err(why) => format!("The file could not be read: {why}"),
                            Ok(found) if found.is_empty() => "There are no bookmarks in that file".to_owned(),
                            Ok(found) => match store(cx).update(cx, |store, cx| {
                                cx.notify();
                                store.take_bookmarks(found)
                            }) {
                                0 => "These bookmarks are here already".to_owned(),
                                1 => "1 bookmark added".to_owned(),
                                n => format!("{n} bookmarks added"),
                            },
                        };
                        this.notify(words, cx);
                    });
                })
                .detach();
            })))
            .when(any, |el| {
                el.child(button("bookmarks-out", "Export…", false, &p).tooltip(tip("To an HTML file")).on_click(cx.listener(|_, _, _, cx| {
                    let dir = store(cx).read(cx).downloads_dir();
                    let asked = cx.prompt_for_new_path(&dir, Some("bookmarks.html"));
                    cx.spawn(async move |this, cx| {
                        let Some(path) = asked.await.ok().and_then(Result::ok).flatten() else { return };
                        let _ = this.update(cx, |this, cx| {
                            let text = {
                                let store = store(cx).read(cx);
                                bookmarks_file::write(&store.bookmarks, &store.folders())
                            };
                            let words = match std::fs::write(&path, text) {
                                Ok(()) => "Bookmarks exported".to_owned(),
                                Err(why) => format!("The file could not be written: {why}"),
                            };
                            this.notify(words, cx);
                        });
                    })
                    .detach();
                })))
            })
    }
}
