use std::{ops::Range, sync::Arc};

use gpui_kit::component::input::Textarea;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use grammers_session::types::PeerId;
use varco_ui::{
    controls::{Tone, banner, button, count, danger, dialog, empty, field, foot, foot_action, icon, key, keys, opener, panel, plain, reachable, side, small, spinner, tip, tool},
    menu,
    theme::{self, Palette, size},
    time, titlebar,
};

use crate::service::{Chat, Kind, Line, Mark, Media, Parcel, Request, State};
use crate::{ACROSS, Ask, ChatWindow, Finding, LEAVING, Page, TITLE};

/// A conversation in the list, with the space after it.
const ROW: f32 = 55.;
/// The list of conversations.
const SIDE: f32 = 276.;
/// Under this the list and the conversation take turns.
const ALONE: f32 = 640.;
/// Whose a message is, at its left.
const FACE: f32 = 28.;
/// Lines of the same person this close belong together.
const TOGETHER: i64 = 5 * 60;
const PICTURE: f32 = 340.;

/// Names a row by whose it is: the lists move between a press and its release.
fn place(list: &str, peer: PeerId) -> SharedString {
    format!("{list}-{peer:?}").into()
}

fn size_label(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", bytes / 1024),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}

/// Where any of the words is in a text, whatever its case.
fn places(text: &str, words: &str) -> Vec<Range<usize>> {
    let mut places = Vec::new();
    for word in words.split_whitespace() {
        let word: Vec<char> = word.chars().flat_map(char::to_lowercase).collect();
        for (start, _) in text.char_indices() {
            let mut left = &word[..];
            for (at, c) in text[start..].char_indices() {
                let lower: Vec<char> = c.to_lowercase().collect();
                let Some(rest) = left.strip_prefix(&lower[..]) else { break };
                left = rest;
                if left.is_empty() {
                    places.push(start..start + at + c.len_utf8());
                    break;
                }
            }
        }
    }
    places
}

/// An emoji as a picture. In a text, fonts that have it in one ink would come first.
fn emoji(text: &str, size: f32) -> Img {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96"><text x="48" y="76" font-size="76" text-anchor="middle" font-family="Noto Color Emoji, Apple Color Emoji, Segoe UI Emoji, sans-serif">{text}</text></svg>"#);
    img(ImageSource::Image(Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))).size(px(size)).flex_none()
}

/// The styles of a text, one after another, where the ones Telegram sends may lie over each other.
fn styles(line: &Line, uncovered: bool, found: &[Range<usize>], p: &Palette) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut edges: Vec<usize> = line.marks.iter().map(|(r, _)| r).chain(found).flat_map(|r| [r.start, r.end]).collect();
    edges.sort_unstable();
    edges.dedup();
    edges
        .windows(2)
        .filter_map(|w| {
            let mut style = HighlightStyle::default();
            let mut any = false;
            for (_, mark) in line.marks.iter().filter(|(r, _)| r.start <= w[0] && r.end >= w[1]) {
                any = true;
                match mark {
                    Mark::Bold => style.font_weight = Some(FontWeight::SEMIBOLD),
                    Mark::Italic => style.font_style = Some(FontStyle::Italic),
                    Mark::Code => style.background_color = Some(p.selected),
                    Mark::Underlined => style.underline = Some(UnderlineStyle { thickness: px(1.), ..Default::default() }),
                    Mark::Struck => style.strikethrough = Some(StrikethroughStyle { thickness: px(1.), ..Default::default() }),
                    Mark::Link(..) => {
                        style.color = Some(p.accent);
                        style.underline = Some(UnderlineStyle { thickness: px(1.), color: Some(p.accent.opacity(0.4)), ..Default::default() });
                    }
                    Mark::Spoiler if uncovered => style.background_color = Some(p.hover),
                    Mark::Spoiler => (style.color, style.background_color) = (Some(p.faint), Some(p.faint)),
                }
            }
            if found.iter().any(|r| r.start <= w[0] && r.end >= w[1]) {
                any = true;
                style.background_color = Some(p.found);
            }
            any.then_some((w[0]..w[1], style))
        })
        .collect()
}

/// The first letter of a name on a quiet round, or an icon for who has none.
fn letter(name: &str, size: f32, p: &Palette) -> Div {
    let base = div().flex().flex_none().items_center().justify_center().size(px(size)).rounded_full().bg(p.selected).text_color(p.muted).font_weight(FontWeight::MEDIUM).text_size(px(size * 0.4));
    match name.chars().find(|c| c.is_alphanumeric()) {
        Some(letter) => base.child(letter.to_uppercase().to_string()),
        None => base.child(icon("user", size * 0.5, p.muted)),
    }
}

impl ChatWindow {
    /// The picture of a conversation, or its first letter.
    fn face(&self, chat: &Chat, size: f32, p: &Palette) -> Div {
        if let Some(Some(picture)) = self.faces.get(&chat.peer.id) {
            return div().flex_none().size(px(size)).rounded_full().overflow_hidden().child(img(ImageSource::Image(picture.clone())).size(px(size)).rounded_full());
        }
        if chat.kind == Kind::Saved {
            return div().flex().flex_none().items_center().justify_center().size(px(size)).rounded_full().bg(p.selected).child(icon("bookmark", size * 0.45, p.muted));
        }
        letter(&chat.name, size, p)
    }

    fn wants_face(&mut self, chat: &Chat) {
        if let Some(photo) = chat.photo && !self.faces.contains_key(&chat.peer.id) {
            self.faces.insert(chat.peer.id, None);
            self.ask(Request::Face(chat.peer, photo));
        }
    }

