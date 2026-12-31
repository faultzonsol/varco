//! What opens over the page: the menu, a tab's menu, the downloads, what a site is and may do,
//! its questions, and the search in the page.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_view::{DownloadProgress, Failure, name_end};
use varco_view::api::{Command, DownloadState, PermissionKind};

use crate::actions::*;
use crate::shell::{Own, Panel, Shell};
use crate::store::{Download, ONCE_IN, TabLayout, store};
use crate::strip::{TITLEBAR_HEIGHT, captions_width, has_captions};
use crate::toolbar::TOOLBAR_HEIGHT;
use crate::ui::{Reach as _, button, bytes, face_row, icon, left, menu_row, panel, rule, site_icon, small, switch, tip};
use crate::address;

/// How wide the bookmark's card is.
pub const CARD: f32 = 340.0;
/// Whether the engine of this build can keep a page as a file.
pub const SAVES: bool = cfg!(any(feature = "engine", not(feature = "native")));

pub fn permission_words(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "Camera" => ("camera", "use your camera"),
        "Microphone" => ("mic", "use your microphone"),
        "Location" => ("map-pin", "know your location"),
        "Notifications" => ("bell", "show notifications"),
        _ => ("clipboard", "see your clipboard"),
    }
}

/// Whether opening the file shows it, and runs nothing: any other is shown in its folder, a page
/// too, which could read the files beside it.
fn only_shows(file: &std::path::Path) -> bool {
    const KINDS: &[&str] = &[
        "pdf", "txt", "md", "csv", "json", "epub", "docx", "xlsx", "pptx", "odt", "ods", "odp", "png", "jpg", "jpeg", "gif", "webp", "avif", "bmp",
        "tif", "tiff", "heic", "mp3", "m4a", "aac", "ogg", "opus", "flac", "wav", "mp4", "m4v", "webm", "mkv", "mov", "avi", "zip", "tar", "gz", "xz",
        "bz2", "zst", "7z", "rar",
    ];
    file.extension().and_then(|kind| kind.to_str()).is_some_and(|kind| KINDS.contains(&kind.to_ascii_lowercase().as_str()))
}

/// The icon of a file of this kind.
fn kind_icon(file: &std::path::Path) -> &'static str {
    let kind = file.extension().and_then(|kind| kind.to_str()).unwrap_or_default().to_ascii_lowercase();
    match kind.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "tif" | "tiff" | "heic" | "svg" => "image",
        "mp4" | "m4v" | "webm" | "mkv" | "mov" | "avi" => "film",
        "mp3" | "m4a" | "aac" | "ogg" | "opus" | "flac" | "wav" => "music",
        "zip" | "tar" | "gz" | "xz" | "bz2" | "zst" | "7z" | "rar" => "file-archive",
        "deb" | "rpm" | "exe" | "msi" | "appimage" | "dmg" | "iso" => "package",
        "pdf" | "txt" | "md" | "csv" | "json" | "epub" | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "html" => "file-text",
        _ => "file",
    }
}

