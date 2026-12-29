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
use crate::ui::{button, bytes, icon, left, menu_row, panel, rule, small};
use crate::{address, theme::Palette};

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

impl Shell {
    pub fn render_panel(&mut self, inline: bool, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.panel?;
        let content = match open {
            Panel::Menu => self.render_menu(cx),
            Panel::Downloads => self.render_downloads(cx),
            Panel::Site => self.render_site(cx),
            Panel::Volume => self.render_volume(window.viewport_size().height - px(TOOLBAR_HEIGHT + TITLEBAR_HEIGHT + 12.0), cx),
            Panel::Tab { id, .. } => self.render_tab_menu(id, cx)?,
        };
        let shade = div().id("panel-out").absolute().inset_0().occlude().on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.panel = None;
                cx.notify();
            }),
        );
        let field = self.field.get();
        let at = |at| anchored().position(at).snap_to_window_with_margin(px(8.0));
        let placed = match open {
            Panel::Tab { at: pointer, .. } => at(pointer).child(content).into_any_element(),
            Panel::Site => at(point(field.left(), field.bottom() + px(5.0))).child(content).into_any_element(),
            _ => {
                let right = px(10.0) + if inline && has_captions(window) { captions_width() } else { px(0.0) };
                let top = px(TOOLBAR_HEIGHT - 4.0 + if inline { 0.0 } else { TITLEBAR_HEIGHT });
                div().absolute().right(right).top(top).child(content).into_any_element()
            }
        };
        Some(deferred(div().absolute().inset_0().child(shade).child(placed)).with_priority(2).into_any_element())
    }

    fn render_menu(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let zoom = self.page().map(|page| page.read(cx).zoom());
        let act = |el: Stateful<Div>, action: Box<dyn Action>, cx: &mut Context<Self>| {
            el.on_click(cx.listener(move |this, _, window, cx| {
                this.panel = None;
                window.dispatch_action(action.boxed_clone(), cx);
                cx.notify();
            }))
        };
        let row = |id: &'static str, name: &str, label: &'static str, key: &str| menu_row(id, Some(name), label, key, &p);
        let bar = store(cx).read(cx).settings.bookmarks_bar;
        panel(&p)
            .w(px(272.0))
            .p(px(6.0))
            .child(act(row("m-tab", "plus", "New tab", "Ctrl+T"), Box::new(NewTab), cx))
            .child(act(row("m-window", "app-window", "New window", "Ctrl+N"), Box::new(NewWindow), cx))
            .child(act(row("m-private", "eye-off", "New private window", "Ctrl+Shift+N"), Box::new(NewPrivateWindow), cx))
            .when(self.can_reopen(), |el| el.child(act(row("m-reopen", "undo-2", "Reopen closed tab", "Ctrl+Shift+T"), Box::new(ReopenTab), cx)))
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
                        .child(div().w(px(44.0)).text_center().child(format!("{}%", (zoom * 100.0).round())))
                        .child(small("z-in", "plus", "Zoom in", &p).on_click(cx.listener(|this, _, _, cx| this.zoom_by(1, cx))))
                        .child(small("z-full", "maximize", "Full screen", &p).on_click(cx.listener(|this, _, window, cx| {
                            this.panel = None;
                            window.toggle_fullscreen();
                            cx.notify();
                        }))),
                )
                .child(act(row("m-find", "search", "Find in page", "Ctrl+F"), Box::new(Find), cx))
                .child(rule(&p))
            })
            .child(act(row("m-history", "history", "History", if cfg!(target_os = "macos") { "Ctrl+Y" } else { "Ctrl+H" }), Box::new(ShowHistory), cx))
            .child(act(row("m-bookmarks", "star", "Bookmarks", "Ctrl+Shift+O"), Box::new(ShowBookmarks), cx))
            .child(act(row("m-downloads", "download", "Downloads", "Ctrl+J"), Box::new(ShowDownloads), cx))
            .child(act(
                row("m-bar", if bar { "check" } else { "panel-top" }, "Bookmarks bar", "Ctrl+Shift+B"),
                Box::new(ToggleBookmarksBar),
                cx,
            ))
            .child(rule(&p))
            .child(act(row("m-settings", "settings", "Settings", "Ctrl+,"), Box::new(ShowSettings), cx))
            .child(act(row("m-quit", "log-out", "Quit", "Ctrl+Q"), Box::new(Quit), cx))
    }

    fn render_tab_menu(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let at = self.tabs.iter().position(|tab| tab.id == id)?;
        let tab = &self.tabs[at];
        let (pinned, web) = (tab.pinned, tab.page().is_some());
        let muted = tab.page().is_some_and(|page| page.read(cx).is_muted());
        let last = at + 1 == self.tabs.len();
        type Do = fn(&mut Shell, u64, &mut Window, &mut Context<Shell>);
        let row = |key: &'static str, name: &str, label: &'static str, keys: &str, act: Do| {
            menu_row(key, Some(name), label, keys, &p).on_click(cx.listener(move |this, _, window, cx| {
                this.panel = None;
                act(this, id, window, cx);
                cx.notify();
            }))
        };
        let mut menu = panel(&p).w(px(248.0)).p(px(6.0));
        if web {
            menu = menu
                .child(row("t-reload", "rotate-cw", "Reload", "", |this, id, _, cx| {
                    if let Some(page) = this.tabs.iter().find(|tab| tab.id == id).and_then(|tab| tab.page()).cloned() {
                        page.update(cx, |page, cx| page.reload(cx));
                    }
                }))
                .child(row("t-copy", "copy", "Duplicate tab", "", |this, id, window, cx| this.duplicate(id, window, cx)))
                .child(row("t-pin", if pinned { "pin-off" } else { "pin" }, if pinned { "Unpin tab" } else { "Pin tab" }, "", |this, id, window, cx| this.pin(id, window, cx)))
                .child(row("t-mute", if muted { "volume-2" } else { "volume-x" }, if muted { "Unmute tab" } else { "Mute tab" }, "", |this, id, _, cx| this.mute(id, cx)))
                .child(rule(&p));
        }
        menu = menu.child(row("t-close", "x", "Close tab", "Ctrl+W", |this, id, window, cx| this.close(id, window, cx)));
        if self.tabs.len() > 1 {
            menu = menu.child(row("t-others", "circle-x", "Close other tabs", "", |this, id, window, cx| this.close_where(|_, tab| tab.id != id, window, cx)));
        }
        if !last {
            let (icon, label) = if store(cx).read(cx).settings.tab_layout == TabLayout::Horizontal {
                ("chevron-right", "Close tabs to the right")
            } else {
                ("chevron-down", "Close tabs below")
            };
            menu = menu.child(row("t-following", icon, label, "", |this, id, window, cx| {
                let at = this.tabs.iter().position(|tab| tab.id == id).unwrap_or(0);
                this.close_where(|n, _| n > at, window, cx);
            }));
        }
        if self.can_reopen() {
            menu = menu.child(rule(&p)).child(row("t-reopen", "undo-2", "Reopen closed tab", "Ctrl+Shift+T", |this, _, window, cx| this.reopen(window, cx)));
        }
        Some(menu)
    }

    fn render_downloads(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let rows: Vec<AnyElement> = {
            let the_store = store(cx);
            let n = the_store.read(cx).downloads.len().min(5);
            (0..n).map(|n| self.render_download(n, cx)).collect()
        };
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
            .children(rows)
            .child(rule(&p))
            .child(menu_row("d-all", None, "Show all downloads", "Ctrl+J", &p).on_click(cx.listener(|this, _, window, cx| this.open_own(Own::Downloads, window, cx))))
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
            DownloadState::Done => format!("{} · {site}", bytes(*received)),
            DownloadState::Failed(why) => why.clone(),
        };
        let running = *state == DownloadState::Running;
        let done = *state == DownloadState::Done;
        let part = total.filter(|total| *total > 0).map(|total| (*received as f32 / total as f32).min(1.0));
        let (id, tab, file, folder, changed) = (*id, *tab, path.clone(), path.clone(), download.changed);
        // The page may have put the row under the pointer.
        let meant = move |this: &Shell| this.popped.elapsed() >= ONCE_IN && changed.elapsed() >= ONCE_IN;
        let hover = p.hover;
        div()
            .id(("download", n))
            .flex()
            .items_center()
            .gap(px(12.0))
            .min_h(px(54.0))
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .hover(move |s| s.bg(hover))
            .child(icon(if matches!(state, DownloadState::Failed(_)) { "circle-alert" } else { "file" }, 20.0, if done || running { p.muted } else { p.danger }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(div().truncate().child(name))
                    .when(running, |el| {
                        el.child(div().h(px(4.0)).rounded(px(2.0)).bg(p.pressed).child(div().h_full().w(relative(part.unwrap_or(0.08))).rounded(px(2.0)).bg(p.accent)))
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
            .when(done, |el| {
                el.child(small("d-show", "folder", "Show in folder", &p).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if meant(this) {
                        cx.reveal_path(&folder);
                    }
                })))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !meant(this) {
                    } else if only_shows(&file) {
                        cx.open_with_system(&file);
                    } else {
                        cx.reveal_path(&file);
                    }
                }))
            })
            .into_any_element()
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
            .child(switch(id.clone(), allow, &p).on_click(cx.listener(move |_, _, _, cx| {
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
                    .child(div().flex().flex_none().items_center().justify_center().size(px(36.0)).rounded(px(10.0)).bg(p.wash).child(icon(name, 18.0, p.accent)))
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
            .child(small("f-case", "case-sensitive", "Match case", &p).size(px(28.0)).when(case, |el| el.bg(p.wash)).on_click(cx.listener(|this, _, _, cx| {
                if let Some(find) = &mut this.find {
                    find.match_case = !find.match_case;
                }
                this.find_next(true, false, cx);
            })))
            .child(small("f-close", "x", "Close", &p).size(px(28.0)).on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))));
        Some(deferred(div().absolute().top(px(10.0)).left(px(10.0)).right(px(20.0)).flex().justify_end().child(bar)).with_priority(1).into_any_element())
    }
}

pub fn switch(id: impl Into<ElementId>, on: bool, p: &Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(36.0))
        .h(px(20.0))
        .p(px(2.0))
        .rounded(px(10.0))
        .bg(if on { p.accent } else { p.faint.opacity(0.55) })
        .when(on, |el| el.justify_end())
        .child(div().size(px(16.0)).rounded(px(8.0)).bg(if on { p.on_accent } else { white() }))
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
