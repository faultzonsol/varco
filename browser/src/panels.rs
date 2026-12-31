//! What opens over the page: the downloads, what a site is and may do, its questions, the search in the
//! page, and the dialogs.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_view::{DownloadProgress, Failure, name_end};
use varco_view::api::{Command, DownloadState, PermissionKind};

use crate::shell::{Own, Panel, Shell};
use crate::store::{Download, ONCE_IN, store};
use crate::theme::size;
use crate::ui::{Reach as _, button, bytes, face_row, foot, foot_action, heading, icon, left, menu_row, panel, plain, quiet, rule, setting, site_icon, small, switch, tool_on};
use crate::address;

/// How wide the cards under the bar are.
pub const CARD: f32 = 320.0;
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
    pub fn render_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.panel?;
        let field = self.field.get();
        let under = |x: Pixels| point(x, field.bottom() + px(6.0));
        // The tool may be one that this panel brings: it is not in the bar yet, and goes before the menu.
        let last = self.places.menu.get().left() - px(2.0);
        let volume = if self.places.volume.get().size.width > px(0.0) { self.places.volume.get().right() } else { last };
        let middle = |wide: f32| under(field.center().x - px(wide * 0.5));
        let whole = crate::frame::place(window);
        let room = whole.bottom() - field.bottom() - px(24.0);
        let (at, content) = match open {
            Panel::Downloads => (under(last - px(360.0)), self.render_downloads(cx)),
            Panel::Site => (middle(CARD), self.render_site(cx)),
            Panel::Volume => (under(volume - px(CARD)), self.render_volume(room, cx)),
            Panel::Trail => (under(self.places.back.get().left()), self.render_trail(cx)),
            Panel::Bookmark => (under(field.right() - px(CARD)), self.render_bookmark_card(window, cx)?),
            Panel::Folder { n, at } => (at, self.render_folder(n, cx)?),
            Panel::Tabs => {
                let wide = (whole.size.width - px(32.0)).min(px(600.0));
                (point(whole.center().x - wide * 0.5, whole.top() + px(64.0).min(whole.size.height * 0.1)), self.render_tabs(wide, window, cx))
            }
            Panel::Keys | Panel::Clear | Panel::Edit(_) => {
                let dialog = match open {
                    Panel::Keys => self.render_keys(window, cx),
                    Panel::Clear => self.render_clear(cx),
                    Panel::Edit(edit) => self.render_edit(edit, window, cx),
                    _ => return None,
                };
                let dialog = self.keyed(crate::frame::round(dialog, crate::frame::corners(window)), cx);
                // A press on the plate stays in it: this is one beside it.
                let dialog = dialog.on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    this.close_panel(window, cx);
                }));
                return Some(deferred(dialog).with_priority(2).into_any_element());
            }
        };
        // In a window as low as it can be, what does not fit is scrolled to.
        let content = self.keyed(content, cx).max_h(whole.size.height - px(16.0)).overflow_y_scroll();
        let out = div()
            .id("panel-out")
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                window.prevent_default();
                this.close_panel(window, cx);
            }));
        let placed = anchored().position(at).snap_to_window_with_margin(px(8.0)).child(content);
        Some(deferred(div().absolute().inset_0().child(out).child(placed)).with_priority(2).into_any_element())
    }

    /// The arrows and the Tab key go through what `el` has in it.
    fn keyed(&self, el: Div, cx: &mut Context<Self>) -> Stateful<Div> {
        el.id("panel").track_focus(&self.panel_focus).tab_index(0).tab_stop(false).tab_group().on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            match event.keystroke.key.as_str() {
                "down" => this.step_panel(true, window, cx),
                "up" => this.step_panel(false, window, cx),
                _ => return,
            }
            cx.stop_propagation();
        }))
    }

    /// A row of a panel: closes it, then does what it says.
    pub fn item(&self, id: &'static str, name: &str, label: impl Into<SharedString>, key: &str, cx: &mut Context<Self>, act: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static) -> Stateful<Div> {
        menu_row(id, Some(name), label, key, &self.palette).on_click(cx.listener(move |this, _, window, cx| {
            this.close_panel(window, cx);
            act(this, window, cx);
            cx.notify();
        }))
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
        panel(&p).w(px(CARD)).p(px(5.0)).child(heading("Earlier in this tab", &p).px(px(10.0)).py(px(6.0))).children(rows)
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

    fn render_downloads(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let rows: Vec<AnyElement> = {
            let seen: Vec<usize> = store(cx).read(cx).downloads_in(self.private).take(5).collect();
            seen.into_iter().map(|n| self.render_download(n, cx)).collect()
        };
        let empty = rows.is_empty();
        panel(&p)
            .w(px(360.0))
            .p(px(5.0))
            .when(empty, |el| el.child(div().px(px(10.0)).py(px(12.0)).text_color(p.muted).child("Files you download will appear here")))
            .children(rows)
            .child(rule(&p))
            .child(self.item("d-folder", "folder-open", "Open the folder", "", cx, |_, _, cx| {
                let dir = store(cx).read(cx).downloads_dir();
                cx.open_with_system(&dir);
            }))
            .child(self.item("d-all", "download", "All downloads", "Ctrl+J", cx, |this, window, cx| this.open_own(Own::Downloads, window, cx)))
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
            .gap(px(10.0))
            .min_h(px(44.0))
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(size::RADIUS))
            .hover(move |s| s.bg(hover))
            .child(icon(if failed { "circle-alert" } else { kind }, 16.0, if failed { p.warning } else { p.muted }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(name))
                    .when(running, |el| {
                        el.child(div().my(px(3.0)).h(px(4.0)).rounded_full().bg(p.selected).child(div().h_full().w(relative(part.unwrap_or(0.08))).rounded_full().bg(p.accent)))
                    })
                    .child(div().truncate().text_size(px(size::SMALL)).line_height(px(16.0)).text_color(p.muted).child(words)),
            )
            .when(running, |el| {
                el.child(small("d-stop", "x", "Cancel", &p).on_click(cx.listener(move |_, _, _, cx| {
                    // The engine says nothing more of it.
                    let _ = varco_view::send(Command::DownloadCancel { tab, id }, cx);
                    let state = DownloadState::Failed("Canceled".into());
                    crate::store::store(cx).update(cx, |store, cx| store.progress(DownloadProgress { id, received: 0, total: None, state }, cx));
                })))
            })
            .when(failed, |el| el.child(small("d-again", "refresh-cw", "Download again", &p).on_click(cx.listener(move |this, _, window, cx| this.download_again(n, &again, window, cx)))))
            .when(done, |el| {
                el.child(quiet(small("d-show", "folder-open", "Show in folder", &p), "download", &p).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if meant(this) && this.still_there(&folder, cx) {
                        cx.reveal_path(&folder);
                    }
                })))
            })
            .when(!running, |el| {
                el.child(quiet(small("d-forget", "x", "Remove from the list", &p), "download", &p).on_click(cx.listener(move |_, _, _, cx| {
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

    /// What was just done, at the foot of the page, and what it offers.
    pub fn render_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (text, offer) = self.told()?;
        let act = offer.map(|(label, act)| {
            foot_action("notice-act", label, &self.palette).on_click(cx.listener(move |this, _, window, cx| {
                this.told_enough(cx);
                act(this, window, cx);
            }))
        });
        Some(deferred(foot(text, act, &self.palette)).with_priority(1))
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
            .w(px(CARD))
            .p(px(16.0))
            .gap(px(12.0))
            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(name_end(&host, 38)))
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(div().pt(px(1.0)).child(icon(name, 16.0, color)))
                    .child(div().flex_1().min_w_0().child(title).child(div().text_size(px(size::SMALL)).line_height(px(16.0)).text_color(p.muted).child(words))),
            )
            .when(!answers.is_empty(), |el| {
                let rows: Vec<_> = answers.into_iter().map(|(kind, allow)| self.render_answer(origin.clone(), kind, allow, cx)).collect();
                el.child(rule(&p).mx(px(0.0)).my(px(0.0))).child(div().my(px(-6.0)).children(rows))
            })
    }

    /// A site's permission, with its switch and the way to forget it: the site asks again.
    pub fn render_answer(&self, origin: String, kind: String, allow: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let (name, _) = permission_words(&kind);
        let id = SharedString::from(format!("{origin}-{kind}"));
        let forget = small(SharedString::from(format!("{id}-forget")), "x", "Ask again", &p).on_click(cx.listener({
            let (origin, kind) = (origin.clone(), kind.clone());
            move |_, _, _, cx| store(cx).update(cx, |store, cx| {
                store.permit(&origin, &kind, None);
                cx.notify();
            })
        }));
        let allowed = switch(id, kind.clone(), allow, &p).on_click(cx.listener({
            let kind = kind.clone();
            move |_, _, _, cx| store(cx).update(cx, |store, cx| {
                store.permit(&origin, &kind, Some(!allow));
                cx.notify();
            })
        }));
        setting(name, kind, "", div().flex().items_center().gap(px(10.0)).child(forget).child(allowed), &p)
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
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(div().pt(px(1.0)).child(icon(name, 16.0, p.muted)))
                    .child(div().flex_1().min_w_0().child(div().font_weight(FontWeight::SEMIBOLD).child(host)).child(format!("wants to {words}"))),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(size::GAP))
                    .child(plain("no", "Block", &p).on_click(cx.listener(|this, _, _, cx| this.answer_permission(false, true, cx))))
                    .when(only_now, |el| el.child(button("once", "Allow this time", false, &p).on_click(cx.listener(|this, _, _, cx| this.answer_permission(true, false, cx)))))
                    .child(button("yes", "Allow", true, &p).on_click(cx.listener(|this, _, _, cx| this.answer_permission(true, true, cx)))),
            );
        Some(self.hang(card))
    }

    /// `card`, 380 wide, under the address, over the lower edge of the bar: no page can draw there, so
    /// one knows that it is the browser who asks.
    fn hang(&self, card: impl IntoElement) -> AnyElement {
        let field = self.field.get();
        let at = point(field.center().x - px(190.0), field.bottom() + px(2.0));
        deferred(anchored().position(at).snap_to_window_with_margin(px(8.0)).child(card)).with_priority(1).into_any_element()
    }

    /// What the page or its server asks: `confirm`, a name and a password.
    pub fn render_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = self.page()?.update(cx, |page, cx| page.sheet(window, cx))?;
        Some(self.hang(sheet))
    }

    /// The search in the page, over its upper right corner.
    pub fn render_find(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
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
            .h(px(40.0))
            .pl(px(2.0))
            .pr(px(7.0))
            .max_w_full()
            .child(div().w(px(200.0)).min_w_0().child(Input::new(&self.find_text).appearance(false).text_size(px(size::TEXT))))
            .child(div().flex_none().min_w(px(52.0)).text_right().pr(px(6.0)).text_size(px(size::SMALL)).text_color(if none { p.danger } else { p.muted }).child(count))
            .child(small("f-prev", "chevron-up", "Previous  Shift+F3", &p).on_click(cx.listener(|this, _, _, cx| this.find_next(false, true, cx))))
            .child(small("f-next", "chevron-down", "Next  F3", &p).on_click(cx.listener(|this, _, _, cx| this.find_next(true, true, cx))))
            .child(tool_on("f-case", "case-sensitive", "Match case", case, &p).size(px(24.0)).on_click(cx.listener(|this, _, _, cx| {
                if let Some(find) = &mut this.find {
                    find.match_case = !find.match_case;
                }
                this.find_next(true, false, cx);
            })))
            .child(small("f-close", "x", "Close  Esc", &p).on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))));
        Some(deferred(div().absolute().top(px(8.0)).left(px(8.0)).right(px(8.0)).flex().justify_end().child(bar)).with_priority(1).into_any_element())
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
