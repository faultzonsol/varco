use super::{Ask, Kind, Mail, Mark, Opened, Page, TITLE, Undo};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_mail_core::{Header, Message, Person, Role, text::allowed};
use varco_ui::{
    controls::{Tone, banner, button, danger, dialog, empty, foot, foot_action, heading, icon, key, opener, plain, reachable, side, side_over, side_row, small, spinner, tip, tool, tool_on},
    menu,
    theme::{self, Palette, size},
    time, titlebar,
};

/// A message in the list, with the space after it.
const ROW: f32 = 58.;
/// Under this the folders are over the list, and under the other the list and the message take turns.
const FOLDED: f32 = 960.;
const SINGLE: f32 = 640.;

pub fn size_label(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", bytes / 1024),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}

fn glyph(role: Role) -> &'static str {
    match role {
        Role::Inbox => "inbox",
        Role::Drafts => "file-pen",
        Role::Sent => "send",
        Role::Archive | Role::All => "archive",
        Role::Junk => "shield-x",
        Role::Trash => "trash",
        Role::Other => "folder",
    }
}

/// What an attachment is, by its kind and its name.
pub fn file_glyph(kind: &str, name: &str) -> &'static str {
    let ending = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    match (kind.split('/').next().unwrap_or_default(), ending.as_str()) {
        ("image", _) => "image",
        ("audio", _) => "music",
        ("video", _) => "film",
        (_, "pdf" | "epub") => "book-open",
        (_, "zip" | "gz" | "xz" | "zst" | "7z" | "rar" | "tar") => "file-archive",
        (_, "csv" | "xls" | "xlsx" | "ods") => "table",
        ("text", _) | (_, "txt" | "md" | "doc" | "docx" | "odt") => "file-text",
        _ => "file",
    }
}

fn names(people: &[Person], own: &str) -> String {
    people.iter().map(|p| if p.address.eq_ignore_ascii_case(own) { "me" } else { p.label() }).collect::<Vec<_>>().join(", ")
}

impl Mail {
    fn folder_name(&self) -> String {
        self.folders.iter().find(|f| f.path == self.folder).map_or_else(|| "Inbox".into(), |f| f.name.clone())
    }

    fn folder_rows(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut own = false;
        for (i, folder) in self.folders.iter().enumerate() {
            // By its name: the list may change between a press and its release.
            let name = SharedString::from(format!("folder-{}", folder.path));
            if folder.role == Role::Other && !own {
                own = true;
                if i > 0 {
                    rows.push(heading("Folders", p).px(px(10.)).pt(px(14.)).pb(px(5.)).into_any_element());
                }
            }
            let path = folder.path.clone();
            rows.push(
                side_row(name, glyph(folder.role), folder.name.clone(), folder.path == self.folder, p).pl(px(10. + 14. * folder.depth.min(3) as f32))
                    .when(folder.unread > 0, |el| el.child(div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(folder.unread.to_string())))
                    .on_click(cx.listener(move |this, _, window, cx| this.enter(path.clone(), window, cx)))
                    .into_any_element(),
            );
        }
        rows
    }