    /// A line of a menu, for something this window does.
    fn act(&self, glyph: &'static str, label: &'static str, key: &'static str, cx: &Context<Self>, act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Option<menu::Row> {
        let view = cx.weak_entity();
        Some(menu::row(glyph, label, key, move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                act(this, window, cx);
                cx.notify();
            });
        }))
    }

    fn account_menu(&self, cx: &Context<Self>) -> Vec<Option<menu::Row>> {
        vec![
            self.act("", "Notify me of new messages", "", cx, |this, _, cx| {
                let silent = !this.vault.silent;
                this.keep(move |vault| vault.silent = silent, cx);
            }).map(|row| row.checked(!self.vault.silent)),
            self.act("keyboard", "Keyboard shortcuts", "Ctrl+/", cx, |this, _, _| this.help = true),
            None,
            self.act("log-out", "Sign out…", "", cx, |this, _, _| this.question = Some(Ask::SignOut)),
        ]
    }

    fn chat_menu(&self, peer: PeerId, cx: &Context<Self>) -> Vec<Option<menu::Row>> {
        // One found on Telegram is not in the list yet.
        let Some(chat) = self.inbox.chats.iter().find(|c| c.peer.id == peer) else { return Vec::new() };
        vec![
            self.act("check-check", "Mark as read", "", cx, move |this, _, _| this.set_read(peer)).map(|row| row.off(chat.unread <= 0)),
            self.act(if chat.pinned { "pin-off" } else { "pin" }, if chat.pinned { "Unpin" } else { "Keep at the top" }, "", cx, move |this, _, _| this.set_pinned(peer)),
            self.act(if chat.muted { "bell" } else { "bell-off" }, if chat.muted { "Notify me again" } else { "Mute" }, "", cx, move |this, _, _| this.set_muted(peer)),
        ]
    }

    fn line_menu(&self, id: i64, at: Point<Pixels>, cx: &Context<Self>) -> Vec<Option<menu::Row>> {
        let Some(line) = self.line(id) else { return Vec::new() };
        let sent = line.state == State::Sent;
        let chat = self.inbox.selected();
        if !sent {
            return vec![self.act("trash", "Remove", "", cx, move |this, _, _| this.give_up(id))];
        }
        let mut rows = Vec::new();
        if chat.is_some_and(|c| c.writable) {
            rows.push(self.act("reply", "Reply", "Ctrl+R", cx, move |this, window, cx| this.answer(id, window, cx)));
        }
        if self.can_react(line) {
            rows.push(self.act("smile-plus", "React", "Ctrl+L", cx, move |this, _, _| {
                this.pointed = 0;
                this.reacting = Some((id, at));
            }));
        }
        if !line.event && !line.held {
            rows.push(self.act("forward", "Forward…", "Ctrl+Shift+F", cx, move |this, window, cx| this.start_forwarding(id, window, cx)));
        }
        if !line.text.is_empty() {
            rows.push(self.act("copy", "Copy text", "Ctrl+Shift+C", cx, move |this, _, cx| this.copy(id, cx)));
        }
        if self.can_edit(line) {
            rows.push(self.act("pencil", "Edit", "Ctrl+E", cx, move |this, window, cx| this.edit(id, window, cx)));
        }
        if matches!(line.media, Some(Media::File { .. } | Media::Picture { .. })) {
            rows.push(None);
            rows.push(self.act("download", "Save in Downloads", "Ctrl+S", cx, move |this, _, cx| this.save(id, cx)));
            rows.push(self.act("folder-input", "Save as…", "Ctrl+Shift+S", cx, move |this, window, cx| this.save_as(id, window, cx)));
        }
        if line.mine || chat.is_some_and(|c| matches!(c.kind, Kind::Person | Kind::Saved)) {
            rows.push(None);
            rows.push(self.act("trash", "Delete…", "Ctrl+Delete", cx, move |this, _, _| this.question = Some(Ask::Delete(id))).map(menu::Row::danger));
        }
        rows
    }

    fn row(&self, chat: &Chat, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let active = self.here(chat.peer.id);
        let (hover, id, target) = (p.hover, chat.peer.id, chat.clone());
        let draft = (!active).then(|| self.inbox.draft(&id)).flatten();
        let below = if self.is_typing(id) {
            "typing…".to_owned()
        } else if let Some(draft) = draft {
            format!("Draft: {}", varco_chat_core::preview(draft))
        } else if let Some(files) = self.apart.get(&id) {
            if files.len() == 1 { format!("Draft: {}", files[0].name()) } else { format!("Draft: {} files", files.len()) }
        } else {
            chat.preview.replace(['\r', '\n'], " ")
        };
        // The space at the sides is in the row: the list gives each one its whole width.
        let plate = div().size_full().flex().items_center().pl(px(8.)).pr(px(10.)).gap(px(10.)).rounded(px(size::RADIUS)).line_height(px(18.))
            .map(|el| if active { el.bg(p.selected) } else { el.hover(move |s| s.bg(hover)) })
            .child(self.face(chat, 32., p))
            .child(div().flex().flex_col().flex_1().min_w_0()
                .child(div().flex().items_center().gap(px(5.))
                    .child(div().min_w_0().truncate().font_weight(if chat.unread > 0 { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }).child(chat.name.clone()))
                    .when(chat.muted, |el| el.child(icon("bell-off", 12., p.faint)))
                    .child(div().flex_1())
                    .child(div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(time::short(chat.date))))
                .child(div().flex().items_center().gap(px(6.)).h(px(18.))
                    .child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(below))
                    .map(|el| if chat.unread > 0 {
                        el.child(count(chat.unread as usize, p).h(px(16.)).min_w(px(16.)).when(chat.muted, |el| el.bg(p.selected).text_color(p.muted)))
                    } else if chat.pinned {
                        el.child(icon("pin", 12., p.faint))
                    } else {
                        el
                    })));
        div().id(place("chat", id)).w_full().h(px(ROW)).px(px(6.)).pb(px(1.)).child(plate)
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| menu::show(this.chat_menu(id, cx), event.position, window, cx)))
            .on_click(cx.listener(move |this, _, window, cx| this.open(target.clone(), window, cx)))
    }

    fn close_buttons(&self, window: &Window, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let view = cx.entity();
        titlebar::captions(window, p, move |_, window, cx| {
            if view.update(cx, |this, cx| this.may_close(cx)) {
                window.remove_window();
            }
        })
    }

    fn list_bar(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let bar = titlebar::bar("list-bar", window, cx)
            .when(titlebar::scrolled(&self.list.0.borrow().base_handle), |el| el.border_color(p.line));
        if self.searching {
            return bar.child(titlebar::search(&self.search, window, cx, p, cx.listener(|this, _, window, cx| this.close_search(window, cx)))).when(self.alone, |el| el.children(self.close_buttons(window, p, cx)));
        }
        let (view, account) = (cx.entity(), cx.entity());
        let open = menu::opened("filter", window, cx);
        bar.child(titlebar::title(if self.unread_only { "Chats · Unread" } else { "Chats" }, window, p))
            .when(self.unread_only, |el| el.child(small("all", "x", "Show all", p).on_click(cx.listener(|this, _, _, cx| {
                this.unread_only = false;
                cx.notify();
            }))))
            .child(div().flex_1())
            .child(tool("search", "search", "Search  Ctrl+K", true, p).on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))))
            .child(menu::opens(opener("filter", "funnel", "Show only some", open, p).when(self.unread_only && !open, |el| el.bg(p.selected)), move |_, cx| view.update(cx, |this, cx| {
                vec![
                    this.act("", "All", "", cx, |this, _, _| this.unread_only = false).map(|row| row.checked(!this.unread_only)),
                    this.act("", "Unread", "", cx, |this, _, _| this.unread_only = true).map(|row| row.checked(this.unread_only)),
                ]
            })))
            .child(menu::opens(opener("account", "ellipsis", "Settings and sign out", menu::opened("account", window, cx), p), move |_, cx| account.update(cx, |this, cx| this.account_menu(cx))))
            .when(self.alone, |el| el.children(self.close_buttons(window, p, cx)))
    }

    fn sidebar(&self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (here, beyond) = self.shown(cx);
        let palette = *p;
        let searching = !self.search.read(cx).value().trim().is_empty();
        let (count, others) = (here.len(), beyond.len());
        let headed = others > 0;
        let rows = uniform_list("chats", count + usize::from(headed) + others, cx.processor(move |this, range: Range<usize>, _, cx| {
            range.map(|i| {
                let chat = match i {
                    i if i < count => &here[i],
                    i if i == count => return div().w_full().flex().items_end().h(px(ROW)).px(px(14.)).pb(px(8.)).text_size(px(size::SMALL)).text_color(palette.muted).child("Elsewhere on Telegram").into_any_element(),
                    i => &beyond[i - count - 1],
                };
                this.wants_face(chat);
                this.row(chat, &palette, cx).into_any_element()
            }).collect()
        })).track_scroll(&self.list).size_full();
        let (title, note) = if searching {
            ("Nothing found", "No conversation has this name.")
        } else if self.unread_only {
            ("Everything is read", "")
        } else {
            ("No conversations yet", "Search a name to start one.")
        };
        // The bar stands at the top, without the space of a column of places.
        side(p).p_0().gap_0()
            .map(|el| if self.alone { el.flex_1().min_w_0().bg(p.page) } else { el.w(px(SIDE)) })
            .child(self.list_bar(p, window, cx))
            .when(!self.online, |el| el.child(banner(Tone::Warning, "No connection", p).mx(px(8.)).mb(px(8.)).child(plain("again", "Try again", p).on_click(cx.listener(|this, _, _, _| this.refresh())))))
            .when(self.alone, |el| el.children(self.banner_view(p, cx)))
            .child(div().flex_1().min_h_0().map(|el| if count + others > 0 {
                el.child(rows)
            } else if !self.listed {
                el.flex().items_center().justify_center().child(spinner("listing", 20., p.muted))
            } else {
                el.child(empty(if searching { "search" } else { "chat" }, title, note, p))
            }))
    }

    /// The words of a line, with its links and what it covers.
    fn words(&self, line: &Line, p: &Palette, cx: &Context<Self>) -> InteractiveText {
        let id = line.id;
        let uncovered = self.uncovered.contains(&id);
        let pressable: Vec<(Range<usize>, Mark)> = line.marks.iter().filter(|(_, m)| matches!(m, Mark::Link(..)) || (*m == Mark::Spoiler && !uncovered)).cloned().collect();
        let view = cx.weak_entity();
        let marks = pressable.clone();
        let found = self.finding.as_ref().map(|f| places(&line.text, &f.words)).unwrap_or_default();
        InteractiveText::new(("words", id as usize), StyledText::new(line.text.clone()).with_highlights(styles(line, uncovered, &found, p)))
            .on_click(pressable.into_iter().map(|(range, _)| range).collect(), move |i, _, cx| {
                let mark = marks[i].1.clone();
                let _ = view.update(cx, |this, cx| match &mark {
                    Mark::Link(url, disguised) => this.follow(url, *disguised, cx),
                    _ => {
                        this.uncovered.insert(id);
                        cx.notify();
                    }
                });
            })
    }

    fn picture(&mut self, line: &Line, width: i32, height: i32, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let id = line.id;
        let Some(peer) = self.peer() else { return div().into_any_element() };
        let key = (peer.id, id);
        if !self.pictures.contains_key(&key) && id < LEAVING {
            self.pictures.insert(key, None);
            self.ask(Request::Picture { peer, id, whole: false });
        }
        // The room it takes is there before the picture is, so nothing moves when it comes.
        let (w, h) = (width.max(1) as f32, height.max(1) as f32);
        let scale = (PICTURE / w).min(PICTURE / h).min(1.);
        let (w, h) = ((w * scale).max(90.), (h * scale).max(60.));
        reachable(div().id(("picture", id as usize)), p).flex().items_center().justify_center().w(px(w)).max_w_full().h(px(h)).rounded(px(size::RADIUS)).overflow_hidden().bg(p.field)
            .map(|el| match self.pictures.get(&key) {
                Some(Some(picture)) => el.child(img(ImageSource::Image(picture.clone())).size_full().object_fit(ObjectFit::Cover).rounded(px(size::RADIUS))),
                _ => el.child(icon("image", 24., p.faint)),
            })
            .on_click(cx.listener(move |this, _, _, cx| this.look(id, cx)))
            .into_any_element()
    }

    fn attached(&mut self, line: &Line, p: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let id = line.id;
        Some(match line.media.clone()? {
            Media::Picture { width, height } => self.picture(line, width, height, p, cx),
            Media::File { name, size } => {
                let over = p.selected;
                reachable(div().id(("file", id as usize)), p).flex().items_center().gap(px(10.)).h(px(36.)).px(px(10.)).rounded(px(size::RADIUS)).bg(p.field).hover(move |s| s.bg(over))
                    .child(icon("file", 16., p.muted))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name))
                    .child(div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(size_label(size)))
                    .when(id < LEAVING, |el| el.child(icon("download", 15., p.muted)).tooltip(tip("Save in Downloads")).on_click(cx.listener(move |this, _, _, cx| this.save(id, cx))))
                    .into_any_element()
            }
            Media::Other(what) => div().text_color(p.muted).child(what).into_any_element(),
        })
    }

    fn quoted(&self, reply: i64, own: i64, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let (who, said) = match self.line(reply) {
            Some(line) if line.mine => ("You".to_owned(), line.summary()),
            Some(line) => (line.author.clone(), line.summary()),
            None => (String::new(), "An earlier message".into()),
        };
        let hover = p.hover;
        reachable(div().id(("quoted", own as usize)), p).flex().flex_col().min_w_0().pl(px(9.)).pr(px(6.)).border_l_2().border_color(p.faint).rounded_r(px(4.)).hover(move |s| s.bg(hover)).text_size(px(size::SMALL)).line_height(px(16.))
            .when(!who.is_empty(), |el| el.child(div().truncate().font_weight(FontWeight::MEDIUM).child(who)))
            .child(div().truncate().text_color(p.muted).child(said))
            .on_click(cx.listener(move |this, _, _, cx| this.go_to(reply, cx)))
    }

    /// What a line was answered with, under it.
    fn answered(&self, line: &Line, p: &Palette, cx: &Context<Self>) -> Div {
        let id = line.id;
        div().flex().flex_wrap().gap(px(5.)).pt(px(2.)).children(line.reactions.iter().map(|r| {
            let (hover, mine) = (p.selected, r.mine);
            let plate = div().id(SharedString::from(format!("reaction-{id}-{}", r.emoji.as_deref().unwrap_or_default()))).flex().items_center().gap(px(5.)).h(px(24.)).px(px(8.)).rounded_full().border(px(1.5))
                .map(|el| if mine { el.border_color(p.accent) } else { el.border_color(transparent_black()).bg(p.field) })
                .text_size(px(size::SMALL));
            let count = div().font_weight(FontWeight::MEDIUM).child(r.count.to_string());
            match r.emoji.clone() {
                Some(face) => reachable(plate, p).when(!mine, |el| el.hover(move |s| s.bg(hover))).tooltip(tip(if mine { "Take back your reaction" } else { "React the same" }))
                    .child(emoji(&face, 15.)).child(count)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.react(id, &face);
                        cx.notify();
                    })),
                None => plate.child(icon("sparkles", 13., p.muted)).child(count),
            }
        }))
    }

    fn said(&mut self, at: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(line) = self.inbox.messages.get(at).cloned() else { return div().into_any_element() };
        let Some(chat) = self.inbox.selected().cloned() else { return div().into_any_element() };
        let before = at.checked_sub(1).map(|i| &self.inbox.messages[i]);
        let new_day = before.is_none_or(|b| !time::same_day(b.date, line.date));
        let news = self.news == Some(line.id);
        let follows = !new_day && !news && before.is_some_and(|b| b.mine == line.mine && b.author == line.author && !b.event && line.date - b.date < TOGETHER);
        let id = line.id;
        let mut row = div().w_full().px(px(14.)).flex().flex_col()
            .when(at == 0 && self.more, |el| el.child(div().flex().justify_center().py(px(12.)).child(spinner("older", 16., p.muted))))
            .when(new_day, |el| el.child(div().flex().justify_center().pt(px(20.)).pb(px(4.)).text_size(px(size::SMALL)).text_color(p.muted).child(time::heading(line.date))))
            .when(news, |el| el.child(div().flex().items_center().gap(px(12.)).pt(px(16.)).px(px(8.)).text_size(px(size::SMALL)).font_weight(FontWeight::MEDIUM).text_color(p.accent)
                .child(div().flex_1().h(px(1.)).bg(p.line)).child("New messages").child(div().flex_1().h(px(1.)).bg(p.line))));
        if line.event {
            return row.child(div().flex().justify_center().pt(px(14.)).text_size(px(size::SMALL)).text_color(p.muted).child(div().max_w(relative(0.8)).text_center().child(line.text.clone()))).into_any_element();
        }
        let writable = chat.writable;
        let chosen = self.chosen == Some(id);
        let seen = id <= i64::from(chat.seen);
        let attached = self.attached(&line, p, cx);
        let state = match line.state {
            State::Leaving => Some(icon("history", 12., p.muted)),
            State::Failed => Some(icon("circle-alert", 13., p.danger)),
            State::Sent if line.mine && chat.kind != Kind::Saved && chat.kind != Kind::Channel => Some(if seen { icon("check-check", 14., p.muted) } else { icon("check", 14., p.muted) }),
            State::Sent => None,
        };
        let when = |el: Div| el.flex().flex_none().items_center().gap(px(4.)).text_size(px(size::SMALL)).text_color(p.muted).when(line.edited, |el| el.child("edited")).child(time::clock(line.date));
        let picture = matches!(line.media, Some(Media::Picture { .. }));
        let content = div().min_w_0().flex().flex_col().gap(px(5.)).line_height(px(20.))
            .children(line.forwarded.as_ref().map(|from| div().flex().items_center().gap(px(5.)).text_size(px(size::SMALL)).text_color(p.muted).child(icon("forward", 12., p.muted)).child(if from.is_empty() { "Forwarded".to_owned() } else { format!("Forwarded from {from}") })))
            .children(line.reply.map(|reply| self.quoted(reply, id, p, cx)))
            // What is written with a picture is over it, with a file under it.
            .when(picture && !line.text.is_empty(), |el| el.child(div().child(self.words(&line, p, cx))))
            .children(attached)
            .when(!picture && !line.text.is_empty(), |el| el.child(div().child(self.words(&line, p, cx))))
            .when(!line.reactions.is_empty(), |el| el.child(self.answered(&line, p, cx)));
        let on_menu = cx.listener(move |this: &mut Self, event: &MouseDownEvent, window, cx| menu::show(this.line_menu(id, event.position, cx), event.position, window, cx));
        let sent = line.state == State::Sent;
        let reacts = self.can_react(&line);
        let tools = div().flex().flex_none().items_center().when(!chosen, |el| el.opacity(0.).group_hover("line", |s| s.opacity(1.)))
            .when(sent && writable, |el| el.child(small(("reply", id as usize), "reply", "Reply  Ctrl+R", p).on_click(cx.listener(move |this, _, window, cx| this.answer(id, window, cx)))))
            .when(reacts, |el| el.child(small(("react", id as usize), "smile-plus", "React  Ctrl+L", p).on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.pointed = 0;
                this.reacting = Some((id, event.position()));
                cx.notify();
            }))))
            .child(small(("more", id as usize), "ellipsis", "More", p).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| menu::show(this.line_menu(id, event.position(), cx), event.position(), window, cx))));
        let plate = div().id(("line", id as usize)).group("line").w_full().flex().px(px(8.)).py(px(2.)).mt(px(if follows { 1. } else { 14. })).rounded(px(size::RADIUS))
            .when(chosen, |el| el.bg(p.hover))
            .on_mouse_down(MouseButton::Right, on_menu);
        row = row.child(if line.mine {
            plate.items_center().justify_end().gap(px(8.)).child(tools)
                .child(when(div()).children(state))
                .child(content.max_w(px(480.)).flex_initial().rounded(px(size::FLOAT)).bg(p.field).px(px(12.)).py(px(8.)))
        } else {
            let group = chat.kind == Kind::Group;
            let name = if line.author.is_empty() { chat.name.clone() } else { line.author.clone() };
            plate.items_start().gap(px(12.))
                // The hour of the ones that follow is there under the pointer.
                .child(if follows {
                    div().flex_none().w(px(FACE)).text_size(px(10.)).line_height(px(20.)).text_color(p.muted).when(!chosen, |el| el.opacity(0.).group_hover("line", |s| s.opacity(1.))).child(time::clock(line.date))
                } else if group {
                    letter(&name, FACE, p)
                } else {
                    self.face(&chat, FACE, p)
                })
                .child(div().flex_initial().min_w_0().max_w(px(560.)).flex().flex_col()
                    .when(!follows, |el| el.child(div().flex().items_baseline().gap(px(8.)).line_height(px(18.))
                        .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name)).child(when(div()))))
                    .child(content))
                .child(tools)
        });
        if line.state == State::Failed {
            row = row.child(div().flex().justify_end().items_center().pr(px(8.)).text_color(p.danger).child(div().pr(px(4.)).child("Not sent"))
                .child(plain(("retry", id as usize), "Send again", p).on_click(cx.listener(move |this, _, _, cx| this.send_again(id, cx))))
                .child(plain(("drop", id as usize), "Remove", p).on_click(cx.listener(move |this, _, _, cx| {
                    this.give_up(id);
                    cx.notify();
                }))));
        }
        row.when(at + 1 == self.inbox.messages.len(), |el| el.pb(px(12.))).into_any_element()
    }

    /// Whether there is something over the first line in sight.
    fn under(&self) -> bool {
        let top = self.lines.viewport_bounds().top();
        !self.inbox.messages.is_empty() && self.lines.bounds_for_item(0).is_none_or(|first| first.top() < top)
    }

    fn header(&self, chat: &Chat, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = chat.peer.id;
        let bar = titlebar::bar("bar", window, cx)
            .when(self.under(), |el| el.border_color(p.line))
            .map(|el| if self.alone { el.child(tool("back", "arrow-left", "All conversations  Esc", true, p).on_click(cx.listener(|this, _, window, cx| this.close_chat(window, cx)))) } else { el.pl(px(14.)) });
        let bar = match &self.finding {
            Some(finding) => self.finding_view(finding, bar, p, window, cx),
            None => {
                let below = if self.is_typing(id) {
                    Some("typing…")
                } else {
                    match chat.kind {
                        Kind::Person => None,
                        Kind::Saved => Some("Notes to yourself"),
                        Kind::Group => Some("Group"),
                        Kind::Channel => Some("Channel"),
                    }
                };
                bar.child(titlebar::title(chat.name.clone(), window, p))
                    .children(below.map(|b| div().flex_none().text_color(p.muted).child(b)))
                    .child(div().flex_1())
                    .child(tool("find", "search", "Search in this conversation  Ctrl+F", true, p).on_click(cx.listener(|this, _, window, cx| this.start_finding(window, cx))))
            }
        };
        let view = cx.entity();
        bar.child(menu::opens(opener("chat-menu", "ellipsis", "More", menu::opened("chat-menu", window, cx), p), move |_, cx| view.update(cx, |this, cx| this.chat_menu(id, cx))))
            .children(self.close_buttons(window, p, cx))
    }

    /// In place of the name of the conversation.
    fn finding_view(&self, finding: &Finding, bar: Stateful<Div>, p: &Palette, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let count = finding.ids.len();
        let (older, newer) = (finding.at + 1 < finding.total, finding.at > 0);
        bar.child(titlebar::search(&self.find, window, cx, p, cx.listener(|this, _, window, cx| this.stop_finding(window, cx))))
            .child(div().flex().flex_none().justify_center().px(px(6.)).text_color(p.muted).map(|el| if finding.busy {
                el.child(spinner("finding", 14., p.muted))
            } else if finding.words.is_empty() {
                el
            } else if count == 0 {
                el.child("Nothing found")
            } else {
                el.child(format!("{} of {}", finding.at + 1, finding.total))
            }))
            .child(tool("find-older", "chevron-up", "The one before  Enter", count > 0 && older, p).when(count > 0 && older, |el| el.on_click(cx.listener(|this, _, _, cx| this.look_on(true, cx)))))
            .child(tool("find-newer", "chevron-down", "The one after  Shift+Enter", newer, p).when(newer, |el| el.on_click(cx.listener(|this, _, _, cx| this.look_on(false, cx)))))
    }

    /// The message answered or edited, over the field.
    fn context(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let editing = self.editing.is_some();
        let line = self.line(self.editing.or(self.reply)?)?;
        let title = if editing { "Edit message".into() } else if line.mine { "Reply to yourself".into() } else { format!("Reply to {}", if line.author.is_empty() { "this message" } else { &line.author }) };
        Some(div().flex().items_center().gap(px(13.)).pb(px(8.)).pl(px(7.)).pr(px(3.)).text_size(px(size::SMALL)).line_height(px(16.))
            .child(icon(if editing { "pencil" } else { "reply" }, 16., p.muted))
            .child(div().flex().flex_col().flex_1().min_w_0().pl(px(9.)).border_l_2().border_color(p.faint)
                .child(div().truncate().font_weight(FontWeight::MEDIUM).child(title))
                .child(div().truncate().text_color(p.muted).child(line.summary())))
            .child(small("stop", "x", "Cancel  Esc", p).on_click(cx.listener(|this, _, window, cx| {
                if this.editing.is_some() { this.stop_editing(window, cx) } else { this.reply = None }
                cx.notify();
            }))))
    }

    fn composer(&self, chat: &Chat, p: &Palette, cx: &Context<Self>) -> Div {
        let base = div().flex().flex_col().flex_none().px(px(14.)).pt(px(4.)).pb(px(12.));
        if !chat.writable {
            return base.items_center().text_color(p.muted).child(if chat.kind == Kind::Channel { "Only the channel's owners write here." } else { "You cannot write here." });
        }
        let ready = !self.write.read(cx).value().trim().is_empty() || !self.parcels.is_empty();
        let editing = self.editing.is_some();
        let view = cx.weak_entity();
        base.children(self.context(p, cx))
            .when(!self.parcels.is_empty(), |el| el.child(div().flex().flex_wrap().gap(px(6.)).pl(px(36.)).pb(px(8.)).children(self.parcels.iter().enumerate().map(|(i, parcel)| {
                let look = match parcel {
                    Parcel::Picture(image) => Some(ImageSource::Image(image.clone())),
                    Parcel::File(path) => crate::telegram::picture(path).then(|| ImageSource::from(path.clone())),
                };
                div().flex().items_center().gap(px(8.)).h(px(36.)).pl(px(6.)).pr(px(4.)).rounded(px(size::RADIUS)).bg(p.field).max_w(px(260.))
                    .child(match look {
                        Some(source) => img(source).size(px(24.)).rounded(px(4.)).object_fit(ObjectFit::Cover).into_any_element(),
                        None => div().pl(px(4.)).child(icon("file", 16., p.muted)).into_any_element(),
                    })
                    .child(div().min_w_0().truncate().child(parcel.name()))
                    .child(small(("unpack", i), "x", "Remove", p).on_click(cx.listener(move |this, _, _, cx| {
                        this.parcels.remove(i);
                        cx.notify();
                    })))
            }))))
            .child(div().flex().items_end().gap(px(6.))
                .child(tool("attach", "paperclip", "Attach files  Ctrl+O", !editing, p).mb(px(3.)).when(!editing, |el| el.on_click(cx.listener(|this, _, window, cx| this.pick(window, cx)))))
                .child(div().flex_1().min_w_0().min_h(px(36.)).flex().flex_col().justify_center().rounded(px(size::RADIUS)).bg(p.field).child(
                    Textarea::new(&self.write).appearance(false).text_size(px(size::TEXT)).on_paste(move |item, window, cx| view.update(cx, |this, cx| this.paste(item, window, cx)).unwrap_or_default())))
                .child(tool("send", if editing { "check" } else { "send" }, if editing { "Save the change  Enter" } else { "Send  Enter" }, ready, p).mb(px(3.)).when(ready, |el| el.on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))))))
    }

    fn conversation(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let pane = div().flex_1().min_w_0().h_full().flex().flex_col();
        let Some(chat) = self.inbox.selected().cloned() else {
            return pane.child(titlebar::bar("bar", window, cx).child(div().flex_1()).children(self.close_buttons(window, p, cx))).children(self.banner_view(p, cx)).child(empty("chat", "No conversation open", format!("Choose one from the list, or press {} to search.", keys("Ctrl+K")), p));
        };
        let quiet = self.inbox.messages.is_empty();
        let palette = *p;
        let lines = list(self.lines.clone(), cx.processor(move |this, at: usize, _, cx| this.said(at, &palette, cx))).size_full();
        let away = !quiet && (self.newer || self.lines.is_scrolled_to_end() == Some(false));
        pane.child(self.header(&chat, p, window, cx))
            .children(self.banner_view(p, cx))
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| this.attach(files.paths().iter().cloned().map(Parcel::File).collect(), window, cx)))
            .child(div().relative().flex().flex_col().flex_1().min_h_0()
                .map(|el| if !quiet {
                    el.child(lines)
                } else if self.loading {
                    el.items_center().justify_center().child(spinner("history", 20., p.muted))
                } else {
                    el.child(empty("chat", "No messages yet", if chat.writable { "Write the first one below." } else { "" }, p))
                })
                .when(away, |el| {
                    let hover = p.hover;
                    el.child(reachable(div().id("latest"), p).absolute().bottom(px(10.)).right(px(20.)).flex().items_center().justify_center().gap(px(6.)).h(px(32.)).min_w(px(32.)).px(px(8.)).rounded_full().bg(p.over).border_1().border_color(p.edge)
                        .when(self.below > 0, |el| el.child(count(self.below, p)))
                        .child(div().absolute().inset_0().rounded_full().hover(move |s| s.bg(hover)))
                        .child(icon("arrow-down", 15., p.text))
                        .tooltip(tip("Latest messages  Ctrl+End"))
                        .on_click(cx.listener(|this, _, _, cx| this.latest(cx))))
                })
                .when(self.looking.is_none(), |el| el.children(self.foot_view(p))))
            .child(self.composer(&chat, p, cx))
    }

    /// The reactions to choose from, beside the line.
    fn reactions_view(&self, id: i64, at: Point<Pixels>, p: &Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let plate = panel(p).id("reactions").p(px(5.)).gap(px(2.)).children(self.reactions().chunks(ACROSS).enumerate().map(|(row, some)| {
            div().flex().gap(px(2.)).children(some.iter().enumerate().map(|(i, face)| {
                let (hover, chosen) = (p.hover, self.pointed == row * ACROSS + i);
                let shown = emoji(face, 22.);
                let face = face.clone();
                let mine = self.line(id).is_some_and(|l| l.reactions.iter().any(|r| r.mine && r.emoji.as_ref() == Some(&face)));
                div().id(SharedString::from(format!("pick-{face}"))).flex().items_center().justify_center().size(px(36.)).rounded(px(size::RADIUS)).border(px(1.5)).border_color(if chosen { p.accent } else { transparent_black() })
                    .when(mine, |el| el.bg(p.selected)).hover(move |s| s.bg(hover)).child(shown)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.reacting = None;
                        this.react(id, &face);
                        cx.notify();
                    }))
            }))
        })).on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.reacting = None;
            cx.notify();
        }));
        deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(plate)).with_priority(2)
    }

    /// What is wrong, until it is read.
    fn banner_view(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let notice = self.notice.as_ref().filter(|n| n.error)?;
        Some(banner(Tone::Bad, notice.text.clone(), p).mx(px(8.)).mb(px(8.)).child(small("dismiss", "x", "Dismiss", p).on_click(cx.listener(|this, _, _, cx| {
            this.notice = None;
            cx.notify();
        }))))
    }

    /// What was just done.
    fn foot_view(&self, p: &Palette) -> Option<Div> {
        let notice = self.notice.as_ref().filter(|n| !n.error)?;
        let mut actions = Vec::new();
        if let Some(path) = notice.file.clone() {
            let folder = path.clone();
            actions.push(foot_action("open-file", "Open", p).on_click(move |_, _, cx| cx.open_with_system(&path)));
            actions.push(foot_action("show-file", "Show in folder", p).on_click(move |_, _, cx| cx.reveal_path(&folder)));
        }
        Some(foot(notice.text.clone(), actions, p))
    }

    fn question_view(&self, question: &Ask, p: &Palette, cx: &Context<Self>) -> Div {
        let (title, detail, yes, harmful) = match question {
            Ask::Delete(_) => ("Delete this message?", "It goes away for everyone in the conversation and cannot be brought back.".to_owned(), "Delete", true),
            Ask::SignOut => ("Sign out of Telegram?", "This computer forgets your chats and can no longer open them. Your messages stay on Telegram, and your API ID stays here for the next time.".into(), "Sign out", true),
            Ask::Close(names) => ("Close without sending?", format!("What you wrote to {names} was not sent, and Chat keeps it only while it is open."), "Close", true),
            Ask::Open(url) => ("Open this link?", format!("The text hides where it goes: {url}"), "Open", false),
        };
        dialog(title, detail, None, [
            button("no", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| {
                this.question = None;
                cx.notify();
            })),
            if harmful { danger("yes", yes, p) } else { button("yes", yes, true, p) }.on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
        ], p)
    }

    fn forwarding_view(&self, id: i64, at: Option<PeerId>, p: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        let targets = self.targets(cx);
        let focused = self.to.read(cx).focus_handle(cx).is_focused(window);
        let said = self.line(id).map(Line::summary).unwrap_or_default();
        let inside = div().flex().flex_col().gap(px(8.))
            .child(field(&self.to, Some("search"), focused, p).flex_none())
            .child(div().id("targets").track_scroll(&self.targets).flex().flex_col().gap(px(1.)).h(px(300.)).min_h_0().overflow_y_scroll().mx(px(-8.)).map(|el| if targets.is_empty() {
                el.items_center().justify_center().text_color(p.muted).child("No conversation has this name.")
            } else {
                el.children(targets.iter().map(|chat| {
                    let (hover, to) = (p.hover, chat.peer);
                    let on = at == Some(to.id);
                    div().id(place("target", to.id)).flex().flex_none().items_center().gap(px(10.)).h(px(40.)).px(px(8.)).rounded(px(size::RADIUS))
                        .map(|el| if on { el.bg(p.selected) } else { el.hover(move |s| s.bg(hover)) })
                        .child(self.face(chat, 28., p)).child(div().min_w_0().truncate().child(chat.name.clone()))
                        .on_click(cx.listener(move |this, _, window, cx| this.forward(to, window, cx)))
                }))
            }));
        dialog("Forward to", said, Some(inside.into_any_element()), [button("close-forward", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| {
            this.forwarding = None;
            cx.notify();
        }))], p)
    }

    fn help_view(&self, p: &Palette, cx: &Context<Self>) -> Div {
        const KEYS: [(&str, &str); 20] = [
            ("Ctrl+K", "Search a conversation"),
            ("Ctrl+F", "Search in the open one"),
            ("Alt+Up  Down", "Conversation above or below"),
            ("Enter", "Send"),
            ("Shift+Enter", "New line"),
            ("Up", "Correct your last message"),
            ("Ctrl+O", "Attach files"),
            ("Ctrl+V", "Paste words, pictures or files"),
            ("Ctrl+Up  Down", "Choose a message"),
            ("Ctrl+R", "Reply to the chosen message"),
            ("Ctrl+L", "React to it"),
            ("Ctrl+Shift+F", "Forward it"),
            ("Ctrl+E", "Edit it"),
            ("Ctrl+Shift+C", "Copy it"),
            ("Ctrl+Enter", "Open its picture or save its file"),
            ("Ctrl+S", "Save what it holds in Downloads"),
            ("Ctrl+Shift+S", "Save it as…"),
            ("Ctrl+Delete", "Delete it"),
            ("Ctrl+End", "Latest messages"),
            ("Esc", "Close"),
        ];
        let rows = div().id("help").max_h(px(520.)).overflow_y_scroll().flex().flex_col().gap(px(6.))
            .children(KEYS.map(|(name, what)| div().flex().flex_none().child(div().w(px(124.)).flex_none().child(key(name, p))).child(div().flex_1().min_w_0().child(what))));
        dialog("Keyboard shortcuts", "", Some(rows.into_any_element()), [button("close-help", "Close", false, p).on_click(cx.listener(|this, _, _, cx| {
            this.help = false;
            cx.notify();
        }))], p)
    }

    fn looking_view(&self, id: i64, picture: Option<Arc<Image>>, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let small = self.inbox.current.and_then(|peer| self.pictures.get(&(peer, id))).cloned().flatten();
        let waiting = picture.is_none();
        let glyph = |id: &'static str, name: &'static str, label: &'static str| {
            reachable(div().id(id), p).flex().items_center().justify_center().size(px(36.)).rounded_full().bg(hsla(0., 0., 1., 0.12)).cursor_pointer().hover(|s| s.bg(hsla(0., 0., 1., 0.24))).child(icon(name, 18., white())).tooltip(tip(label))
        };
        div().id("looking").absolute().inset_0().flex().items_center().justify_center().bg(hsla(0., 0., 0., 0.86)).occlude()
            .on_click(cx.listener(|this, _, _, cx| {
                this.looking = None;
                cx.notify();
            }))
            .children(picture.or(small).map(|image| img(ImageSource::Image(image)).max_w(relative(0.94)).max_h(relative(0.9)).object_fit(ObjectFit::ScaleDown)))
            .when(waiting, |el| el.child(div().absolute().bottom(px(20.)).child(spinner("whole", 20., white()))))
            .child(div().absolute().top(px(16.)).right(px(16.)).flex().gap(px(8.))
                .when(self.beside(-1).is_some(), |el| el.child(glyph("l-before", "chevron-left", "Previous picture  Left").on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.look_beside(-1, cx);
                }))))
                .when(self.beside(1).is_some(), |el| el.child(glyph("l-after", "chevron-right", "Next picture  Right").on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.look_beside(1, cx);
                }))))
                .child(glyph("l-keep", "download", "Save in Downloads  Ctrl+S").on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.save(id, cx);
                })))
                .child(glyph("l-keep-as", "folder-input", "Save as…  Ctrl+Shift+S").on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.save_as(id, window, cx);
                })))
                .child(glyph("l-close", "x", "Close  Esc").on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.looking = None;
                    cx.notify();
                }))))
    }
}

