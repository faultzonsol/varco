use std::{ops::Range, sync::Arc};

use gpui_kit::component::input::Textarea;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use grammers_session::types::PeerId;
use varco_ui::{
    controls::{button, count, danger, empty, field, icon, key, keys, menu_row, panel, reachable, rule, segmented, small, spinner, tip, tool},
    theme::{self, Palette, size},
    time, titlebar,
};

use crate::service::{Chat, Kind, Line, Mark, Media, Parcel, Request, State};
use crate::{ACROSS, Ask, ChatWindow, Finding, LEAVING, Menu, Notice, Page, TITLE};

const ROW: f32 = 64.;
/// Lines of the same person this close belong together.
const TOGETHER: i64 = 5 * 60;
const PICTURE: f32 = 320.;

/// Names a row by whose it is: the lists move between a press and its release.
fn place(list: &str, peer: PeerId) -> SharedString {
    format!("{list}-{peer:?}").into()
}

fn color(peer: PeerId) -> u32 {
    tint(peer.bare_id().unwrap_or_default().unsigned_abs() as usize)
}

fn tint(n: usize) -> u32 {
    [0x365bd4, 0x087d78, 0x7543c0, 0xb64969, 0xb05d22, 0x3d7a34][n % 6]
}

fn author_color(name: &str, p: &Palette) -> Hsla {
    let color: Hsla = rgb(tint(name.bytes().fold(7usize, |n, b| n.wrapping_mul(31).wrapping_add(b as usize)))).into();
    if p.dark { Hsla { l: 0.72, ..color } } else { color }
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
                    Mark::Code => style.background_color = Some(p.pressed),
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
                style.background_color = Some(p.warning.opacity(0.32));
            }
            any.then_some((w[0]..w[1], style))
        })
        .collect()
}

fn shade() -> Div {
    div().absolute().inset_0().flex().items_center().justify_center().bg(hsla(0., 0., 0., 0.32)).occlude()
}

impl ChatWindow {
    /// The picture of a conversation, or its first letter.
    fn face(&self, chat: &Chat, size: f32) -> Div {
        let base = div().flex().flex_none().items_center().justify_center().size(px(size)).rounded_full().overflow_hidden();
        if let Some(Some(picture)) = self.faces.get(&chat.peer.id) {
            return base.child(img(ImageSource::Image(picture.clone())).size(px(size)).rounded_full());
        }
        let base = base.bg(rgb(color(chat.peer.id))).text_color(white()).font_weight(FontWeight::SEMIBOLD).text_size(px(size * 0.42));
        match chat.name.chars().find(|c| c.is_alphanumeric()) {
            _ if chat.kind == Kind::Saved => base.child(icon("bookmark", size * 0.46, white())),
            Some(letter) => base.child(letter.to_uppercase().to_string()),
            None => base.child(icon("user", size * 0.5, white())),
        }
    }

    fn wants_face(&mut self, chat: &Chat) {
        if let Some(photo) = chat.photo && !self.faces.contains_key(&chat.peer.id) {
            self.faces.insert(chat.peer.id, None);
            self.ask(Request::Face(chat.peer, photo));
        }
    }