    fn sidebar(&self, window: &Window, p: &Palette, cx: &Context<Self>) -> Div {
        let settings = self.account.as_ref().map(|a| a.settings().clone());
        let who = settings.map(|s| Person { name: s.name, address: s.address }).unwrap_or_default();
        let shown = if self.vault.accounts.len() > 1 { who.address.clone() } else { who.label().to_owned() };
        let view = cx.entity();
        side(p)
            .child(side_row("write", "pencil", "New message", false, p).role(gpui_kit::Role::Button).font_weight(FontWeight::MEDIUM).mb(px(10.)).tooltip(tip("New message  Ctrl+N"))
                .on_click(cx.listener(|this, _, window, cx| this.write(Kind::New, window, cx))))
            .child(div().id("folders").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(1.)).children(self.folder_rows(p, cx)))
            .child(div().flex().flex_none().items_center().pl(px(10.)).gap(px(4.))
                .child(div().flex_1().min_w_0().truncate().child(shown))
                .child(menu::opens(opener("account", "ellipsis", "Accounts and settings", menu::opened("account", window, cx), p), move |_, cx| view.update(cx, |this, cx| this.account_menu(cx)))))
    }

    /// A line of a menu, for something this window does.
    fn line(&self, glyph: &'static str, label: impl Into<SharedString>, key: &'static str, cx: &Context<Self>, act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Option<menu::Row> {
        let view = cx.weak_entity();
        Some(menu::row(glyph, label, key, move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                act(this, window, cx);
                cx.notify();
            });
        }))
    }

    fn account_menu(&self, cx: &Context<Self>) -> Vec<Option<menu::Row>> {
        let current = self.address();
        let mut rows = vec![self.line("rotate-cw", "Look for new mail", "Ctrl+R", cx, |this, _, cx| this.refresh(cx)), None];
        if self.vault.accounts.len() > 1 {
            rows.extend(self.vault.accounts.iter().map(|account| {
                let (open, address) = (account.address == current, account.address.clone());
                self.line("", account.address.clone(), "", cx, move |this, window, cx| {
                    if !open {
                        let address = address.clone();
                        this.keep(move |vault| vault.choose(&address), cx);
                        this.open_current(window, cx);
                    }
                }).map(|row| row.checked(open))
            }));
            rows.push(None);
        }
        rows.extend([
            self.line("", "Notify me of new mail", "", cx, |this, _, cx| {
                let silent = !this.vault.silent;
                this.keep(move |vault| vault.silent = silent, cx);
            }).map(|row| row.checked(!self.vault.silent)),
            self.line("settings", "Account settings", "", cx, |this, window, cx| {
                let settings = this.account.as_ref().map(|a| a.settings().clone());
                this.open_setup(settings, window, cx);
            }),
            self.line("plus", "Add an account", "", cx, |this, window, cx| this.open_setup(None, window, cx)),
            self.line("keyboard", "Keyboard shortcuts", "?", cx, |this, _, _| this.help = true),
            None,
            self.line("log-out", "Sign out…", "", cx, |this, _, _| this.question = Some(Ask::SignOut)),
        ]);
        rows
    }

    /// What can be done with the chosen messages. `bar`: what the bar shows is left out.
    fn message_menu(&self, bar: bool, window: &Window, cx: &Context<Self>) -> Vec<Option<menu::Row>> {
        let chosen = self.chosen();
        let unread = chosen.iter().all(|r| !r.seen);
        let starred = chosen.iter().all(|r| r.starred);
        let role = self.role();
        let at = window.mouse_position();
        let mut rows = Vec::new();
        if chosen.len() == 1 && self.opened.as_ref().is_some_and(|o| o.message.is_some()) {
            rows.extend([
                self.line("reply", "Reply", "R", cx, |this, window, cx| this.write(Kind::Reply, window, cx)),
                self.line("reply-all", "Reply to all", "A", cx, |this, window, cx| this.write(Kind::ReplyAll, window, cx)),
                self.line("forward", "Forward", "F", cx, |this, window, cx| this.write(Kind::Forward, window, cx)),
                None,
            ]);
        }
        rows.extend([
            if unread { self.line("mail-open", "Mark as read", "U", cx, |this, _, cx| this.mark(Mark::Seen, cx)) } else { self.line("mail", "Mark as unread", "U", cx, |this, _, cx| this.mark(Mark::Seen, cx)) },
            self.line(if starred { "star-filled" } else { "star" }, if starred { "Remove the star" } else { "Star" }, "S", cx, |this, _, cx| this.mark(Mark::Starred, cx)),
            None,
            self.line("folder-input", "Move to…", "M", cx, move |this, window, cx| this.move_menu(at, window, cx)),
            if role == Role::Junk { self.line("inbox", "Not junk", "", cx, |this, _, cx| this.junk(cx)) } else { self.line("shield-x", "Move to junk", "", cx, |this, _, cx| this.junk(cx)) },
        ]);
        if !bar {
            if !matches!(role, Role::Archive | Role::All | Role::Drafts) {
                rows.push(self.line("archive", "Archive", "E", cx, |this, _, cx| this.archive(cx)));
            }
            rows.push(if role == Role::Trash {
                self.line("trash", "Delete for good…", "Delete", cx, |this, _, cx| this.delete(cx)).map(menu::Row::danger)
            } else {
                self.line("trash", "Move to the trash", "Delete", cx, |this, _, cx| this.delete(cx))
            });
        }
        rows
    }

    /// The folders the chosen messages can go to.
    pub fn move_menu(&self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        let rows = self.folders.iter().filter(|f| f.path != self.folder && f.role != Role::Drafts).map(|folder| {
            let path = folder.path.clone();
            self.line(glyph(folder.role), folder.name.clone(), "", cx, move |this, _, cx| this.move_to(path.clone(), "Moved.", cx))
        }).collect();
        menu::show(rows, at, window, cx);
    }

    /// The addresses of a message, to copy or to write to.
    fn people_menu(&self, cx: &Context<Self>) -> Vec<Option<menu::Row>> {
        let Some(message) = self.opened.as_ref().and_then(|o| o.message.as_ref()) else { return Vec::new() };
        let copy = |glyph: &'static str, person: &Person| {
            let address = person.address.clone();
            self.line(glyph, person.address.clone(), "", cx, move |this, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                this.say("Address copied.", cx);
            })
        };
        let from = message.from.clone();
        let mut rows = vec![
            copy("copy", &from),
            self.line("pencil", format!("Write to {}", from.label()), "", cx, move |this, window, cx| {
                this.open_compose(Kind::New, crate::Start { to: from.to_string(), ..Default::default() }, None, window, cx);
            }),
        ];
        let others: Vec<_> = message.to.iter().chain(&message.cc).take(20).map(|person| copy("user", person)).collect();
        if !others.is_empty() {
            rows.push(None);
            rows.extend(others);
        }
        rows
    }

    fn row(&self, header: &Header, keyboard: bool, p: Palette, cx: &Context<Self>) -> Div {
        let id = header.id;
        let chosen = self.selected.contains(&id);
        // In the folders of one's own messages the other side is who had it.
        let outgoing = matches!(self.role(), Role::Sent | Role::Drafts);
        let who = if outgoing {
            if header.to.is_empty() { "No recipient yet".to_owned() } else { format!("To {}", names(&header.to, &self.address())) }
        } else if header.from.address.is_empty() {
            "Unknown sender".into()
        } else {
            header.from.label().to_owned()
        };
        let new = !header.seen;
        let mark = |name: &'static str| icon(name, 13., p.muted);
        let here = self.over == Some(id) || chosen && keyboard && self.selected.len() == 1;
        let weight = |el: Div, rest| el.font_weight(if new { FontWeight::SEMIBOLD } else { rest });
        let star = (header.starred || here).then(|| {
            div().id(("star", id.uid as usize)).flex_none().p(px(2.)).m(px(-2.)).rounded(px(4.)).hover(move |s| s.bg(p.selected))
                .tooltip(tip(if header.starred { "Remove the star  S" } else { "Star  S" }))
                .child(if header.starred { icon("star-filled", 13., p.warning) } else { icon("star", 13., p.muted) })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.star(id, cx);
                }))
        });
        let line = div().id(("message", id.uid as usize)).relative().w_full().h_full().flex().flex_col().justify_center().pl(px(16.)).pr(px(12.)).rounded(px(size::RADIUS)).line_height(px(18.))
            .map(|el| if chosen { el.bg(p.selected) } else { el.hover(move |s| s.bg(p.hover)) })
            .when(new, |el| el.child(div().absolute().left(px(5.)).top(px(17.)).size(px(6.)).rounded_full().bg(p.accent)))
            .child(div().flex().items_center().gap(px(6.))
                .child(weight(div(), FontWeight::MEDIUM).flex_1().min_w_0().truncate().child(who))
                .when(header.answered, |el| el.child(mark("reply")))
                .when(header.attachments, |el| el.child(mark("paperclip")))
                .children(star)
                .child(div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(time::short(header.date))))
            .child(div().flex().gap(px(6.))
                .child(weight(div(), FontWeight::NORMAL).flex_initial().min_w_0().truncate().child(if header.subject.is_empty() { "No subject".to_owned() } else { header.subject.clone() }))
                .child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(header.preview.clone())))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over { this.over = Some(id) } else if this.over == Some(id) { this.over = None } else { return }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.focus.focus(window, cx);
                if !this.selected.contains(&id) {
                    if this.single { this.selected = vec![id] } else { this.open(id, cx) }
                }
                menu::show(this.message_menu(false, window, cx), event.position, window, cx);
                cx.notify();
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                let m = event.modifiers();
                if m.control || m.platform {
                    match this.selected.iter().position(|s| *s == id) {
                        Some(i) => drop(this.selected.remove(i)),
                        None => this.selected.push(id),
                    }
                } else if m.shift && let Some(from) = this.selected.first().and_then(|s| this.rows.iter().position(|r| r.id == *s)) {
                    let to = this.rows.iter().position(|r| r.id == id).unwrap_or(from);
                    let first = this.selected[0];
                    this.selected = this.rows[from.min(to)..=from.max(to)].iter().map(|r| r.id).collect();
                    this.selected.retain(|s| *s != first);
                    this.selected.insert(0, first);
                } else {
                    this.open(id, cx);
                }
                cx.notify();
            }));
        div().w_full().h(px(ROW)).px(px(6.)).pb(px(1.)).child(line)
    }

    pub fn close_buttons(&self, window: &Window, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let view = cx.entity();
        titlebar::captions(window, p, move |_, window, cx| {
            if view.update(cx, |this, cx| this.may_close(cx)) {
                window.remove_window();
            }
        })
    }

    /// How the list is narrowed, and the title that says so.
    fn list_bar(&self, folded: bool, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let bar = titlebar::bar("list-bar", window, cx)
            .when(!folded, |el| el.pl(px(14.)))
            .when(titlebar::scrolled(&self.list.0.borrow().base_handle), |el| el.border_color(p.line))
            .when(folded, |el| el.child(tool_on("folders-open", "panel-left", "Folders", self.drawer, p).on_click(cx.listener(|this, _, _, cx| {
                this.drawer = !this.drawer;
                cx.notify();
            }))));
        if self.single && self.selected.len() > 1 {
            return bar.child(titlebar::title(format!("{} selected", self.selected.len()), window, p)).child(div().flex_1()).children(self.tools(window, p, cx)).children(self.close_buttons(window, p, cx));
        }
        let filter = if self.find.unread { Some("Unread") } else if self.find.starred { Some("Starred") } else { None };
        let bar = if self.searching {
            bar.child(titlebar::search(&self.search, "", window, cx, p, cx.listener(|this, _, window, cx| this.close_search(window, cx))))
        } else {
            let name = self.folder_name();
            bar.child(titlebar::title(filter.map_or(name.clone(), |f| format!("{name} · {f}")), window, p))
                .when(filter.is_some(), |el| el.child(small("all", "x", "Show all", p).on_click(cx.listener(|this, _, _, cx| this.narrow(false, false, cx)))))
                .when(self.loading, |el| el.child(spinner("reading", 14., p.muted)))
                .child(div().flex_1())
                .child(tool("search", "search", "Search  Ctrl+F", true, p).on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))))
        };
        let view = cx.entity();
        let open = menu::opened("filter", window, cx);
        bar.child(menu::opens(opener("filter", "funnel", "Show only some", open, p).when(filter.is_some() && !open, |el| el.bg(p.selected)), move |_, cx| view.update(cx, |this, cx| {
            let one = |label: &'static str, unread: bool, starred: bool| {
                this.line("", label, "", cx, move |this, _, cx| this.narrow(unread, starred, cx)).map(|row| row.checked((this.find.unread, this.find.starred) == (unread, starred)))
            };
            vec![one("All", false, false), one("Unread", true, false), one("Starred", false, true)]
        })))
            .when(folded, |el| el.child(tool("write-small", "pencil", "New message  Ctrl+N", true, p).on_click(cx.listener(|this, _, window, cx| this.write(Kind::New, window, cx)))))
            .when(self.single, |el| el.children(self.close_buttons(window, p, cx)))
    }

    fn list_view(&self, folded: bool, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let count = self.rows.len();
        let palette = *p;
        let rows = uniform_list("messages", count + usize::from(self.more), cx.processor(move |this, range: std::ops::Range<usize>, window: &mut Window, cx| {
            if range.end + 6 > this.rows.len() && this.more && !this.loading {
                cx.defer_in_view(|this, cx| this.read_more(cx));
            }
            let keyboard = window.last_input_was_keyboard() && this.focus.is_focused(window);
            range.map(|i| match this.rows.get(i) {
                Some(header) => this.row(header, keyboard, palette, cx).into_any_element(),
                None => div().w_full().h(px(ROW)).flex().items_center().justify_center().child(spinner("more", 16., palette.muted)).into_any_element(),
            }).collect()
        })).track_scroll(&self.list).size_full();
        let (title, note) = if !self.find.words.trim().is_empty() {
            ("Nothing found", "No message here has these words.")
        } else if self.find.unread {
            ("Everything is read", "")
        } else if self.find.starred {
            ("No stars here", "Press S on a message to keep it at hand.")
        } else {
            ("Nothing here", "")
        };
        div().relative().flex_none().h_full().flex().flex_col()
            .map(|el| if self.single { el.w_full() } else { el.w(px(if folded { 320. } else { 340. })).border_r_1().border_color(p.line) })
            .child(self.list_bar(folded, window, p, cx))
            .when(self.single, |el| el.children(self.banner_view(p, cx)))
            .child(div().flex_1().min_h_0().map(|el| if count > 0 {
                el.child(rows)
            } else if self.loading {
                el
            } else if self.unreachable {
                let why = self.notice.as_ref().filter(|n| n.error).map(|n| n.text.clone()).unwrap_or_default();
                let sign_in = why.starts_with("Sign-in failed");
                el.child(empty("circle-alert", "The messages could not be read", why, p).child(div().pt(px(12.)).child(if sign_in {
                    button("password", "Check the password", false, p).on_click(cx.listener(|this, _, window, cx| this.check_password(window, cx)))
                } else {
                    button("again", "Try again", false, p).on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
                })))
            } else {
                el.child(empty(glyph(self.role()), title, note, p))
            }))
    }

    /// What is done most with the chosen messages. The rest is in `…`.
    fn tools(&self, window: &Window, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let role = self.role();
        let view = cx.entity();
        let mut tools = Vec::new();
        if self.selected.len() == 1 {
            let ready = self.opened.as_ref().is_some_and(|o| o.message.is_some());
            tools.push(tool("reply", "reply", "Reply  R", ready, p).on_click(cx.listener(|this, _, window, cx| this.write(Kind::Reply, window, cx))).into_any_element());
        }
        if !matches!(role, Role::Archive | Role::All | Role::Drafts) {
            tools.push(tool("archive", "archive", "Archive  E", true, p).on_click(cx.listener(|this, _, _, cx| this.archive(cx))).into_any_element());
        }
        tools.push(tool("delete", "trash", if role == Role::Trash { "Delete for good  Delete" } else { "Move to the trash  Delete" }, true, p).on_click(cx.listener(|this, _, _, cx| this.delete(cx))).into_any_element());
        tools.push(menu::opens(opener("more", "ellipsis", "More", menu::opened("more", window, cx), p), move |window, cx| view.update(cx, |this, cx| this.message_menu(true, window, cx))).into_any_element());
        tools
    }

    fn message_view(&self, opened: &Opened, message: &Message, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let own = self.address();
        let view = cx.weak_entity();
        let style = TextViewStyle::default().paragraph_gap(rems(0.75));
        let text = move |id: &'static str, source: &str| {
            let view = view.clone();
            TextView::markdown((id, opened.header.id.uid as usize), source.to_owned()).style(style.clone()).selectable(true).on_link_click(move |url, _, window, cx| {
                if url.to_lowercase().starts_with("mailto:") {
                    let to = url[7..].split('?').next().unwrap_or_default().to_owned();
                    let _ = view.update(cx, |this, cx| this.open_compose(Kind::New, crate::Start { to, ..Default::default() }, None, window, cx));
                } else if allowed(url) {
                    cx.open_url(url);
                }
            })
        };
        let silent = message.text.body.is_empty();
        let mut to = names(&message.to, &own);
        if !message.cc.is_empty() {
            to += &format!(", cc {}", names(&message.cc, &own));
        }
        let people = cx.entity();
        let hover = p.hover;
        let answer = |id: &'static str, glyph: &'static str, label: &'static str, key: &'static str, kind: Kind| {
            let over = p.hover;
            reachable(div().id(id), p).role(gpui_kit::Role::Button).aria_label(label).flex().flex_none().items_center().gap(px(8.)).h(px(size::CONTROL)).px(px(10.)).rounded(px(size::RADIUS)).text_color(p.muted).font_weight(FontWeight::MEDIUM)
                .hover(move |s| s.bg(over)).tooltip(tip(key)).child(icon(glyph, 16., p.muted)).child(label)
                .on_click(cx.listener(move |this, _, window, cx| this.write(kind, window, cx)))
        };
        div().id("reader").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.body).child(
            div().max_w(px(776.)).px(px(28.)).pt(px(12.)).pb(px(32.)).flex().flex_col()
                .child(div().text_size(px(size::PAGE)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).child(if message.subject.is_empty() { "No subject".to_owned() } else { message.subject.clone() }))
                .child(div().flex().items_center().gap(px(12.)).pt(px(5.)).line_height(px(18.))
                    .child(div().flex().flex_1().min_w_0().child(
                        menu::opens(reachable(div().id("people"), p), move |_, cx| people.update(cx, |this, cx| this.people_menu(cx)))
                            .role(gpui_kit::Role::Button).aria_label("Addresses").flex().min_w_0().items_baseline().gap(px(8.)).h(px(28.)).items_center().px(px(6.)).mx(px(-6.)).rounded(px(size::RADIUS)).hover(move |s| s.bg(hover))
                            .tooltip(tip(message.from.address.clone()))
                            .child(div().flex_initial().min_w(px(40.)).truncate().font_weight(FontWeight::MEDIUM).child(message.from.label().to_owned()))
                            .when(!to.is_empty(), |el| el.child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(format!("to {to}"))))))
                    .child(div().id("date").flex_none().text_size(px(size::SMALL)).text_color(p.muted).tooltip(tip(time::full(message.date))).child(time::long(message.date))))
                .child(div().pt(px(12.)).text_size(px(14.)).line_height(px(22.)).map(|el| if silent {
                    el.text_color(p.muted).child("This message has no text.")
                } else {
                    el.child(text("body", &message.text.body))
                }))
                .when(!message.attachments.is_empty(), |el| el.child(self.files(message, p, cx)))
                .child(div().flex().flex_wrap().items_center().gap_x(px(4.)).mt(px(18.)).pt(px(14.)).border_t_1().border_color(p.line).child(
                    div().flex().flex_1().ml(px(-10.)).gap(px(4.))
                        .child(answer("answer", "reply", "Reply", "Reply  R", Kind::Reply))
                        .child(answer("answer-all", "reply-all", "Reply to all", "Reply to all  A", Kind::ReplyAll))
                        .child(answer("pass-on", "forward", "Forward", "Forward  F", Kind::Forward)))
                    .when(message.text.quoted.is_some(), |el| el.child(plain("earlier", if opened.quoted { "Hide earlier messages" } else { "Show earlier messages" }, p).text_color(p.muted).mr(px(-12.)).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(opened) = &mut this.opened {
                            opened.quoted = !opened.quoted;
                            cx.notify();
                        }
                    })))))
                .children(message.text.quoted.as_ref().filter(|_| opened.quoted).map(|quoted| {
                    div().pt(px(16.)).text_size(px(14.)).line_height(px(22.)).text_color(p.muted).child(text("quoted", quoted))
                })),
        )
    }

    /// A line for each. A click saves it in Downloads.
    fn files(&self, message: &Message, p: &Palette, cx: &Context<Self>) -> Div {
        div().flex().flex_col().pt(px(20.)).children(message.attachments.iter().enumerate().map(|(i, file)| {
            let (copy, other, below) = (file.clone(), file.clone(), file.clone());
            let hover = p.hover;
            let group = SharedString::from(format!("file-{i}"));
            reachable(div().id(("file", i)), p).group(group.clone()).role(gpui_kit::Role::Button).aria_label(format!("Save {}", file.name)).flex().items_center().gap(px(10.)).h(px(36.)).ml(px(-10.)).mr(px(-10.)).pl(px(10.)).pr(px(6.)).rounded(px(size::RADIUS)).hover(move |s| s.bg(hover))
                .child(icon(file_glyph(&file.kind, &file.name), 16., p.muted))
                .child(div().flex_initial().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(file.name.clone()))
                .child(div().flex_1().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(size_label(file.bytes.len())))
                .child(div().flex_1())
                .child(small(("file-as", i), "folder-input", "Save as…", p).opacity(0.).group_hover(group, |s| s.opacity(1.)).focus_visible(|s| s.opacity(1.)).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.save_file_as(other.clone(), window, cx);
                })))
                .child(small(("file-save", i), "download", "Save in Downloads", p).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.save_file(below.clone(), None, cx);
                })))
                .on_click(cx.listener(move |this, _, _, cx| this.save_file(copy.clone(), None, cx)))
        }))
    }

    /// What is at the right of the list: a message, or how many are chosen.
    fn reader(&self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Div {
        let chosen = self.selected.len();
        let several = chosen > 1;
        let scrolled = !several && self.opened.is_some() && titlebar::scrolled(&self.body);
        let bar = titlebar::bar("reader-bar", window, cx)
            .when(scrolled, |el| el.border_color(p.line))
            .when(self.single, |el| el.child(tool("back", "arrow-left", "Back to the list  Esc", true, p).on_click(cx.listener(|this, _, _, cx| {
                this.opened = None;
                cx.notify();
            }))))
            .when(several, |el| el.child(titlebar::title(format!("{chosen} selected"), window, p)))
            .when(several || self.opened.is_some(), |el| el.children(self.tools(window, p, cx)))
            .child(div().flex_1())
            .children(self.close_buttons(window, p, cx));
        let pane = div().flex_1().min_w_0().h_full().flex().flex_col().child(bar).children(self.banner_view(p, cx));
        if several {
            return pane.child(empty("mail", format!("{chosen} messages selected"), "The buttons above act on all of them.", p));
        }
        match &self.opened {
            Some(opened) => pane.map(|el| match &opened.message {
                Some(message) => el.child(self.message_view(opened, message, p, cx)),
                None => el.child(div().flex_1().flex().items_center().justify_center().child(spinner("message", 20., p.muted))),
            }),
            None => pane.child(empty("mail-open", "No message open", "Choose one from the list, or press ? for the shortcuts.", p)),
        }
    }

    /// What is wrong, in the pane it is about, until it is read.
    pub fn banner_view(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        // The empty list says it already.
        let notice = self.notice.as_ref().filter(|n| n.error && !(self.unreachable && self.rows.is_empty() && n.undo.is_none() && self.page == Page::Mail))?;
        let undo = match notice.undo {
            Some(Undo::Kept) => Some("Open it"),
            Some(Undo::Compose(_)) => Some("Bring back"),
            Some(_) => Some("Undo"),
            None => None,
        };
        Some(banner(Tone::Bad, notice.text.clone(), p).mx(px(8.)).mb(px(8.))
            .children(undo.map(|label| plain("undo", label, p).on_click(cx.listener(|this, _, window, cx| this.undo(window, cx)))))
            .when(notice.text.starts_with("Sign-in failed"), |el| el.child(plain("password", "Check the password", p).on_click(cx.listener(|this, _, window, cx| this.check_password(window, cx)))))
            .child(small("dismiss", "x", "Dismiss", p).on_click(cx.listener(|this, _, _, cx| {
                this.notice = None;
                cx.notify();
            }))))
    }

    /// What was just done, at the foot.
    fn foot_view(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let notice = self.notice.as_ref().filter(|n| !n.error)?;
        let mut actions = Vec::new();
        if let Some(undo) = &notice.undo {
            let label = if matches!(undo, Undo::Compose(_)) { "Bring back" } else { "Undo" };
            actions.push(foot_action("undo", label, p).tooltip(tip("Undo  Ctrl+Z")).on_click(cx.listener(|this, _, window, cx| this.undo(window, cx))));
        }
        if self.leaving.is_some() {
            actions.push(foot_action("now", "Send now", p).on_click(cx.listener(|this, _, _, cx| this.flush(cx))));
        }
        if let Some(path) = notice.file.clone() {
            let folder = path.clone();
            actions.push(foot_action("open-file", "Open", p).on_click(move |_, _, cx| cx.open_with_system(&path)));
            actions.push(foot_action("show-file", "Show in Files", p).on_click(move |_, _, cx| cx.reveal_path(&folder)));
        }
        Some(foot(notice.text.clone(), actions, p))
    }

    fn question_view(&self, question: &Ask, p: &Palette, cx: &Context<Self>) -> Div {
        let (title, detail, yes) = match question {
            Ask::Delete(ids) if ids.len() == 1 => ("Delete this message for good?".to_owned(), "It cannot be brought back.".to_owned(), "Delete"),
            Ask::Delete(ids) => (format!("Delete {} messages for good?", ids.len()), "They cannot be brought back.".into(), "Delete"),
            Ask::SignOut => (format!("Sign out of {}?", self.address()), "The account and its password are removed from this computer. Your mail stays on the server.".into(), "Sign out"),
        };
        dialog(title, detail, None, [
            button("no", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| {
                this.question = None;
                cx.notify();
            })),
            danger("yes", yes, p).on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
        ], p)
    }

    fn help_view(&self, p: &Palette, cx: &Context<Self>) -> Div {
        const KEYS: [(&str, &str); 15] = [
            ("Up  Down", "Read the message above or below"),
            ("N", "New message"),
            ("R", "Reply"),
            ("A", "Reply to all"),
            ("F", "Forward"),
            ("E", "Archive"),
            ("Delete", "Move to the trash"),
            ("S", "Star"),
            ("U", "Mark as read or unread"),
            ("M", "Move to a folder"),
            ("Ctrl+F", "Search"),
            ("Ctrl+Enter", "Send"),
            ("Ctrl+Z", "Undo"),
            ("Ctrl+Click", "Choose several messages"),
            ("Esc", "Close"),
        ];
        let rows = div().flex().flex_col().gap(px(8.)).children(KEYS.map(|(name, what)| div().flex().child(div().w(px(110.)).flex_none().child(key(name, p))).child(what)));
        dialog("Keyboard shortcuts", "", Some(rows.into_any_element()), [button("close-help", "Close", false, p).on_click(cx.listener(|this, _, _, cx| {
            this.help = false;
            cx.notify();
        }))], p)
    }
}