impl Render for ChatWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let title = match self.inbox.selected() {
            Some(chat) if matches!(self.page, Page::Chats) => format!("{} - {TITLE}", chat.name),
            _ => TITLE.to_owned(),
        };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title.clone();
        }
        self.alone = titlebar::content_bounds(window).size.width < px(ALONE);
        let framed = |this: &Self, inside: AnyElement, window: &mut Window, cx: &mut Context<Self>| div().size_full().flex().flex_col()
            .child(titlebar::bar("bar", window, cx).child(div().flex_1()).children(this.close_buttons(window, &p, cx)))
            .children(this.banner_view(&p, cx))
            .child(inside);
        let content = match self.page {
            Page::Opening => framed(self, empty("chat", "Connecting to Telegram…", "", &p).pb(px(titlebar::HEIGHT)).into_any_element(), window, cx),
            Page::Unreachable => {
                let why = self.sign_in.error.clone().unwrap_or_default();
                let again = button("retry", "Try again", true, &p).on_click(cx.listener(|this, _, window, cx| this.connect(window, cx)));
                framed(self, empty("wifi-off", "Telegram cannot be reached", why, &p).pb(px(titlebar::HEIGHT)).child(div().pt(px(12.)).child(again)).into_any_element(), window, cx)
            }
            Page::Chats => {
                // Side by side when there is room for both, else one at a time.
                let open = self.inbox.current.is_some();
                div().size_full().flex()
                    .when(!self.alone || !open, |el| el.child(self.sidebar(&p, window, cx)))
                    .when(!self.alone || open, |el| el.child(self.conversation(&p, window, cx)))
            }
            _ => {
                let form = self.sign_in_view(&p, window, cx);
                framed(self, form, window, cx)
            }
        };
        // Over the conversation it stands above the field.
        let apart = self.looking.is_some() || self.page != Page::Chats || self.inbox.current.is_none();
        div()
            .id("chat-window")
            .relative()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .size_full()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(size::TEXT))
            .child(content)
            .children(self.looking.clone().map(|(id, picture)| self.looking_view(id, picture, &p, cx)))
            .when(self.looking.is_some(), |el| el.children(self.banner_view(&p, cx).map(|bad| div().absolute().top(px(60.)).left_0().right_0().child(bad))))
            .when(apart, |el| el.children(self.foot_view(&p)))
            .children(self.reacting.map(|(id, at)| self.reactions_view(id, at, &p, cx)))
            .children(self.question.as_ref().map(|q| self.question_view(q, &p, cx)))
            .children(self.forwarding.map(|(id, at)| self.forwarding_view(id, at, &p, window, cx)))
            .when(self.help, |el| el.child(self.help_view(&p, cx)))
            .children(titlebar::frame(window, cx, &p))
    }
}

#[cfg(test)]
mod tests {
    use super::places;

    #[test]
    fn words_are_found_whatever_their_case() {
        let text = "Über the RIDGE, über all";
        let found: Vec<&str> = places(text, "über ridge").into_iter().map(|r| &text[r]).collect();
        assert_eq!(found, ["Über", "über", "RIDGE"]);
        assert!(places(text, " ").is_empty() && places("İ", "i").is_empty());
    }
}
