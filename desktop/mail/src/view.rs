use super::{Ask, Kind, Mail, Mark, Menu, Notice, Opened, Page, TITLE, Undo};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_mail_core::{Header, Message, Person, Role, text::allowed};
use varco_ui::{
    controls::{button, danger, empty, field, icon, key, keys, menu_row, panel, reachable, rule, segmented, side, side_row, small, spinner, tip, tool},
    theme::{self, Palette, size},
    time, titlebar,
};

const ROW: f32 = 82.;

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

/// The first letter on a color that is always the same for an address.
fn face(person: &Person, size: f32) -> Div {
    let color = [0x365bd4, 0x087d78, 0x7543c0, 0xb64969, 0xb05d22, 0x3d7a34][person.address.to_lowercase().bytes().fold(7usize, |n, b| n.wrapping_mul(31).wrapping_add(b as usize)) % 6];
    let letter = person.label().chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase().to_string();
    div().flex().flex_none().items_center().justify_center().size(px(size)).rounded_full().bg(rgb(color)).text_color(white()).font_weight(FontWeight::SEMIBOLD).text_size(px(size * 0.42)).child(letter)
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
                    rows.push(div().h(px(14.)).flex_none().into_any_element());
                }
            }
            let active = folder.path == self.folder;
            let path = folder.path.clone();
            rows.push(
                side_row(name, glyph(folder.role), folder.name.clone(), active, p).pl(px(10. + 14. * folder.depth.min(3) as f32))
                    .when(folder.unread > 0, |el| el.child(div().flex_none().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(if active { p.accent } else { p.muted }).child(folder.unread.to_string())))
                    .on_click(cx.listener(move |this, _, window, cx| this.enter(path.clone(), window, cx)))
                    .into_any_element(),
            );
        }
        rows
    }

    fn sidebar(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let settings = self.account.as_ref().map(|a| a.settings().clone());
        let who = settings.map(|s| Person { name: s.name, address: s.address }).unwrap_or_default();
        let hover = p.hover;
        let shown = if self.vault.accounts.len() > 1 { who.address.clone() } else { who.label().to_owned() };
        side(p).gap(px(10.))
            .child(button("write", "New message", true, p).tooltip(move |window, cx| hint(keys("Ctrl+N"), window, cx)).on_click(cx.listener(|this, _, window, cx| this.write(Kind::New, window, cx))))
            .child(div().id("folders").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.)).children(self.folder_rows(p, cx)))
            .child(reachable(div().id("account"), p).flex().flex_none().items_center().gap(px(10.)).p(px(8.)).rounded(px(8.)).cursor_pointer().hover(move |s| s.bg(hover))
                .child(face(&who, 26.))
                .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).child(shown))
                .child(icon("ellipsis", 16., p.muted))
                .tooltip(tip("Accounts and settings"))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    this.menu = Some((Menu::Account, event.position()));
                    cx.notify();
                })))
    }

    fn row(&self, header: &Header, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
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
        let mark = |name: &'static str, color: Hsla| icon(name, 13., color);
        div().id(("message", id.uid as usize)).w_full().flex().h(px(ROW)).pl(px(8.)).pr(px(14.)).py(px(11.)).gap(px(6.)).cursor_pointer().border_b_1().border_color(p.line)
            .when(chosen, |el| el.bg(p.wash)).when(!chosen, |el| el.hover(move |s| s.bg(p.hover)))
            .child(div().flex_none().w(px(10.)).pt(px(6.)).when(new, |el| el.child(div().size(px(8.)).rounded_full().bg(p.accent))))
            .child(div().flex().flex_col().flex_1().min_w_0().gap(px(2.)).line_height(px(18.))
                .child(div().flex().items_center().gap(px(6.))
                    .child(div().flex_1().min_w_0().truncate().when(new, |el| el.font_weight(FontWeight::SEMIBOLD)).child(who))
                    .when(header.answered, |el| el.child(mark("reply", p.muted)))
                    .when(header.attachments, |el| el.child(mark("paperclip", p.muted)))
                    .when(header.starred, |el| el.child(mark("star-filled", p.warning)))
                    .child(div().flex_none().text_size(px(12.)).text_color(if new { p.accent } else { p.muted }).child(time::short(header.date))))
                .child(div().truncate().text_size(px(13.)).when(new, |el| el.font_weight(FontWeight::MEDIUM)).child(if header.subject.is_empty() { "No subject".to_owned() } else { header.subject.clone() }))
                .child(div().truncate().text_size(px(12.5)).text_color(p.muted).child(header.preview.clone())))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.focus.focus(window, cx);
                if !this.selected.contains(&id) {
                    this.open(id, cx);
                }
                this.menu = Some((Menu::Row, event.position));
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
            }))
    }

    fn list_view(&self, narrow: bool, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let count = self.rows.len();
        let palette = *p;
        let rows = uniform_list("messages", count + usize::from(self.more), cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
            if range.end + 6 > this.rows.len() && this.more && !this.loading {
                cx.defer_in_view(|this, cx| this.read_more(cx));
            }
            range.map(|i| match this.rows.get(i) {
                Some(header) => this.row(header, palette, cx).into_any_element(),
                None => div().w_full().h(px(ROW)).flex().items_center().justify_center().child(spinner("more", 18., palette.accent)).into_any_element(),
            }).collect()
        })).track_scroll(&self.list).size_full();
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let view = cx.weak_entity();
        let which = segmented("which", &[("", "All"), ("", "Unread"), ("", "Starred")], if self.find.unread { 1 } else { 2 * usize::from(self.find.starred) }, p, move |i, _, cx| {
            let _ = view.update(cx, |this, cx| {
                (this.find.unread, this.find.starred) = (i == 1, i == 2);
                this.fresh(cx);
            });
        });
        let nothing = if !self.find.words.trim().is_empty() {
            "No message matches."
        } else if self.find.unread {
            "Everything is read."
        } else if self.find.starred {
            "No starred messages here."
        } else {
            "Nothing here."
        };
        let name = self.folder_name();
        div().w(px(if narrow { 300. } else { 344. })).flex_none().h_full().flex().flex_col().border_r_1().border_color(p.line)
            .child(div().flex().flex_none().items_center().h(px(52.)).pl(px(16.)).pr(px(10.)).gap(px(4.))
                .child(if narrow {
                    let hover = p.hover;
                    reachable(div().id("folder-menu"), p).flex().flex_1().min_w_0().items_center().gap(px(6.)).h(px(32.)).ml(px(-8.)).px(px(8.)).rounded(px(8.)).cursor_pointer().hover(move |s| s.bg(hover))
                        .child(div().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(name)).child(icon("chevron-down", 15., p.muted))
                        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                            this.menu = Some((Menu::Folders, event.position()));
                            cx.notify();
                        })).into_any_element()
                } else {
                    div().flex_1().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(name).into_any_element()
                })
                .child(if self.loading {
                    div().flex().items_center().justify_center().size(px(32.)).child(spinner("reading", 16., p.accent)).into_any_element()
                } else {
                    tool("refresh", "rotate-cw", "Look for new mail (Ctrl+R)", true, p).on_click(cx.listener(|this, _, _, cx| this.refresh(cx))).into_any_element()
                })
                .when(narrow, |el| el.child(tool("write-small", "pencil", "New message (Ctrl+N)", true, p).on_click(cx.listener(|this, _, window, cx| this.write(Kind::New, window, cx))))))
            .child(div().flex_none().px(px(12.)).child(field(&self.search, Some("search"), focused, p)))
            .child(div().flex().flex_none().px(px(12.)).py(px(10.)).border_b_1().border_color(p.line).child(which))
            .child(div().flex_1().min_h_0().map(|el| if count > 0 {
                el.child(rows)
            } else if self.loading {
                el
            } else if self.unreachable {
                el.flex().flex_col().items_center().justify_center().gap(px(14.)).text_color(p.muted).child(icon("circle-alert", 28., p.faint)).child("The messages could not be read.")
                    .child(button("again", "Try again", false, p).on_click(cx.listener(|this, _, _, cx| this.refresh(cx))))
            } else {
                el.flex().flex_col().items_center().justify_center().gap(px(10.)).text_color(p.muted).child(icon(glyph(self.role()), 28., p.faint)).child(nothing)
            }))
    }

    fn actions(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let chosen = self.chosen();
        let one = chosen.len() == 1;
        let ready = self.opened.as_ref().is_some_and(|o| o.message.is_some());
        let unread = chosen.iter().all(|r| !r.seen);
        let starred = chosen.iter().all(|r| r.starred);
        let role = self.role();
        div().flex().flex_none().items_center().h(px(52.)).px(px(14.)).gap(px(2.)).border_b_1().border_color(p.line)
            .when(one, |el| el
                .child(tool("reply", "reply", "Reply (R)", ready, p).on_click(cx.listener(|this, _, window, cx| this.write(Kind::Reply, window, cx))))
                .child(tool("reply-all", "reply-all", "Reply to all (A)", ready, p).on_click(cx.listener(|this, _, window, cx| this.write(Kind::ReplyAll, window, cx))))
                .child(tool("forward", "forward", "Forward (F)", ready, p).on_click(cx.listener(|this, _, window, cx| this.write(Kind::Forward, window, cx)))))
            .when(!one, |el| el.child(div().px(px(6.)).font_weight(FontWeight::MEDIUM).child(format!("{} messages", chosen.len()))))
            .child(div().flex_1())
            .when(!matches!(role, Role::Archive | Role::All | Role::Drafts), |el| el.child(tool("archive", "archive", "Archive (E)", true, p).on_click(cx.listener(|this, _, _, cx| this.archive(cx)))))
            .child(tool("delete", "trash", if role == Role::Trash { "Delete for good (Delete)" } else { "Move to trash (Delete)" }, true, p).on_click(cx.listener(|this, _, _, cx| this.delete(cx))))
            .child(tool("move", "folder-input", "Move to a folder", true, p).on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                this.menu = Some((Menu::MoveTo, event.position()));
                cx.notify();
            })))
            .child(tool("seen", if unread { "mail-open" } else { "mail" }, if unread { "Mark as read (U)" } else { "Mark as unread (U)" }, true, p).on_click(cx.listener(|this, _, _, cx| this.mark(Mark::Seen, cx))))
            .child(tool("star", if starred { "star-filled" } else { "star" }, if starred { "Remove the star (S)" } else { "Star (S)" }, true, p).on_click(cx.listener(|this, _, _, cx| this.mark(Mark::Starred, cx))))
    }

    fn message_view(&self, opened: &Opened, message: &Message, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let own = self.address();
        let view = cx.weak_entity();
        let text = move |id: &'static str, source: &str| {
            let view = view.clone();
            TextView::markdown((id, opened.header.id.uid as usize), source.to_owned()).selectable(true).on_link_click(move |url, _, window, cx| {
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
        div().id("reader").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.body).child(
            div().max_w(px(780.)).mx_auto().px(px(28.)).py(px(24.)).flex().flex_col().gap(px(20.))
                .child(div().text_size(px(21.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child(if message.subject.is_empty() { "No subject".to_owned() } else { message.subject.clone() }))
                .child(div().flex().gap(px(12.)).items_start()
                    .child(face(&message.from, 38.))
                    .child(div().flex().flex_col().flex_1().min_w_0().gap(px(2.))
                        .child(div().flex().items_baseline().gap(px(8.)).min_w_0()
                            .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(message.from.label().to_owned()))
                            .when(!message.from.name.is_empty(), |el| el.child(div().min_w_0().truncate().text_size(px(12.5)).text_color(p.muted).child(message.from.address.clone()))))
                        .child(div().text_size(px(12.5)).text_color(p.muted).child(if to.is_empty() { time::full(message.date) } else { format!("{} · To {to}", time::full(message.date)) }))))
                .when(!message.attachments.is_empty(), |el| el.child(self.files(message, p, cx)))
                .child(div().text_size(px(14.5)).line_height(px(22.)).map(|el| if silent {
                    el.text_color(p.muted).child("This message has no text.")
                } else {
                    el.child(text("body", &message.text.body))
                }))
                .children(message.text.quoted.as_ref().map(|quoted| {
                    div().flex().flex_col().gap(px(12.))
                        .child(div().flex().child(button("earlier", if opened.quoted { "Hide earlier messages" } else { "Show earlier messages" }, false, p).h(px(28.)).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(opened) = &mut this.opened {
                                opened.quoted = !opened.quoted;
                                cx.notify();
                            }
                        }))))
                        .when(opened.quoted, |el| el.child(div().text_size(px(13.5)).text_color(p.muted).child(text("quoted", quoted))))
                })),
        )
    }

    fn files(&self, message: &Message, p: &Palette, cx: &Context<Self>) -> Div {
        div().flex().flex_wrap().gap(px(8.)).children(message.attachments.iter().enumerate().map(|(i, file)| {
            let hover = p.hover;
            let copy = file.clone();
            let kind = if file.kind.starts_with("image/") { "image" } else { "file" };
            let other = file.clone();
            div().flex().items_center().gap(px(2.)).h(px(44.)).p(px(3.)).rounded(px(10.)).border_1().border_color(p.line)
                .child(reachable(div().id(("file", i)), p).flex().items_center().gap(px(10.)).h_full().px(px(9.)).rounded(px(7.)).cursor_pointer().hover(move |s| s.bg(hover))
                    .child(icon(kind, 18., p.accent))
                    .child(div().flex().flex_col().child(div().max_w(px(240.)).truncate().text_size(px(13.)).child(file.name.clone())).child(div().text_size(px(11.5)).text_color(p.muted).child(size_label(file.bytes.len()))))
                    .child(icon("download", 15., p.muted))
                    .tooltip(tip("Save in Downloads"))
                    .on_click(cx.listener(move |this, _, _, cx| this.save_file(copy.clone(), None, cx))))
                .child(small(("file-as", i), "save", "Save as…", p).size(px(32.)).on_click(cx.listener(move |this, _, window, cx| this.save_file_as(other.clone(), window, cx))))
        }))
    }

    fn reader(&self, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let pane = div().flex_1().min_w_0().h_full().flex().flex_col().bg(p.card);
        let chosen = self.selected.len();
        if chosen > 1 {
            return pane.child(self.actions(p, cx)).child(empty("mail", format!("{chosen} messages chosen"), "The buttons above act on all of them.", p)).into_any_element();
        }
        match &self.opened {
            Some(opened) => pane.child(self.actions(p, cx)).map(|el| match &opened.message {
                Some(message) => el.child(self.message_view(opened, message, p, cx)),
                None => el.child(div().flex_1().flex().items_center().justify_center().child(spinner("message", 22., p.accent))),
            }).into_any_element(),
            None => pane.child(empty("mail-open", "No message open", "Choose one from the list, or press ? for the keyboard shortcuts.", p)).into_any_element(),
        }
    }

    fn menu_view(&self, menu: Menu, at: Point<Pixels>, p: &Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let row = |id: &'static str, glyph: &'static str, label: &'static str, key: &'static str, act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            menu_row(id, Some(glyph), label, key, p).cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                this.menu = None;
                act(this, window, cx);
                cx.notify();
            }))
        };
        let plate = panel(p).id("menu").w(px(248.)).max_h(px(460.)).overflow_y_scroll().p(px(6.));
        let plate = match menu {
            Menu::Account => {
                let current = self.address();
                plate
                    .children(self.vault.accounts.iter().enumerate().map(|(i, account)| {
                        let (open, address) = (account.address == current, account.address.clone());
                        menu_row(("account", i), Some(if open { "check" } else { "user" }), account.address.clone(), "", p).cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                            this.menu = None;
                            if !open {
                                let address = address.clone();
                                this.keep(move |vault| vault.choose(&address), cx);
                                this.open_current(window, cx);
                            }
                            cx.notify();
                        }))
                    }))
                    .child(rule(p))
                    .child(row("add", "plus", "Add an account", "", |this, window, cx| this.open_setup(None, window, cx)))
                    .child(row("settings", "settings", "Account settings", "", |this, window, cx| {
                        let settings = this.account.as_ref().map(|a| a.settings().clone());
                        this.open_setup(settings, window, cx);
                    }))
                    .child(row("notifications", if self.vault.silent { "bell" } else { "check" }, "Notify me of new mail", "", |this, _, cx| {
                        let silent = !this.vault.silent;
                        this.keep(move |vault| vault.silent = silent, cx);
                    }))
                    .child(row("shortcuts", "info", "Keyboard shortcuts", "?", |this, _, _| this.help = true))
                    .child(rule(p))
                    .child(row("sign-out", "log-out", "Sign out", "", |this, _, _| this.question = Some(Ask::SignOut)))
            }
            Menu::Folders => plate.children(self.folder_rows(p, cx)).child(rule(p)).child(row("more-account", "user", "Accounts and settings", "", |this, window, _| {
                this.menu = Some((Menu::Account, window.mouse_position()));
            })),
            Menu::MoveTo => plate.children(self.folders.iter().filter(|f| f.path != self.folder && f.role != Role::Drafts).map(|folder| {
                let path = folder.path.clone();
                menu_row(SharedString::from(format!("to-{path}")), Some(glyph(folder.role)), folder.name.clone(), "", p).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.move_to(path.clone(), "Moved.", cx)))
            })),
            Menu::Row => {
                let chosen = self.chosen();
                let unread = chosen.iter().all(|r| !r.seen);
                let starred = chosen.iter().all(|r| r.starred);
                let junk = self.role() == Role::Junk;
                plate
                    .when(chosen.len() == 1 && self.opened.as_ref().is_some_and(|o| o.message.is_some()), |el| el
                        .child(row("m-reply", "reply", "Reply", "R", |this, window, cx| this.write(Kind::Reply, window, cx)))
                        .child(row("m-all", "reply-all", "Reply to all", "A", |this, window, cx| this.write(Kind::ReplyAll, window, cx)))
                        .child(row("m-forward", "forward", "Forward", "F", |this, window, cx| this.write(Kind::Forward, window, cx)))
                        .child(rule(p)))
                    .child(row("m-seen", if unread { "mail-open" } else { "mail" }, if unread { "Mark as read" } else { "Mark as unread" }, "U", |this, _, cx| this.mark(Mark::Seen, cx)))
                    .child(row("m-star", "star", if starred { "Remove the star" } else { "Star" }, "S", |this, _, cx| this.mark(Mark::Starred, cx)))
                    .child(rule(p))
                    .child(row("m-archive", "archive", "Archive", "E", |this, _, cx| this.archive(cx)))
                    .child(row("m-junk", if junk { "inbox" } else { "shield-x" }, if junk { "Not junk" } else { "Move to junk" }, "", |this, _, cx| this.junk(cx)))
                    .child(row("m-move", "folder-input", "Move to…", "", |this, window, _| this.menu = Some((Menu::MoveTo, window.mouse_position()))))
                    .child(row("m-delete", "trash", "Delete", "Delete", |this, _, cx| this.delete(cx)))
            }
        };
        let plate = plate.on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.menu = None;
            cx.notify();
        }));
        deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(plate)).with_priority(2)
    }

    fn notice_view(&self, notice: &Notice, p: &Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let sign_in = notice.error && notice.text.starts_with("Sign-in failed");
        let undo = match notice.undo {
            Some(Undo::Compose(_)) => Some("Bring back"),
            Some(Undo::Kept) => Some("Open it"),
            Some(_) => Some("Undo"),
            None => None,
        };
        // Above the bar that holds Send, while a message is being written.
        div().absolute().bottom(px(if self.compose.is_some() { 72. } else { 18. })).left_0().right_0().flex().justify_center().child(
            panel(p).flex_row().items_center().gap(px(12.)).pl(px(16.)).pr(px(8.)).h(px(44.)).max_w(relative(0.9))
                .when(notice.error, |el| el.child(icon("circle-alert", 17., p.danger)))
                .child(div().min_w_0().truncate().child(notice.text.clone()))
                .children(undo.map(|label| button("undo", label, false, p).h(px(28.)).on_click(cx.listener(|this, _, window, cx| this.undo(window, cx)))))
                .when(sign_in, |el| el.child(button("again", "Check the password", false, p).h(px(28.)).on_click(cx.listener(|this, _, window, cx| {
                    this.notice = None;
                    let settings = this.account.as_ref().map(|a| a.settings().clone());
                    this.open_setup(settings, window, cx);
                }))))
                .children(notice.file.clone().map(|path| {
                    let folder = path.clone();
                    div().flex().gap(px(6.))
                        .child(button("open-file", "Open", false, p).h(px(28.)).on_click(move |_, _, cx| cx.open_with_system(&path)))
                        .child(button("show-file", "Show in folder", false, p).h(px(28.)).on_click(move |_, _, cx| cx.reveal_path(&folder)))
                }))
                .child(small("dismiss", "x", "Dismiss", p).on_click(cx.listener(|this, _, _, cx| {
                    // What waits to leave goes now.
                    if this.leaving.is_some() { this.flush(cx) } else { this.notice = None }
                    cx.notify();
                }))),
        )
    }

    fn question_view(&self, question: &Ask, p: &Palette, cx: &Context<Self>) -> Div {
        let (title, detail, yes) = match question {
            Ask::Delete(ids) if ids.len() == 1 => ("Delete this message for good?".to_owned(), "It cannot be brought back.".to_owned(), "Delete"),
            Ask::Delete(ids) => (format!("Delete {} messages for good?", ids.len()), "They cannot be brought back.".into(), "Delete"),
            Ask::SignOut => (format!("Sign out of {}?", self.address()), "The account and its password are removed from this computer. Your mail stays on the server.".into(), "Sign out"),
        };
        shade().child(
            panel(p).w(px(400.)).p(px(20.)).gap(px(10.))
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_color(p.muted).line_height(px(19.)).child(detail))
                .child(div().flex().justify_end().gap(px(8.)).pt(px(6.))
                    .child(button("no", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| {
                        this.question = None;
                        cx.notify();
                    })))
                    .child(danger("yes", yes, p).on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))))),
        )
    }

    fn help_view(&self, p: &Palette, cx: &Context<Self>) -> Div {
        const KEYS: [(&str, &str); 14] = [
            ("Up  Down", "Read the message above or below"),
            ("N", "New message"),
            ("R", "Reply"),
            ("A", "Reply to all"),
            ("F", "Forward"),
            ("E", "Archive"),
            ("Delete", "Move to trash"),
            ("S", "Star"),
            ("U", "Mark as read or unread"),
            ("/", "Search"),
            ("Ctrl+Enter", "Send"),
            ("Ctrl+Z", "Undo"),
            ("Ctrl+Click", "Choose several messages"),
            ("Esc", "Close"),
        ];
        shade().child(
            panel(p).w(px(400.)).p(px(20.)).gap(px(9.))
                .child(div().flex().items_center().pb(px(4.)).child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Keyboard shortcuts")).child(small("close-help", "x", "Close (Esc)", p).on_click(cx.listener(|this, _, _, cx| {
                    this.help = false;
                    cx.notify();
                }))))
                .children(KEYS.map(|(name, what)| div().flex().items_center().child(div().w(px(130.)).flex_none().flex().child(key(name, p))).child(what))),
        )
    }
}