trait DeferInView {
    fn defer_in_view(&mut self, work: impl FnOnce(&mut Mail, &mut Context<Mail>) + 'static);
}

impl DeferInView for Context<'_, Mail> {
    fn defer_in_view(&mut self, work: impl FnOnce(&mut Mail, &mut Context<Mail>) + 'static) {
        let view = self.weak_entity();
        self.defer(move |cx| {
            let _ = view.update(cx, work);
        });
    }
}

impl Render for Mail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let title = if self.page == Page::Mail { format!("{} - {TITLE}", self.folder_name()) } else { TITLE.to_owned() };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title.clone();
        }
        let wide = titlebar::content_bounds(window).size.width;
        let folded = wide < px(FOLDED);
        self.single = wide < px(SINGLE);
        let content = match self.page {
            Page::Opening | Page::Setup => div().size_full().flex().flex_col()
                .child(titlebar::bar("bar", window, cx).child(div().flex_1()).children(self.close_buttons(window, &p, cx)))
                .children(self.banner_view(&p, cx))
                .child(match &self.setup {
                    Some(setup) if self.page == Page::Setup => self.setup_view(setup, &p, window, cx),
                    _ => div().flex_1().flex().items_center().justify_center().child(spinner("opening", 20., p.muted)).into_any_element(),
                }),
            Page::Mail => {
                let reading = self.opened.is_some() || self.compose.is_some();
                div().size_full().flex()
                    .when(!folded, |el| el.child(self.sidebar(window, &p, cx)))
                    .when(!self.single || !reading, |el| el.child(self.list_view(folded, &p, window, cx)))
                    .when(!self.single || reading, |el| el.child(match &self.compose {
                        Some(compose) => self.compose_view(compose, &p, window, cx),
                        None => self.reader(window, &p, cx).into_any_element(),
                    }))
            }
        };
        div()
            .id("mail")
            .relative()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .size_full()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(size::TEXT))
            .child(content)
            .when(folded && self.drawer && self.page == Page::Mail, |el| {
                let view = cx.weak_entity();
                el.child(side_over(self.sidebar(window, &p, cx), &p, move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.drawer = false;
                        cx.notify();
                    });
                }))
            })
            .children(self.foot_view(&p, cx))
            .children(self.question.as_ref().map(|q| self.question_view(q, &p, cx)))
            .when(self.help, |el| el.child(self.help_view(&p, cx)))
            .children(titlebar::frame(window, cx, &p))
    }
}