    fn row(&self, chat: &Chat, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let active = self.here(chat.peer.id);
        let (hover, id, target) = (p.hover, chat.peer.id, chat.clone());
        let draft = (!active).then(|| self.inbox.draft(&id)).flatten();
        let below = if self.is_typing(id) {
            div().text_color(p.accent).child("typing…")
        } else if let Some(draft) = draft {
            div().child(format!("Draft: {}", varco_chat_core::preview(draft)))
        } else if let Some(files) = self.apart.get(&id) {
            div().child(if files.len() == 1 { format!("Draft: {}", files[0].name()) } else { format!("Draft: {} files", files.len()) })
        } else {
            div().child(chat.preview.replace(['\r', '\n'], " "))
        };
        // The space at the sides is in the row: the list gives each one its whole width.
        let plate = div().size_full().flex().items_center().px(px(10.)).gap(px(11.)).rounded(px(10.))
            .when(active, |el| el.bg(p.wash)).when(!active, |el| el.hover(move |s| s.bg(hover)))
            .child(self.face(chat, 42.))
            .child(div().flex().flex_col().flex_1().min_w_0().gap(px(3.))
                .child(div().flex().items_center().gap(px(5.))
                    .child(div().min_w_0().truncate().font_weight(if chat.unread > 0 { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }).child(chat.name.clone()))
                    .when(chat.muted, |el| el.child(icon("bell-off", 12., p.faint)))
                    .child(div().flex_1())
                    .child(div().flex_none().text_size(px(12.)).text_color(if chat.unread > 0 && !chat.muted { p.accent } else { p.muted }).child(time::short(chat.date))))
                .child(div().flex().items_center().gap(px(6.)).h(px(18.))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(p.muted).child(below))
                    .map(|el| if chat.unread > 0 {
                        el.child(count(chat.unread as usize, p).when(chat.muted, |el| el.bg(p.pressed).text_color(p.muted)))
                    } else if chat.pinned {
                        el.child(icon("pin", 12., p.faint))
                    } else {
                        el
                    })));
        div().id(place("chat", id)).w_full().h(px(ROW)).px(px(8.)).cursor_pointer().child(plate)
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.menu = Some((Menu::Chat(id), event.position));
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.open(target.clone(), window, cx)))
    }

    fn sidebar(&self, alone: bool, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let (here, beyond) = self.shown(cx);
        let palette = *p;
        let searching = !self.search.read(cx).value().trim().is_empty();
        let (count, others) = (here.len(), beyond.len());
        let headed = others > 0;
        let rows = uniform_list("chats", count + usize::from(headed) + others, cx.processor(move |this, range: Range<usize>, _, cx| {
            range.map(|i| {
                let chat = match i {
                    i if i < count => &here[i],
                    i if i == count => return div().w_full().flex().items_end().h(px(ROW)).px(px(18.)).pb(px(8.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(palette.muted).child("Elsewhere on Telegram").into_any_element(),
                    i => &beyond[i - count - 1],
                };
                this.wants_face(chat);
                this.row(chat, &palette, cx).into_any_element()
            }).collect()
        })).track_scroll(&self.list).size_full();
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let view = cx.weak_entity();
        let which = segmented("which", &[("", "All"), ("", "Unread")], usize::from(self.unread_only), p, move |i, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.unread_only = i == 1;
                cx.notify();
            });
        });
        div().h_full().flex().flex_col().bg(p.bar).map(|el| if alone { el.flex_1().min_w_0() } else { el.w(px(312.)).flex_none().border_r_1().border_color(p.line) })
            .child(div().flex().flex_none().items_center().gap(px(6.)).pl(px(12.)).pr(px(8.)).pt(px(12.))
                .child(field(&self.search, Some("search"), focused, p).flex_1().min_w_0())
                .child(tool("account", "ellipsis", "Settings and sign out", true, p).on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    this.menu = Some((Menu::Account, event.position()));
                    cx.notify();
                }))))
            .child(div().flex().flex_none().px(px(12.)).py(px(10.)).child(which))
            .when(!self.online, |el| el.child(
                div().flex().flex_none().items_center().gap(px(8.)).mx(px(12.)).mb(px(8.)).pl(px(12.)).pr(px(6.)).h(px(40.)).rounded(px(10.)).bg(p.hover).text_size(px(13.))
                    .child(icon("wifi-off", 15., p.warning)).child(div().flex_1().min_w_0().truncate().child("No connection"))
                    .child(button("again", "Try again", false, p).h(px(28.)).on_click(cx.listener(|this, _, _, _| this.refresh())))))
            .child(div().flex_1().min_h_0().map(|el| if count + others > 0 {
                el.child(rows)
            } else if !self.listed {
                el.flex().items_center().justify_center().child(spinner("listing", 20., p.accent))
            } else {
                el.flex().items_center().justify_center().p(px(20.)).text_color(p.muted).child(if searching { "No conversation has this name." } else if self.unread_only { "Everything is read." } else { "No conversations yet. Search a name to start one." })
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
        reachable(div().id(("picture", id as usize)), p).flex().items_center().justify_center().w(px(w)).max_w_full().h(px(h)).rounded(px(9.)).overflow_hidden().bg(p.hover).cursor_pointer()
            .map(|el| match self.pictures.get(&key) {
                Some(Some(picture)) => el.child(img(ImageSource::Image(picture.clone())).size_full().object_fit(ObjectFit::Cover).rounded(px(9.))),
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
                let hover = p.hover;
                reachable(div().id(("file", id as usize)), p).flex().items_center().gap(px(10.)).py(px(4.)).pr(px(6.)).rounded(px(8.)).cursor_pointer().hover(move |s| s.bg(hover))
                    .child(div().flex().flex_none().items_center().justify_center().size(px(36.)).rounded(px(9.)).bg(p.accent).child(icon("file", 18., p.on_accent)))
                    .child(div().flex().flex_col().min_w_0().child(div().truncate().child(name)).child(div().text_size(px(12.)).text_color(p.muted).child(size_label(size))))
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
        reachable(div().id(("quoted", own as usize)), p).flex().flex_col().min_w_0().pl(px(9.)).pr(px(6.)).py(px(2.)).border_l_2().border_color(p.accent).rounded_r(px(6.)).cursor_pointer().hover(move |s| s.bg(hover)).text_size(px(12.5))
            .when(!who.is_empty(), |el| el.child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(p.accent).child(who)))
            .child(div().truncate().text_color(p.muted).child(said))
            .on_click(cx.listener(move |this, _, _, cx| this.go_to(reply, cx)))
    }

    /// What a line was answered with, under it.
    fn answered(&self, line: &Line, p: &Palette, cx: &Context<Self>) -> Div {
        let id = line.id;
        div().flex().flex_wrap().gap(px(5.)).pt(px(2.)).children(line.reactions.iter().map(|r| {
            let (hover, mine) = (p.pressed, r.mine);
            let plate = div().id(SharedString::from(format!("reaction-{id}-{}", r.emoji.as_deref().unwrap_or_default()))).flex().items_center().gap(px(5.)).h(px(24.)).px(px(8.)).rounded_full().border_1()
                .border_color(if mine { p.accent } else { p.line }).bg(if mine { p.accent.opacity(0.16) } else { p.hover })
                .text_size(px(12.)).text_color(if mine { p.accent } else { p.muted });
            let count = div().font_weight(FontWeight::MEDIUM).child(r.count.to_string());
            match r.emoji.clone() {
                Some(face) => reachable(plate, p).cursor_pointer().when(!mine, |el| el.hover(move |s| s.bg(hover))).tooltip(tip(if mine { "Take back your reaction" } else { "React the same" }))
                    .child(emoji(&face, 16.)).child(count)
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
        let heading = |text: String| div().flex().justify_center().pt(px(14.)).pb(px(8.)).child(div().px(px(12.)).py(px(3.)).rounded_full().bg(p.hover).text_size(px(12.)).text_color(p.muted).child(text));
        let mut row = div().w_full().px(px(20.)).flex().flex_col()
            .when(at == 0 && self.more, |el| el.child(div().flex().justify_center().py(px(12.)).child(spinner("older", 18., p.accent))))
            .when(new_day, |el| el.child(heading(time::heading(line.date))))
            .when(news, |el| el.child(div().flex().items_center().gap(px(12.)).py(px(8.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(p.accent)
                .child(div().flex_1().h(px(1.)).bg(p.accent.opacity(0.35))).child("New messages").child(div().flex_1().h(px(1.)).bg(p.accent.opacity(0.35)))));
        if line.event {
            return row.child(div().flex().justify_center().py(px(6.)).text_size(px(12.5)).text_color(p.muted).child(div().max_w(relative(0.8)).text_center().child(line.text.clone()))).into_any_element();
        }
        let writable = chat.writable;
        let author = varco_chat_core::named(line.mine, &line.author, &chat.name).filter(|_| !follows && chat.kind == Kind::Group).map(str::to_owned);
        let chosen = self.chosen == Some(id);
        let seen = id <= i64::from(chat.seen);
        let attached = self.attached(&line, p, cx);
        let state = match line.state {
            State::Leaving => Some(icon("history", 12., p.muted)),
            State::Failed => Some(icon("circle-alert", 13., p.danger)),
            State::Sent if line.mine && chat.kind != Kind::Saved && chat.kind != Kind::Channel => Some(if seen { icon("check-check", 14., p.accent) } else { icon("check", 14., p.muted) }),
            State::Sent => None,
        };
        let picture = matches!(line.media, Some(Media::Picture { .. }));
        let bubble = div().id(("bubble", id as usize)).min_w(px(64.)).max_w(px(560.)).flex().flex_col().gap(px(4.)).rounded(px(14.)).px(px(12.)).py(px(8.))
            .when(picture, |el| el.px(px(6.)).pt(px(6.)))
            .bg(if line.mine { p.wash } else { p.card }).border_1().border_color(if chosen { p.accent } else if line.mine { p.wash } else { p.line })
            .children(author.map(|a| div().when(picture, |el| el.px(px(6.))).truncate().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(author_color(&a, p)).child(a)))
            .children(line.forwarded.as_ref().map(|from| div().when(picture, |el| el.px(px(6.))).flex().items_center().gap(px(5.)).text_size(px(12.)).text_color(p.muted).child(icon("forward", 12., p.muted)).child(if from.is_empty() { "Forwarded".to_owned() } else { format!("Forwarded from {from}") })))
            .children(line.reply.map(|reply| self.quoted(reply, id, p, cx)))
            .children(attached)
            .when(!line.text.is_empty(), |el| el.child(div().when(picture, |el| el.px(px(6.))).line_height(px(20.)).child(self.words(&line, p, cx))))
            .when(!line.reactions.is_empty(), |el| el.child(self.answered(&line, p, cx).when(picture, |el| el.px(px(6.)))))
            .child(div().flex().justify_end().items_center().gap(px(4.)).h(px(13.)).when(picture, |el| el.px(px(6.))).text_size(px(11.)).text_color(p.muted)
                .when(line.edited, |el| el.child("edited"))
                .child(time::clock(line.date))
                .children(state));
        let on_menu = cx.listener(move |this: &mut Self, event: &MouseDownEvent, _, cx| {
            this.menu = Some((Menu::Line(id), event.position));
            cx.notify();
        });
        let sent = line.state == State::Sent;
        let reacts = self.can_react(&line);
        let tools = div().flex().flex_none().items_center().gap(px(2.)).invisible().group_hover("line", |s| s.visible())
            .when(sent && writable, |el| el.child(small(("reply", id as usize), "reply", "Reply", p).on_click(cx.listener(move |this, _, window, cx| this.answer(id, window, cx)))))
            .when(reacts, |el| el.child(small(("react", id as usize), "smile-plus", "React", p).on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.pointed = 0;
                this.menu = Some((Menu::React(id), event.position()));
                cx.notify();
            }))))
            .child(small(("more", id as usize), "ellipsis", "More", p).on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.menu = Some((Menu::Line(id), event.position()));
                cx.notify();
            })));
        row = row.child(
            div().group("line").flex().items_center().gap(px(6.)).pt(px(if follows { 3. } else { 9. })).when(line.mine, |el| el.flex_row_reverse())
                .child(bubble.on_mouse_down(MouseButton::Right, on_menu))
                .child(tools),
        );
        if line.state == State::Failed {
            row = row.child(div().flex().justify_end().items_center().gap(px(6.)).pt(px(5.)).text_size(px(12.5)).text_color(p.danger).child("Not sent")
                .child(button(("retry", id as usize), "Send again", false, p).h(px(26.)).on_click(cx.listener(move |this, _, _, cx| this.send_again(id, cx))))
                .child(button(("drop", id as usize), "Remove", false, p).h(px(26.)).on_click(cx.listener(move |this, _, _, cx| {
                    this.give_up(id);
                    cx.notify();
                }))));
        }
        row.when(at + 1 == self.inbox.messages.len(), |el| el.pb(px(14.))).into_any_element()
    }

    fn header(&self, chat: &Chat, alone: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let id = chat.peer.id;
        let below = if self.is_typing(id) {
            Some("typing…")
        } else {
            match chat.kind {
                Kind::Person => None,
                Kind::Saved => Some("Notes to yourself, on all your devices"),
                Kind::Group => Some("Group"),
                Kind::Channel => Some("Channel"),
            }
        };
        div().flex().flex_none().items_center().h(px(60.)).pl(px(if alone { 8. } else { 18. })).pr(px(12.)).gap(px(11.)).bg(p.card).border_b_1().border_color(p.line)
            .when(alone, |el| el.child(tool("back", "arrow-left", "All conversations (Esc)", true, p).on_click(cx.listener(|this, _, window, cx| this.close_chat(window, cx)))))
            .child(self.face(chat, 36.))
            .child(div().flex().flex_col().flex_1().min_w_0()
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(chat.name.clone()))
                .children(below.map(|b| div().truncate().text_size(px(12.5)).text_color(if b == "typing…" { p.accent } else { p.muted }).child(b))))
            .child(tool("find", "search", "Search in this conversation (Ctrl+F)", true, p).on_click(cx.listener(|this, _, window, cx| this.start_finding(window, cx))))
            .child(tool("chat-menu", "ellipsis", "More", true, p).on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.menu = Some((Menu::Chat(id), event.position()));
                cx.notify();
            })))
    }

    fn finding_view(&self, finding: &Finding, p: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        let focused = self.find.read(cx).focus_handle(cx).is_focused(window);
        let count = finding.ids.len();
        let (older, newer) = (finding.at + 1 < finding.total, finding.at > 0);
        div().flex().flex_none().items_center().gap(px(4.)).h(px(52.)).pl(px(14.)).pr(px(12.)).bg(p.card).border_b_1().border_color(p.line)
            .child(field(&self.find, Some("search"), focused, p).flex_1().min_w_0())
            .child(div().flex().flex_none().justify_center().min_w(px(84.)).px(px(6.)).text_size(px(12.5)).text_color(p.muted).map(|el| if finding.busy {
                el.child(spinner("finding", 15., p.accent))
            } else if finding.words.is_empty() {
                el
            } else if count == 0 {
                el.child("Nothing found")
            } else {
                el.child(format!("{} of {}", finding.at + 1, finding.total))
            }))
            .child(tool("find-older", "chevron-up", "The one before (Enter)", count > 0 && older, p).when(count > 0 && older, |el| el.on_click(cx.listener(|this, _, _, cx| this.look_on(true, cx)))))
            .child(tool("find-newer", "chevron-down", "The one after (Shift+Enter)", newer, p).when(newer, |el| el.on_click(cx.listener(|this, _, _, cx| this.look_on(false, cx)))))
            .child(tool("find-stop", "x", "Close (Esc)", true, p).on_click(cx.listener(|this, _, window, cx| this.stop_finding(window, cx))))
    }

    /// The message answered or edited, over the field.
    fn context(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let editing = self.editing.is_some();
        let line = self.line(self.editing.or(self.reply)?)?;
        let title = if editing { "Edit message".into() } else if line.mine { "Reply to yourself".into() } else { format!("Reply to {}", if line.author.is_empty() { "this message" } else { &line.author }) };
        Some(div().flex().items_center().gap(px(10.)).pb(px(8.)).pl(px(4.))
            .child(icon(if editing { "pencil" } else { "reply" }, 16., p.accent))
            .child(div().flex().flex_col().flex_1().min_w_0().pl(px(9.)).border_l_2().border_color(p.accent).text_size(px(12.5))
                .child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(p.accent).child(title))
                .child(div().truncate().text_color(p.muted).child(line.summary())))
            .child(small("stop", "x", "Cancel (Esc)", p).on_click(cx.listener(|this, _, window, cx| {
                if this.editing.is_some() { this.stop_editing(window, cx) } else { this.reply = None }
                cx.notify();
            }))))
    }

    fn composer(&self, chat: &Chat, p: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        let base = div().flex().flex_col().flex_none().px(px(14.)).py(px(11.)).bg(p.card).border_t_1().border_color(p.line);
        if !chat.writable {
            return base.items_center().text_color(p.muted).child(if chat.kind == Kind::Channel { "Only the channel's owners write here." } else { "You cannot write here." });
        }
        let focused = self.write.read(cx).focus_handle(cx).is_focused(window);
        let ready = !self.write.read(cx).value().trim().is_empty() || !self.parcels.is_empty();
        let editing = self.editing.is_some();
        let view = cx.weak_entity();
        base.children(self.context(p, cx))
            .when(!self.parcels.is_empty(), |el| el.child(div().flex().flex_wrap().gap(px(8.)).pb(px(9.)).children(self.parcels.iter().enumerate().map(|(i, parcel)| {
                let look = match parcel {
                    Parcel::Picture(image) => Some(ImageSource::Image(image.clone())),
                    Parcel::File(path) => crate::telegram::picture(path).then(|| ImageSource::from(path.clone())),
                };
                div().flex().items_center().gap(px(8.)).h(px(40.)).pl(px(6.)).pr(px(4.)).rounded(px(9.)).border_1().border_color(p.line).max_w(px(260.))
                    .child(match look {
                        Some(source) => img(source).size(px(28.)).rounded(px(6.)).object_fit(ObjectFit::Cover).into_any_element(),
                        None => div().pl(px(4.)).child(icon("file", 17., p.accent)).into_any_element(),
                    })
                    .child(div().min_w_0().truncate().text_size(px(13.)).child(parcel.name()))
                    .child(small(("unpack", i), "x", "Remove", p).on_click(cx.listener(move |this, _, _, cx| {
                        this.parcels.remove(i);
                        cx.notify();
                    })))
            }))))
            .child(div().flex().items_end().gap(px(8.))
                .child(tool("attach", "paperclip", "Attach files (Ctrl+O)", !editing, p).h(px(38.)).on_click(cx.listener(|this, _, window, cx| this.pick(window, cx))))
                .child(div().flex_1().min_w_0().rounded(px(11.)).border_1().border_color(if focused { p.accent } else { p.line }).bg(p.page).px(px(4.)).child(
                    Textarea::new(&self.write).appearance(false).text_size(px(size::TEXT)).on_paste(move |item, window, cx| view.update(cx, |this, cx| this.paste(item, window, cx)).unwrap_or_default())))
                .child({
                    let label = if editing { "Save the change (Enter)" } else { "Send (Enter)" };
                    let send = div().id("send").flex().flex_none().items_center().justify_center().size(px(38.)).rounded_full().bg(if ready { p.accent } else { p.hover })
                        .child(icon(if editing { "check" } else { "send" }, 17., if ready { p.on_accent } else { p.faint }))
                        .tooltip(tip(label));
                    send.when(ready, |el| reachable(el, p).cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))))
                }))
    }

    fn conversation(&mut self, alone: bool, p: &Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let pane = div().flex_1().min_w_0().h_full().flex().flex_col();
        let Some(chat) = self.inbox.selected().cloned() else {
            return pane.child(empty("chat", "No conversation open", format!("Choose one from the list, or press {} to search.", keys("Ctrl+K")), p));
        };
        let quiet = self.inbox.messages.is_empty();
        let palette = *p;
        let lines = list(self.lines.clone(), cx.processor(move |this, at: usize, _, cx| this.said(at, &palette, cx))).size_full();
        let away = !quiet && (self.newer || self.lines.is_scrolled_to_end() == Some(false));
        let finding = self.finding.as_ref().map(|f| self.finding_view(f, p, window, cx));
        pane.child(self.header(&chat, alone, p, cx))
            .children(finding)
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| this.attach(files.paths().iter().cloned().map(Parcel::File).collect(), window, cx)))
            .child(div().relative().flex().flex_col().flex_1().min_h_0()
                .map(|el| if !quiet {
                    el.child(lines)
                } else if self.loading {
                    el.items_center().justify_center().child(spinner("history", 22., p.accent))
                } else {
                    el.child(empty("chat", "No messages yet", if chat.writable { "Write the first one below." } else { "" }, p))
                })
                .when(away, |el| {
                    let hover = p.hover;
                    el.child(reachable(div().id("latest"), p).absolute().bottom(px(14.)).right(px(18.)).flex().items_center().justify_center().gap(px(6.)).h(px(36.)).min_w(px(36.)).px(px(10.)).rounded_full().bg(p.card).border_1().border_color(p.line).shadow_md().cursor_pointer().hover(move |s| s.bg(hover))
                        .when(self.below > 0, |el| el.child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child(self.below.to_string())))
                        .child(icon("chevron-down", 16., p.text))
                        .tooltip(tip("Latest messages (Ctrl+End)"))
                        .on_click(cx.listener(|this, _, _, cx| this.latest(cx))))
                }))
            .child(self.composer(&chat, p, window, cx))
    }

    fn menu_view(&self, menu: Menu, at: Point<Pixels>, p: &Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        type Act = Box<dyn Fn(&mut ChatWindow, &mut Window, &mut Context<ChatWindow>)>;
        let row = |id: &'static str, glyph: &'static str, label: &'static str, key: &'static str, act: Act| {
            menu_row(id, Some(glyph), label, key, p).cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                this.menu = None;
                act(this, window, cx);
                cx.notify();
            }))
        };
        let plate = panel(p).id("menu").w(px(236.)).p(px(6.));
        let plate = match menu {
            Menu::Account => plate
                .child(row("notify", if self.vault.silent { "bell-off" } else { "check" }, "Notify me of new messages", "", Box::new(|this, _, cx| {
                    let silent = !this.vault.silent;
                    this.keep(move |vault| vault.silent = silent, cx);
                })))
                .child(row("shortcuts", "info", "Keyboard shortcuts", "Ctrl+/", Box::new(|this, _, _| this.help = true)))
                .child(rule(p))
                .child(row("sign-out", "log-out", "Sign out", "", Box::new(|this, _, _| this.question = Some(Ask::SignOut)))),
            Menu::Chat(peer) => match self.inbox.chats.iter().find(|c| c.peer.id == peer) {
                Some(chat) => plate
                    .when(chat.unread > 0, |el| el.child(row("c-read", "check-check", "Mark as read", "", Box::new(move |this, _, _| this.set_read(peer)))))
                    .child(row("c-pin", if chat.pinned { "pin-off" } else { "pin" }, if chat.pinned { "Unpin" } else { "Keep at the top" }, "", Box::new(move |this, _, _| this.set_pinned(peer))))
                    .child(row("c-mute", if chat.muted { "bell" } else { "bell-off" }, if chat.muted { "Notify me again" } else { "Mute" }, "", Box::new(move |this, _, _| this.set_muted(peer)))),
                None => plate.child(div().p(px(8.)).text_color(p.muted).child("Open it to start writing.")),
            },
            Menu::React(id) => plate.w_auto().child(div().flex().flex_col().gap(px(2.)).children(self.reactions().chunks(ACROSS).enumerate().map(|(row, some)| {
                div().flex().gap(px(2.)).children(some.iter().enumerate().map(|(i, face)| {
                    let (hover, chosen) = (p.hover, self.pointed == row * ACROSS + i);
                    let shown = emoji(face, 24.);
                    let face = face.clone();
                    let mine = self.line(id).is_some_and(|l| l.reactions.iter().any(|r| r.mine && r.emoji.as_ref() == Some(&face)));
                    div().id(SharedString::from(format!("pick-{face}"))).flex().items_center().justify_center().size(px(38.)).rounded(px(9.)).border_1().border_color(if chosen { p.accent } else { transparent_black() })
                        .cursor_pointer().when(mine, |el| el.bg(p.wash)).hover(move |s| s.bg(hover)).child(shown)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.react(id, &face);
                            cx.notify();
                        }))
                }))
            }))),
            Menu::Line(id) => {
                let Some(line) = self.line(id) else { return div().into_any_element() };
                let sent = line.state == State::Sent;
                let writable = self.inbox.selected().is_some_and(|c| c.writable);
                plate
                    .when(sent && writable, |el| el.child(row("l-reply", "reply", "Reply", "Ctrl+R", Box::new(move |this, window, cx| this.answer(id, window, cx)))))
                    .when(self.can_react(line), |el| el.child(row("l-react", "smile-plus", "React", "Ctrl+L", Box::new(move |this, _, _| {
                        this.pointed = 0;
                        this.menu = Some((Menu::React(id), at));
                    }))))
                    .when(sent && !line.event && !line.held, |el| el.child(row("l-forward", "forward", "Forward…", "Ctrl+Shift+F", Box::new(move |this, window, cx| this.start_forwarding(id, window, cx)))))
                    .when(!line.text.is_empty(), |el| el.child(row("l-copy", "copy", "Copy text", "Ctrl+Shift+C", Box::new(move |this, _, cx| this.copy(id, cx)))))
                    .when(sent && matches!(line.media, Some(Media::File { .. } | Media::Picture { .. })), |el| el.child(row("l-save", "download", "Save in Downloads", "Ctrl+S", Box::new(move |this, _, cx| this.save(id, cx))))
                        .child(row("l-save-as", "save", "Save as…", "Ctrl+Shift+S", Box::new(move |this, window, cx| this.save_as(id, window, cx)))))
                    .when(self.can_edit(line), |el| el.child(row("l-edit", "pencil", "Edit", "Ctrl+E", Box::new(move |this, window, cx| this.edit(id, window, cx)))))
                    .when(sent && (line.mine || self.inbox.selected().is_some_and(|c| matches!(c.kind, Kind::Person | Kind::Saved))), |el| el.child(rule(p)).child(row("l-delete", "trash", "Delete", "Ctrl+Delete", Box::new(move |this, _, _| this.question = Some(Ask::Delete(id))))))
                    .when(!sent, |el| el.child(row("l-drop", "trash", "Remove", "", Box::new(move |this, _, _| this.give_up(id)))))
            }
        };
        let plate = plate.on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.menu = None;
            cx.notify();
        }));
        deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(plate)).with_priority(2).into_any_element()
    }

    fn notice_view(&self, notice: &Notice, p: &Palette, cx: &Context<Self>) -> Div {
        div().absolute().bottom(px(84.)).left_0().right_0().flex().justify_center().child(
            panel(p).flex_row().items_center().gap(px(12.)).pl(px(16.)).pr(px(8.)).min_h(px(44.)).py(px(6.)).max_w(relative(0.9))
                .when(notice.error, |el| el.child(icon("circle-alert", 17., p.danger)))
                .child(div().min_w_0().child(notice.text.clone()))
                .children(notice.file.clone().map(|path| {
                    let folder = path.clone();
                    div().flex().flex_none().gap(px(6.))
                        .child(button("open-file", "Open", false, p).h(px(28.)).on_click(move |_, _, cx| cx.open_with_system(&path)))
                        .child(button("show-file", "Show in folder", false, p).h(px(28.)).on_click(move |_, _, cx| cx.reveal_path(&folder)))
                }))
                .child(small("dismiss", "x", "Dismiss", p).on_click(cx.listener(|this, _, _, cx| {
                    this.notice = None;
                    cx.notify();
                }))),
        )
    }

    fn question_view(&self, question: &Ask, p: &Palette, cx: &Context<Self>) -> Div {
        let (title, detail, yes, harmful) = match question {
            Ask::Delete(_) => ("Delete this message?", "It goes away for everyone in the conversation and cannot be brought back.".to_owned(), "Delete", true),
            Ask::SignOut => ("Sign out of Telegram?", "This computer forgets your chats and can no longer open them. Your messages stay on Telegram, and your API ID stays here for the next time.".into(), "Sign out", true),
            Ask::Close(names) => ("Close without sending?", format!("What you wrote to {names} was not sent, and Chat keeps it only while it is open."), "Close", true),
            Ask::Open(url) => ("Open this link?", format!("The text hides where it goes: {url}"), "Open", false),
        };
        shade().child(
            panel(p).w(px(400.)).max_w(relative(0.92)).p(px(20.)).gap(px(10.))
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_color(p.muted).line_height(px(19.)).child(detail))
                .child(div().flex().justify_end().gap(px(8.)).pt(px(6.))
                    .child(button("no", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| {
                        this.question = None;
                        cx.notify();
                    })))
                    .child(if harmful { danger("yes", yes, p) } else { button("yes", yes, true, p) }.on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))))),
        )
    }

    fn forwarding_view(&self, id: i64, at: Option<PeerId>, p: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        let targets = self.targets(cx);
        let focused = self.to.read(cx).focus_handle(cx).is_focused(window);
        let said = self.line(id).map(Line::summary).unwrap_or_default();
        shade().child(
            panel(p).w(px(400.)).max_w(relative(0.94)).max_h(relative(0.9)).p(px(20.)).pb(px(12.)).gap(px(12.))
                .child(div().flex().items_start()
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Forward to")).child(div().truncate().text_size(px(12.5)).text_color(p.muted).child(said)))
                    .child(small("close-forward", "x", "Cancel (Esc)", p).on_click(cx.listener(|this, _, _, cx| {
                        this.forwarding = None;
                        cx.notify();
                    }))))
                .child(field(&self.to, Some("search"), focused, p).flex_none())
                .child(div().id("targets").track_scroll(&self.targets).flex().flex_col().h(px(336.)).min_h_0().overflow_y_scroll().mx(px(-8.)).map(|el| if targets.is_empty() {
                    el.items_center().justify_center().text_color(p.muted).child("No conversation has this name.")
                } else {
                    el.children(targets.iter().map(|chat| {
                        let (hover, to) = (p.hover, chat.peer);
                        let on = at == Some(to.id);
                        div().id(place("target", to.id)).flex().flex_none().items_center().gap(px(11.)).h(px(48.)).px(px(8.)).rounded(px(9.)).cursor_pointer()
                            .when(on, |el| el.bg(p.wash)).when(!on, |el| el.hover(move |s| s.bg(hover)))
                            .child(self.face(chat, 34.)).child(div().min_w_0().truncate().child(chat.name.clone()))
                            .on_click(cx.listener(move |this, _, window, cx| this.forward(to, window, cx)))
                    }))
                })),
        )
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
        shade().child(
            panel(p).id("help").w(px(420.)).max_w(relative(0.94)).max_h(relative(0.94)).overflow_y_scroll().p(px(20.)).gap(px(9.))
                .child(div().flex().items_center().pb(px(4.)).child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Keyboard shortcuts")).child(small("close-help", "x", "Close (Esc)", p).on_click(cx.listener(|this, _, _, cx| {
                    this.help = false;
                    cx.notify();
                }))))
                .children(KEYS.map(|(name, what)| div().flex().items_center().child(div().w(px(140.)).flex_none().flex().child(key(name, p))).child(what))),
        )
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
            .when(waiting, |el| el.child(div().absolute().bottom(px(20.)).child(spinner("whole", 20., p.accent))))
            .child(div().absolute().top(px(16.)).right(px(16.)).flex().gap(px(8.))
                .when(self.beside(-1).is_some(), |el| el.child(glyph("l-before", "chevron-left", "Previous picture (Left)").on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.look_beside(-1, cx);
                }))))
                .when(self.beside(1).is_some(), |el| el.child(glyph("l-after", "chevron-right", "Next picture (Right)").on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.look_beside(1, cx);
                }))))
                .child(glyph("l-keep", "download", "Save in Downloads (Ctrl+S)").on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.save(id, cx);
                })))
                .child(glyph("l-keep-as", "save", "Save as… (Ctrl+Shift+S)").on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.save_as(id, window, cx);
                })))
                .child(glyph("l-close", "x", "Close (Esc)").on_click(cx.listener(|this, _, _, cx| {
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
        let bar = titlebar::visible(window).then(|| {
            let view = cx.entity();
            titlebar::bar_with_close(window, cx, &p, "chat", title, None, move |_, window, cx| {
                if view.update(cx, |this, cx| this.may_close(cx)) {
                    window.remove_window();
                }
            })
        });
        let content = match self.page {
            Page::Opening => div().flex_1().flex().flex_col().gap(px(14.)).items_center().justify_center().text_color(p.muted).child(spinner("opening", 24., p.accent)).child("Connecting to Telegram…").into_any_element(),
            Page::Unreachable => empty("wifi-off", "Telegram cannot be reached", self.sign_in.error.clone().unwrap_or_default(), &p)
                .child(div().pt(px(8.)).child(button("retry", "Try again", true, &p).on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))))).into_any_element(),
            Page::Chats => {
                // Side by side when there is room for both, else one at a time.
                let alone = window.viewport_size().width < px(720.);
                let open = self.inbox.current.is_some();
                let mut both = div().flex_1().min_h_0().flex();
                if !alone || !open {
                    both = both.child(self.sidebar(alone, &p, window, cx));
                }
                if !alone || open {
                    both = both.child(self.conversation(alone, &p, window, cx));
                }
                both.into_any_element()
            }
            _ => self.sign_in_view(&p, window, cx),
        };
        div()
            .id("chat-window")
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
            .children(self.looking.clone().map(|(id, picture)| self.looking_view(id, picture, &p, cx)))
            .children(self.notice.as_ref().map(|n| self.notice_view(n, &p, cx)))
            .children(self.menu.map(|(menu, at)| self.menu_view(menu, at, &p, cx)))
            .children(self.question.as_ref().map(|q| self.question_view(q, &p, cx)))
            .children(self.forwarding.map(|(id, at)| self.forwarding_view(id, at, &p, window, cx)))
            .when(self.help, |el| el.child(self.help_view(&p, cx)))
            .children(titlebar::resize_handles(window))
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