fn shade() -> Div {
    div().absolute().inset_0().flex().items_center().justify_center().bg(hsla(0., 0., 0., 0.32)).occlude()
}

fn hint(text: String, window: &mut Window, cx: &mut App) -> AnyView {
    varco_ui::controls::tip(text)(window, cx)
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
        let bar = titlebar::visible(window).then(|| {
            let view = cx.entity();
            titlebar::bar_with_close(window, cx, &p, "mail", title, None, move |_, window, cx| {
                if view.update(cx, |this, cx| this.may_close(cx)) {
                    window.remove_window();
                }
            })
        });
        let width = window.viewport_size().width;
        let content = match self.page {
            Page::Opening => div().flex_1().flex().items_center().justify_center().child(spinner("opening", 24., p.accent)).into_any_element(),
            Page::Setup => match &self.setup {
                Some(setup) => self.setup_view(setup, &p, window, cx),
                None => div().into_any_element(),
            },
            Page::Mail => {
                let narrow = width < px(960.);
                div().flex_1().min_h_0().flex()
                    .when(!narrow, |el| el.child(self.sidebar(&p, cx)))
                    .child(self.list_view(narrow, &p, window, cx))
                    .child(match &self.compose {
                        Some(compose) => self.compose_view(compose, &p, window, cx),
                        None => self.reader(&p, cx),
                    })
                    .into_any_element()
            }
        };
        div()
            .id("mail")
            .relative()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(size::TEXT))
            .children(bar)
            .child(content)
            .children(self.notice.as_ref().map(|n| self.notice_view(n, &p, cx)))
            .children(self.menu.map(|(menu, at)| self.menu_view(menu, at, &p, cx)))
            .children(self.question.as_ref().map(|q| self.question_view(q, &p, cx)))
            .when(self.help, |el| el.child(self.help_view(&p, cx)))
            .children(titlebar::resize_handles(window))
    }
}