impl Shell {
    pub fn render_panel(&mut self, inline: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (open, p) = (self.panel?, self.palette);
        let content = match open {
            Panel::Menu => self.render_menu(cx),
            Panel::Downloads => self.render_downloads(cx),
            Panel::Site => self.render_site(cx),
            Panel::Volume => self.render_volume(window.viewport_size().height - px(TOOLBAR_HEIGHT + TITLEBAR_HEIGHT + 12.0), cx),
            Panel::Trail => self.render_trail(cx),
            Panel::Bookmark => self.render_bookmark_card(window, cx)?,
            Panel::Tab { id, .. } => self.render_tab_menu(id, cx)?,
            Panel::Folder { n, .. } => self.render_folder(n, cx)?,
            Panel::FolderMenu { n, .. } => self.render_folder_menu(n, cx)?,
            Panel::BookmarkMenu { n, .. } => self.render_bookmark_menu(n, cx)?,
            Panel::BarMenu { .. } => self.render_bar_menu(cx),
            Panel::Address { .. } => self.render_address_menu(cx),
            Panel::Shortcut { n, .. } => self.render_shortcut_menu(n, cx)?,
            Panel::Tabs => self.render_tabs(window, cx),
            Panel::Keys => self.render_keys(cx),
            Panel::Clear => self.render_clear(cx),
            Panel::Edit(edit) => self.render_edit(edit, window, cx),
        };
        let middle = matches!(open, Panel::Tabs | Panel::Keys | Panel::Clear | Panel::Edit(_));
        let content = content
            .id("panel")
            .track_focus(&self.panel_focus)
            .tab_index(0)
            .tab_stop(false)
            .tab_group()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "down" => this.step_panel(true, window, cx),
                    "up" => this.step_panel(false, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }));
        let shade = div()
            .id("panel-out")
            .absolute()
            .inset_0()
            .occlude()
            .when(middle, |el| crate::frame::round(el, crate::frame::corners(window)).bg(hsla(0.0, 0.0, 0.0, if p.dark { 0.45 } else { 0.22 })))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                window.prevent_default();
                this.close_panel(window, cx);
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, window, cx| {
                window.prevent_default();
                this.close_panel(window, cx);
            }));
        let field = self.field.get();
        let at = |at| anchored().position(at).snap_to_window_with_margin(px(8.0));
        let placed = match open {
            Panel::Tab { at: pointer, .. }
            | Panel::Folder { at: pointer, .. }
            | Panel::FolderMenu { at: pointer, .. }
            | Panel::BookmarkMenu { at: pointer, .. }
            | Panel::BarMenu { at: pointer }
            | Panel::Address { at: pointer }
            | Panel::Shortcut { at: pointer, .. } => at(pointer).child(content).into_any_element(),
            Panel::Site => at(point(field.left(), field.bottom() + px(5.0))).child(content).into_any_element(),
            Panel::Bookmark => at(point(field.right() - px(CARD), field.bottom() + px(5.0))).child(content).into_any_element(),
            Panel::Trail => at(point(crate::frame::left(window) + px(8.0), field.bottom() + px(5.0))).child(content).into_any_element(),
            _ if middle => div().absolute().inset_0().flex().justify_center().items_start().pt(px(72.0)).px(px(16.0)).child(content).into_any_element(),
            _ => {
                let right = px(10.0) + if inline && has_captions(window) { captions_width() } else { px(0.0) };
                let top = px(TOOLBAR_HEIGHT - 4.0 + if inline { 0.0 } else { TITLEBAR_HEIGHT });
                div().absolute().right(right).top(top).child(content).into_any_element()
            }
        };
        Some(deferred(div().absolute().inset_0().child(shade).child(placed)).with_priority(2).into_any_element())
    }

    /// A row of a menu: closes it, then does what it says.
    pub fn item(&self, id: &'static str, name: &str, label: impl Into<SharedString>, key: &str, cx: &mut Context<Self>, act: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static) -> Stateful<Div> {
        menu_row(id, Some(name), label, key, &self.palette).on_click(cx.listener(move |this, _, window, cx| {
            this.close_panel(window, cx);
            act(this, window, cx);
            cx.notify();
        }))
    }

    fn render_menu(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let zoom = self.page().map(|page| page.read(cx).zoom());
        let history = if cfg!(target_os = "macos") { "Ctrl+Y" } else { "Ctrl+H" };
        panel(&p)
            .w(px(280.0))
            .p(px(6.0))
            .child(self.item("m-tab", "plus", "New tab", "Ctrl+T", cx, |this, window, cx| this.new_tab(window, cx)))
            .child(self.item("m-window", "app-window", "New window", "Ctrl+N", cx, |_, _, cx| crate::open_window(false, Default::default(), cx)))
            .child(self.item("m-private", "eye-off", "New private window", "Ctrl+Shift+N", cx, |_, _, cx| crate::open_window(true, Default::default(), cx)))
            .child(rule(&p))
            .when_some(zoom, |el, zoom| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .h(px(34.0))
                        .pl(px(10.0))
                        .child(icon("zoom-in", 16.0, p.muted))
                        .child(div().flex_1().pl(px(6.0)).child("Zoom"))
                        .child(small("z-out", "minus", "Zoom out", &p).on_click(cx.listener(|this, _, _, cx| this.zoom_by(-1, cx))))
                        .child(
                            div()
                                .id("z-reset")
                                .w(px(48.0))
                                .rounded(px(6.0))
                                .text_center()
                                .hover(move |s| s.bg(p.hover))
                                .tooltip(tip("Reset zoom"))
                                .child(format!("{}%", (zoom * 100.0).round()))
                                .reach(&p)
                                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(0, cx))),
                        )
                        .child(small("z-in", "plus", "Zoom in", &p).on_click(cx.listener(|this, _, _, cx| this.zoom_by(1, cx))))
                        .child(small("z-full", "maximize", "Full screen", &p).on_click(cx.listener(|this, _, window, cx| {
                            this.close_panel(window, cx);
                            window.toggle_fullscreen();
                        }))),
                )
                .child(self.item("m-find", "search", "Find in page", "Ctrl+F", cx, |_, window, cx| window.dispatch_action(Box::new(Find), cx)))
                .when(self.tab().readable || self.tab().article.is_some(), |el| el.child(self.item("m-read", "book-open", "Reading view", "F9", cx, |this, window, cx| this.toggle_reading(window, cx))))
                .when(SAVES, |el| el.child(self.item("m-save", "file-down", "Save page", "Ctrl+S", cx, |this, _, cx| this.save_page(cx))))
                .child(rule(&p))
            })
            .child(self.item("m-history", "history", "History", history, cx, |this, window, cx| this.open_own(Own::History, window, cx)))
            .child(self.item("m-bookmarks", "star", "Bookmarks", "Ctrl+Shift+O", cx, |this, window, cx| this.open_own(Own::Bookmarks, window, cx)))
            .child(self.item("m-downloads", "download", "Downloads", "Ctrl+J", cx, |this, window, cx| this.open_own(Own::Downloads, window, cx)))
            .child(rule(&p))
            .child(self.item("m-settings", "settings", "Settings", "Ctrl+,", cx, |this, window, cx| this.open_own(Own::Settings, window, cx)))
            .child(self.item("m-keys", "keyboard", "Keyboard shortcuts", "Ctrl+/", cx, |this, window, cx| this.open_panel(Panel::Keys, window, cx)))
            .child(self.item("m-quit", "log-out", "Quit", "Ctrl+Q", cx, |_, _, cx| cx.quit()))
    }

    fn render_address_menu(&mut self, cx: &mut Context<Self>) -> Div {
        let url = self.tab().url.clone();
        let copied = cx.read_from_clipboard().and_then(|item| item.text()).is_some_and(|text| !text.trim().is_empty());
        let mut menu = panel(&self.palette).w(px(260.0)).p(px(6.0));
        if !url.is_empty() {
            menu = menu.child(self.item("a-copy", "copy", "Copy address", "", cx, move |this, _, cx| this.copy_address(&url, cx)));
        }
        if copied {
            menu = menu.child(self.item("a-paste", "clipboard", "Paste and go", "Ctrl+Shift+V", cx, |this, window, cx| this.paste_and_go(window, cx)));
        }
        menu.child(self.item("a-edit", "pencil", "Edit address", "Ctrl+L", cx, |this, window, cx| this.focus_address(window, cx)))
    }

    /// The pages this tab has shown before the one on screen, the last one first.
    pub fn trail(&self) -> impl Iterator<Item = &(String, String)> {
        let here = &self.tab().url;
        self.tab().trail.iter().rev().filter(move |(url, _)| url != here)
    }

    fn render_trail(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let pages: Vec<(String, String)> = self.trail().cloned().collect();
        let rows: Vec<_> = pages.into_iter().enumerate().map(|(n, (url, title))| self.page_row(("trail", n), &url, &title, cx)).collect();
        panel(&p).w(px(340.0)).p(px(6.0)).child(div().px(px(10.0)).py(px(5.0)).text_size(px(12.0)).text_color(p.muted).child("Earlier in this tab")).children(rows)
    }

    /// A page in a menu: its icon and its title.
    pub fn page_row(&self, id: impl Into<ElementId>, url: &str, title: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let (go, aside) = (url.to_owned(), url.to_owned());
        let title = if title.is_empty() { address::short(url) } else { title.to_owned() };
        face_row(id, &p)
            .child(site_icon(store(cx).read(cx).icon(url), &address::host(url), 16.0, &p))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.close_panel(window, cx);
                this.follow(&go, event, window, cx);
            }))
            .on_aux_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.follow(&aside, event, window, cx)))
    }

    fn render_tab_menu(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let at = self.tabs.iter().position(|tab| tab.id == id)?;
        let tab = &self.tabs[at];
        let (pinned, web, url) = (tab.pinned, tab.page().is_some(), tab.url.clone());
        let muted = tab.page().is_some_and(|page| page.read(cx).is_muted());
        let last = at + 1 == self.tabs.len();
        let several = self.tabs.len() > 1;
        let mut menu = panel(&p).w(px(264.0)).p(px(6.0));
        if web {
            menu = menu
                .child(self.item("t-reload", "rotate-cw", "Reload", "", cx, move |this, _, cx| {
                    if let Some(page) = this.tabs.iter().find(|tab| tab.id == id).and_then(|tab| tab.page()).cloned() {
                        page.update(cx, |page, cx| page.reload(cx));
                    }
                }))
                .child(self.item("t-copy", "copy", "Duplicate", "", cx, move |this, window, cx| this.duplicate(id, window, cx)))
                .child(self.item("t-pin", if pinned { "pin-off" } else { "pin" }, if pinned { "Unpin" } else { "Pin" }, "", cx, move |this, window, cx| this.pin(id, window, cx)))
                .child(self.item("t-mute", if muted { "volume-2" } else { "volume-x" }, if muted { "Unmute" } else { "Mute" }, "", cx, move |this, _, cx| this.mute(id, cx)))
                .when(cfg!(feature = "engine") && store(cx).read(cx).settings.volume.enabled, |el| {
                    el.child(self.item("t-volume", "sliders-horizontal", "Volume…", "", cx, move |this, window, cx| {
                        this.show_id(id, window, cx);
                        this.open_panel(Panel::Volume, window, cx);
                    }))
                })
                .child(self.item("t-address", "link", "Copy address", "", cx, move |this, _, cx| this.copy_address(&url, cx)));
            if several {
                menu = menu
                    .child(self.item("t-window", "app-window", "Move to new window", "", cx, move |this, window, cx| this.move_to_window(id, window, cx)))
                    .child(self.item("t-keep", "star", "Bookmark all tabs", "Ctrl+Shift+D", cx, |this, _, cx| this.bookmark_all(cx)));
            }
            menu = menu.child(rule(&p));
        }
        menu = menu.child(self.item("t-close", "x", "Close", if at == self.active { "Ctrl+W" } else { "" }, cx, move |this, window, cx| this.close(id, window, cx)));
        if several {
            menu = menu.child(self.item("t-others", "circle-x", "Close other tabs", "", cx, move |this, window, cx| this.close_where(|_, tab| tab.id != id, window, cx)));
        }
        if !last {
            let (icon, label) = if store(cx).read(cx).settings.tab_layout == TabLayout::Horizontal {
                ("chevron-right", "Close tabs to the right")
            } else {
                ("chevron-down", "Close tabs below")
            };
            menu = menu.child(self.item("t-following", icon, label, "", cx, move |this, window, cx| {
                let at = this.tabs.iter().position(|tab| tab.id == id).unwrap_or(0);
                this.close_where(|n, _| n > at, window, cx);
            }));
        }
        if self.can_reopen() {
            menu = menu.child(rule(&p)).child(self.item("t-reopen", "undo-2", "Reopen closed tab", "Ctrl+Shift+T", cx, |this, window, cx| this.reopen(window, cx)));
        }
        Some(menu)
    }

    fn render_downloads(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let rows: Vec<AnyElement> = {
            let seen: Vec<usize> = store(cx).read(cx).downloads_in(self.private).take(5).collect();
            seen.into_iter().map(|n| self.render_download(n, cx)).collect()
        };
        let empty = rows.is_empty();
        panel(&p)
            .w(px(380.0))
            .p(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(px(10.0))
                    .pr(px(4.0))
                    .h(px(36.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).child("Downloads"))
                    .child(small("d-folder", "folder-open", "Open folder", &p).on_click(cx.listener(|_, _, _, cx| {
                        let dir = store(cx).read(cx).downloads_dir();
                        cx.open_with_system(&dir);
                    }))),
            )
            .when(empty, |el| el.child(div().px(px(10.0)).py(px(14.0)).text_color(p.muted).child("Files you download will appear here")))
            .children(rows)
            .child(rule(&p))
            .child(self.item("d-all", "download", "Show all downloads", "Ctrl+J", cx, |this, window, cx| this.open_own(Own::Downloads, window, cx)))
    }

    /// A download, in the panel and in the page of all of them.
    pub fn render_download(&self, n: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let the_store = store(cx);
        let store = the_store.read(cx);
        let download = &store.downloads[n];
        let Download { id, tab, url, path, received, total, state, .. } = download;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let site = name_end(&address::host(url), 40);
        let kind = kind_icon(path);
        let words = match state {
            DownloadState::Running => {
                let mut words = match total.filter(|total| *total > 0) {
                    Some(total) => format!("{}% · {} of {}", received * 100 / total, bytes(*received), bytes(total)),
                    None => bytes(*received),
                };
                if let Some(seconds) = download.left() {
                    words += &format!(" · {}", left(seconds));
                }
                words
            }
            DownloadState::Done if site.is_empty() => bytes(*received),
            DownloadState::Done => format!("{} · {site}", bytes(*received)),
            DownloadState::Failed(why) => why.clone(),
        };
        let running = *state == DownloadState::Running;
        let done = *state == DownloadState::Done;
        let part = total.filter(|total| *total > 0).map(|total| (*received as f32 / total as f32).min(1.0));
        let (id, tab, file, folder, changed, again) = (*id, *tab, path.clone(), path.clone(), download.changed, url.clone());
        let failed = matches!(state, DownloadState::Failed(_));
        // The page may have put the row under the pointer.
        let meant = move |this: &Shell| this.popped.elapsed() >= ONCE_IN && changed.elapsed() >= ONCE_IN;
        let hover = p.hover;
        div()
            .id(("download", n))
            .group("download")
            .flex()
            .items_center()
            .gap(px(12.0))
            .min_h(px(54.0))
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .hover(move |s| s.bg(hover))
            .child(icon(if failed { "circle-alert" } else { kind }, 20.0, if failed { p.danger } else { p.muted }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(div().truncate().child(name))
                    .when(running, |el| {
                        el.child(div().h(px(4.0)).rounded(px(2.0)).bg(p.selected).child(div().h_full().w(relative(part.unwrap_or(0.08))).rounded(px(2.0)).bg(p.accent)))
                    })
                    .child(div().truncate().text_size(px(12.0)).text_color(p.muted).child(words)),
            )
            .when(running, |el| {
                el.child(small("d-stop", "x", "Cancel", &p).on_click(cx.listener(move |_, _, _, cx| {
                    // The engine says nothing more of it.
                    let _ = varco_view::send(Command::DownloadCancel { tab, id }, cx);
                    let state = DownloadState::Failed("Canceled".into());
                    crate::store::store(cx).update(cx, |store, cx| store.progress(DownloadProgress { id, received: 0, total: None, state }, cx));
                })))
            })
            .when(failed, |el| el.child(small("d-again", "rotate-cw", "Download again", &p).on_click(cx.listener(move |this, _, window, cx| this.download_again(n, &again, window, cx)))))
            .when(done, |el| {
                el.child(small("d-show", "folder", "Show in folder", &p).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if meant(this) && this.still_there(&folder, cx) {
                        cx.reveal_path(&folder);
                    }
                })))
            })
            .when(!running, |el| {
                el.child(small("d-forget", "x", "Remove from the list", &p).on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    crate::store::store(cx).update(cx, |store, cx| {
                        if n < store.downloads.len() && store.downloads[n].state != DownloadState::Running {
                            store.downloads.remove(n);
                            store.save_downloads();
                        }
                        cx.notify();
                    });
                })))
            })
            .when(done, |el| {
                el.reach(&p).on_click(cx.listener(move |this, _, _, cx| {
                    if !meant(this) || !this.still_there(&file, cx) {
                    } else if only_shows(&file) {
                        cx.open_with_system(&file);
                    } else {
                        cx.reveal_path(&file);
                    }
                }))
            })
            .into_any_element()
    }

    /// The file may have been moved since: then nothing opens, and the person is told why.
    fn still_there(&mut self, file: &std::path::Path, cx: &mut Context<Self>) -> bool {
        let there = file.exists();
        if !there {
            self.notify("The file was moved or deleted".into(), cx);
        }
        there
    }

    /// The download at `n` is asked for anew, from `url`.
    fn download_again(&mut self, n: usize, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        store(cx).update(cx, |store, cx| {
            if store.downloads.get(n).is_some_and(|d| d.url == url) {
                store.downloads.remove(n);
                store.save_downloads();
            }
            cx.notify();
        });
        self.panel = None;
        match self.page() {
            Some(page) => page.update(cx, |page, cx| {
                let tab = page.tab();
                page.send(Command::Download { tab, url: url.to_owned() }, cx);
            }),
            None => {
                self.open_tab(url, 0, false, window, cx);
            }
        }
    }

    /// The line over the page, and what it offers.
    pub fn render_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (text, offer) = self.told()?;
        let line = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .flex_none()
            .max_w(relative(0.8))
            .min_h(px(40.0))
            .pl(px(18.0))
            .pr(px(if offer.is_some() { 8.0 } else { 18.0 }))
            .py(px(6.0))
            .rounded(px(12.0))
            .bg(hsla(0.62, 0.10, 0.14, 0.96))
            .text_color(white())
            .text_size(px(13.5))
            .shadow_lg()
            .occlude()
            .child(div().when(offer.is_some(), |el| el.flex_none()).child(text));
        let line = line.children(offer.map(|(label, act)| {
            div()
                .id("notice-act")
                .flex_none()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .bg(hsla(0.0, 0.0, 1.0, 0.16))
                .hover(|s| s.bg(hsla(0.0, 0.0, 1.0, 0.26)))
                .font_weight(FontWeight::MEDIUM)
                .child(label)
                .reach(&self.palette)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.told_enough(cx);
                    act(this, window, cx);
                }))
        }));
        Some(deferred(div().absolute().top(px(24.0)).left_0().right_0().flex().justify_center().child(line)).with_priority(1))
    }

    /// What the site is and what it may do.
    fn render_site(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let url = self.tab().url.clone();
        let (host, origin) = (address::host(&url), address::origin(&url));
        let bad = self.page().is_some_and(|page| matches!(page.read(cx).failure(), Some(Failure::Certificate { .. })));
        let secure = !bad && self.page().is_some_and(|page| page.read(cx).is_secure());
        let (name, color, title, words) = if secure {
            ("lock", p.success, "Connection is secure", "Your information, such as passwords or card numbers, is private when it is sent to this site.")
        } else if bad {
            ("shield-alert", p.danger, "Connection is not secure", "This site’s certificate is not valid. Don’t enter passwords or card numbers.")
        } else if url.starts_with("http://") {
            ("lock-open", p.warning, "Connection is not secure", "Others on the network could see or change what you send to this site. Don’t enter passwords or card numbers.")
        } else {
            ("info", p.muted, "No connection details", "The page hasn’t loaded.")
        };
        let answers: Vec<(String, bool)> =
            store(cx).read(cx).permissions.get(&origin).map(|kinds| kinds.iter().map(|(k, v)| (k.clone(), *v)).collect()).unwrap_or_default();
        panel(&p)
            .w(px(340.0))
            .p(px(16.0))
            .gap(px(12.0))
            .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).truncate().child(name_end(&host, 34)))
            .child(
                div()
                    .flex()
                    .gap(px(12.0))
                    .child(div().pt(px(1.0)).child(icon(name, 17.0, color)))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.0)).child(div().font_weight(FontWeight::MEDIUM).child(title)).child(
                        div().text_size(px(12.5)).text_color(p.muted).child(words),
                    )),
            )
            .when(!answers.is_empty(), |el| el.child(rule(&p)).children(answers.into_iter().map(|(kind, allow)| self.render_answer(origin.clone(), kind, allow, cx))))
    }

    /// A site's permission, with its switch and the way to forget it: the site asks again.
    pub fn render_answer(&self, origin: String, kind: String, allow: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (name, _) = permission_words(&kind);
        let id = SharedString::from(format!("{origin}-{kind}"));
        let (o, k, kept) = (origin.clone(), kind.clone(), kind.clone());
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .h(px(32.0))
            .child(icon(name, 16.0, p.muted))
            .child(div().flex_1().child(kind))
            .child(switch(id.clone(), kept.clone(), allow, &p).on_click(cx.listener(move |_, _, _, cx| {
                store(cx).update(cx, |store, cx| {
                    store.permit(&o, &k, Some(!allow));
                    cx.notify();
                });
            })))
            .child(small(SharedString::from(format!("{id}-forget")), "x", "Reset", &p).on_click(cx.listener(move |_, _, _, cx| {
                store(cx).update(cx, |store, cx| {
                    store.permit(&origin, &kept, None);
                    cx.notify();
                });
            })))
            .into_any_element()
    }

    /// The question of a site, under the address field.
    pub fn render_permission(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let ask = self.tab().asks.front()?;
        let (name, words) = permission_words(&format!("{:?}", ask.kind));
        let only_now = matches!(ask.kind, PermissionKind::Camera | PermissionKind::Microphone | PermissionKind::Location);
        let host = name_end(&address::host(&ask.origin), 36);
        let card = panel(&p)
            .w(px(380.0))
            .p(px(16.0))
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(div().flex().flex_none().items_center().justify_center().size(px(36.0)).rounded(px(10.0)).bg(p.selected).child(icon(name, 18.0, p.accent)))
                    .child(div().flex_1().min_w_0().text_size(px(14.0)).child(div().font_weight(FontWeight::SEMIBOLD).child(host)).child(div().text_color(p.muted).child(format!("wants to {words}")))),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(button("no", "Block", false, &p).on_click(cx.listener(|this, _, _, cx| this.answer_permission(false, true, cx))))
                    .when(only_now, |el| el.child(button("once", "Allow this time", false, &p).on_click(cx.listener(|this, _, _, cx| this.answer_permission(true, false, cx)))))
                    .child(button("yes", "Allow", true, &p).on_click(cx.listener(|this, _, _, cx| this.answer_permission(true, true, cx)))),
            );
        let field = self.field.get();
        Some(self.hang(field.left(), card))
    }

    /// `card` under the address field, over the lower edge of the bar: no page can draw there, so
    /// one knows that it is the browser who asks.
    fn hang(&self, left: Pixels, card: impl IntoElement) -> AnyElement {
        let at = point(left, self.field.get().bottom() + px(2.0));
        deferred(anchored().position(at).snap_to_window_with_margin(px(8.0)).child(card)).with_priority(1).into_any_element()
    }

    /// What the page or its server asks: `confirm`, a name and a password.
    pub fn render_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = self.page()?.update(cx, |page, cx| page.sheet(window, cx))?;
        Some(self.hang(self.field.get().center().x - px(200.0), sheet))
    }

    pub fn render_find(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let find = self.find.as_ref()?;
        let typed = !self.find_text.read(cx).value().is_empty();
        let none = typed && find.total == 0;
        let case = find.match_case;
        let count = if typed { format!("{} of {}", find.current, find.total) } else { String::new() };
        let bar = panel(&p)
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .h(px(44.0))
            .pl(px(6.0))
            .pr(px(8.0))
            .max_w_full()
            .child(div().w(px(210.0)).min_w_0().child(Input::new(&self.find_text).appearance(false).text_size(px(13.5))))
            .child(div().min_w(px(58.0)).text_right().pr(px(8.0)).text_size(px(12.5)).text_color(if none { p.danger } else { p.muted }).child(count))
            .child(div().w(px(1.0)).h(px(20.0)).mr(px(4.0)).bg(p.line))
            .child(small("f-prev", "chevron-up", "Previous", &p).size(px(28.0)).on_click(cx.listener(|this, _, _, cx| this.find_next(false, true, cx))))
            .child(small("f-next", "chevron-down", "Next", &p).size(px(28.0)).on_click(cx.listener(|this, _, _, cx| this.find_next(true, true, cx))))
            .child(small("f-case", "case-sensitive", "Match case", &p).size(px(28.0)).when(case, |el| el.bg(p.selected)).on_click(cx.listener(|this, _, _, cx| {
                if let Some(find) = &mut this.find {
                    find.match_case = !find.match_case;
                }
                this.find_next(true, false, cx);
            })))
            .child(small("f-close", "x", "Close", &p).size(px(28.0)).on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))));
        Some(deferred(div().absolute().top(px(10.0)).left(px(10.0)).right(px(20.0)).flex().justify_end().child(bar)).with_priority(1).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn files_that_only_show() {
        let shows = |name: &str| super::only_shows(std::path::Path::new(name));
        assert!(shows("a.pdf") && shows("a.b.JPG"));
        assert!(!shows("a.exe") && !shows("a.pdf.desktop") && !shows("a.html") && !shows("a.docm") && !shows("pdf"));
    }
}
