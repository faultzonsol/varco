//! Writing a message, beside the list it may answer.
use crate::{Mail, Notice, Undo, day_line};
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Duration;
use varco_documents::choose::{Choice, choose};
use varco_mail_core::{Action, Attachment, Id, MAX_ATTACHED, Message, Outcome, Outgoing, Person, Role, valid_people};
use varco_ui::controls::{button, icon, keys, panel, reachable, small, tool};
use varco_ui::theme::Palette;

/// Time to think again after pressing Send.
const REGRET: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    New,
    Reply,
    ReplyAll,
    Forward,
}

/// What is written, away from the window.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Start {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    /// The message answered or passed on, which goes under what is written.
    pub quote: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub files: Vec<Attachment>,
}

fn join(people: &[Person]) -> String {
    people.iter().map(Person::to_string).collect::<Vec<_>>().join(", ")
}

fn titled(prefix: &str, subject: &str) -> String {
    let bare = subject.trim();
    let has = bare.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix));
    if has { bare.into() } else { format!("{prefix} {bare}") }
}

pub fn start(kind: Kind, mail: &Message, own: &str) -> Start {
    let mut references = mail.references.clone();
    references.push(mail.message_id.clone());
    references.retain(|r| !r.is_empty());
    let others = |people: &[Person], out: &[Person]| -> Vec<Person> {
        people.iter().filter(|p| !p.address.eq_ignore_ascii_case(own) && !out.iter().any(|o| o.address.eq_ignore_ascii_case(&p.address))).cloned().collect()
    };
    if kind == Kind::Forward {
        let head = [("From", mail.from.to_string()), ("Date", day_line(mail.date)), ("Subject", mail.subject.clone()), ("To", join(&mail.to))];
        let head: String = head.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}: {v}\n")).collect();
        return Start {
            subject: titled("Fwd:", &mail.subject),
            quote: Some(format!("---------- Forwarded message ----------\n{head}\n{}", mail.plain.trim_end())),
            files: mail.attachments.clone(),
            ..Default::default()
        };
    }
    // An answer to one's own message goes to who had it.
    let mine = mail.from.address.eq_ignore_ascii_case(own);
    let to = if mine {
        mail.to.clone()
    } else if mail.reply_to.is_empty() {
        vec![mail.from.clone()]
    } else {
        mail.reply_to.clone()
    };
    let cc = if kind == Kind::ReplyAll {
        let mut cc = if mine { Vec::new() } else { others(&mail.to, &to) };
        cc.extend(others(&mail.cc, &[to.clone(), cc.clone()].concat()));
        cc
    } else {
        Vec::new()
    };
    let quote: String = mail.plain.trim_end().lines().map(|l| if l.starts_with('>') { format!(">{l}\n") } else { format!("> {l}\n") }).collect();
    Start {
        to: join(&to),
        cc: join(&cc),
        subject: titled("Re:", &mail.subject),
        quote: Some(format!("On {}, {} wrote:\n{}", day_line(mail.date), mail.from.label(), quote.trim_end())),
        in_reply_to: Some(mail.message_id.clone()).filter(|id| !id.is_empty()),
        references,
        ..Default::default()
    }
}

pub struct Compose {
    kind: Kind,
    to: Entity<InputState>,
    cc: Entity<InputState>,
    bcc: Entity<InputState>,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
    copies: bool,
    quote: Option<String>,
    quoted: bool,
    in_reply_to: Option<String>,
    references: Vec<String>,
    files: Vec<Attachment>,
    draft: Option<(String, Id)>,
    /// As it was opened: an untouched message is not worth a draft.
    first: String,
    error: Option<&'static str>,
}

impl Compose {
    pub fn new(kind: Kind, start: Start, draft: Option<(String, Id)>, signature: &str, window: &mut Window, cx: &mut Context<Mail>) -> Self {
        let mut line = |placeholder: &'static str, value: &str| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value.to_owned()));
            cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { secondary: true, .. } => this.send(window, cx),
                InputEvent::PressEnter { .. } => this.accept_person(input, None, window, cx),
                InputEvent::Change | InputEvent::Focus | InputEvent::Blur => cx.notify(),
            })
            .detach();
            input
        };
        let (to, cc, bcc) = (line("", &start.to), line("", &start.cc), line("", &start.bcc));
        let subject = line("Subject", &start.subject);
        let signed = if draft.is_none() && !signature.trim().is_empty() { format!("{}\n\n{}", start.body, signature.trim_end()) } else { start.body.clone() };
        let body = cx.new(|cx| TextareaState::new(window, cx).placeholder("Write your message").default_value(signed));
        cx.subscribe_in(&body, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { secondary: true, .. }) {
                this.send(window, cx);
            }
        })
        .detach();
        if start.to.is_empty() {
            to.update(cx, |i, cx| i.focus(window, cx));
        } else {
            body.update(cx, |i, cx| {
                i.set_cursor_position(gpui_kit::component::input::Position::new(0, 0), window, cx);
                i.focus(window, cx);
            });
        }
        let mut this = Self {
            kind,
            copies: !start.cc.is_empty() || !start.bcc.is_empty(),
            to,
            cc,
            bcc,
            subject,
            body,
            quoted: start.quote.is_some(),
            quote: start.quote,
            in_reply_to: start.in_reply_to,
            references: start.references,
            files: start.files,
            draft,
            first: String::new(),
            error: None,
        };
        this.first = this.state(cx);
        this
    }

    fn state(&self, cx: &App) -> String {
        let mut state = [&self.to, &self.cc, &self.bcc, &self.subject].map(|i| i.read(cx).value().to_string()).join("\n");
        state += &self.body.read(cx).value();
        state += &self.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join("\n");
        state
    }

    fn outgoing(&self, sent: Option<String>, cx: &App) -> Outgoing {
        let value = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let mut body = self.body.read(cx).value().to_string();
        if let Some(quote) = self.quote.as_ref().filter(|_| self.quoted) {
            body = format!("{}\n\n{quote}\n", body.trim_end());
        }
        Outgoing {
            to: value(&self.to),
            cc: value(&self.cc),
            bcc: value(&self.bcc),
            subject: value(&self.subject).trim().into(),
            body,
            attachments: self.files.clone(),
            in_reply_to: self.in_reply_to.clone(),
            references: self.references.clone(),
            sent,
            draft: self.draft.clone(),
        }
    }
}

pub struct Leaving {
    compose: Compose,
    mail: Outgoing,
    /// Names the wait it belongs to.
    pub number: u64,
}

/// The address being written, after the last comma.
fn last(text: &str) -> &str {
    text.rsplit([',', ';']).next().unwrap_or_default().trim()
}

fn suggest<'a>(people: &'a [Person], text: &str) -> Vec<&'a Person> {
    let word = last(text).to_lowercase();
    if word.is_empty() || people.iter().any(|p| p.to_string().to_lowercase() == word || p.address.to_lowercase() == word) {
        return Vec::new();
    }
    people.iter().filter(|p| p.address.to_lowercase().contains(&word) || p.name.to_lowercase().contains(&word)).take(5).collect()
}

impl Mail {
    pub fn write(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let start = match self.opened.as_ref().and_then(|o| o.message.as_ref()) {
            Some(message) if kind != Kind::New => start(kind, message, &self.address()),
            _ if kind != Kind::New => return,
            _ => Start::default(),
        };
        self.open_compose(kind, start, None, window, cx);
    }

    pub fn open_compose(&mut self, kind: Kind, start: Start, draft: Option<(String, Id)>, window: &mut Window, cx: &mut Context<Self>) {
        self.put_away(cx);
        let signature = self.account.as_ref().map(|a| a.settings().signature.clone()).unwrap_or_default();
        self.compose = Some(Compose::new(kind, start, draft, &signature, window, cx));
        self.menu = None;
        cx.notify();
    }

    /// Closes what is being written. What is worth keeping goes to Drafts.
    pub fn put_away(&mut self, cx: &mut Context<Self>) {
        let Some(compose) = self.compose.take() else { return };
        if compose.state(cx) != compose.first {
            self.save_draft(compose, cx);
        }
        cx.notify();
    }

    fn save_draft(&mut self, compose: Compose, cx: &mut Context<Self>) {
        let folder = self.folder_for(Role::Drafts);
        let draft = Box::new(compose.outgoing(None, cx));
        let open = folder == self.folder;
        self.say("Saving the draft…", cx);
        self.closing += 1;
        self.ask(Action::SaveDraft { folder, draft }, cx, move |this, result, cx| {
            this.closing -= 1;
            match result {
                Ok(_) => {
                    this.say("Saved in Drafts.", cx);
                    if open {
                        this.reload(cx);
                    }
                }
                Err(why) => {
                    // Still here, and not lost.
                    if this.compose.is_none() {
                        this.compose = Some(compose);
                    }
                    this.fail(why);
                }
            }
            this.leave(cx);
        });
    }

    pub fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(compose) = self.compose.take() else { return };
        if compose.state(cx) != compose.first {
            self.say("Discarded.", cx);
            if let Some(notice) = &mut self.notice {
                notice.undo = Some(Undo::Compose(Box::new(compose)));
            }
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sent = Some(self.folder_for(Role::Sent));
        let Some(compose) = &mut self.compose else { return };
        let mail = compose.outgoing(sent, cx);
        let none = [&mail.to, &mail.cc, &mail.bcc].iter().all(|l| l.trim().is_empty());
        compose.error = if none {
            Some("Add at least one recipient.")
        } else if ![&mail.to, &mail.cc, &mail.bcc].iter().all(|l| valid_people(l)) {
            Some("One of the addresses is not complete.")
        } else {
            None
        };
        if compose.error.is_some() {
            return cx.notify();
        }
        self.flush(cx);
        self.leavings += 1;
        let number = self.leavings;
        self.leaving = Some(Leaving { compose: self.compose.take().unwrap(), mail, number });
        self.notice = Some(Notice { undo: Some(Undo::Send), ..Notice::new("Sending…") });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REGRET).await;
            let _ = this.update(cx, |this, cx| {
                if this.leaving.as_ref().is_some_and(|l| l.number == number) {
                    this.flush(cx);
                }
            });
        })
        .detach();
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Sends what waits, now.
    pub fn flush(&mut self, cx: &mut Context<Self>) {
        let (Some(Leaving { compose, mail, .. }), Some(account)) = (self.leaving.take(), self.account.clone()) else { return };
        let answered = mail.in_reply_to.clone();
        self.notice = Some(Notice::new("Sending…"));
        self.closing += 1;
        // Apart from the queue: a slow server does not stop the reading.
        let job = cx.background_executor().spawn(async move { account.run(Action::Send(Box::new(mail))) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.closing -= 1;
                match result {
                    Ok(Outcome::Sent { filed }) => {
                        this.say(if filed { "Sent." } else { "Sent. The copy for your Sent folder could not be saved." }, cx);
                        for row in this.rows.iter_mut().filter(|r| !r.message_id.is_empty() && Some(&r.message_id) == answered.as_ref()) {
                            row.answered = true;
                        }
                        if [Role::Sent, Role::Drafts].iter().any(|r| this.folder_for(*r) == this.folder) {
                            this.reload(cx);
                        }
                    }
                    Ok(_) => {}
                    Err(why) => {
                        // Nothing written is lost: it comes back, or waits in Drafts when something else is being written.
                        if this.compose.is_none() {
                            this.compose = Some(Compose { error: Some(why), ..compose });
                        } else {
                            this.save_draft(compose, cx);
                        }
                        this.fail(why);
                    }
                }
                this.leave(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn unsend(&mut self, cx: &mut Context<Self>) {
        if let Some(leaving) = self.leaving.take() {
            self.put_away(cx);
            self.compose = Some(leaving.compose);
            self.notice = None;
            cx.notify();
        }
    }

    pub fn attach(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let Some(compose) = &mut self.compose else { return };
        let already: usize = compose.files.iter().map(|f| f.bytes.len()).sum();
        let job = cx.background_executor().spawn(async move { read(paths, already) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(compose) = &mut this.compose {
                    compose.error = result.1;
                    compose.files.extend(result.0);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ask = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = match ask.await {
                Ok(Ok(paths)) => Ok(paths.unwrap_or_default()),
                // This desktop has no chooser of its own: Varco Files is one.
                _ => cx.background_executor().spawn(async { choose(Choice::Files, None) }).await,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(paths) => this.attach(paths, cx),
                    Err(_) => this.fail("No window to choose files could be opened. Drop them on the message instead."),
                }
                if let Some(compose) = &this.compose {
                    compose.body.update(cx, |b, cx| b.focus(window, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Takes the first suggestion, or the one pressed.
    fn accept_person(&mut self, input: &Entity<InputState>, person: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let text = input.read(cx).value().to_string();
        let compose = self.compose.as_ref();
        if !compose.is_some_and(|c| [&c.to, &c.cc, &c.bcc].contains(&input)) {
            if let Some(compose) = compose {
                compose.body.update(cx, |b, cx| b.focus(window, cx));
            }
            return;
        }
        let Some(person) = person.or_else(|| suggest(&self.people, &text).first().map(|p| p.to_string())) else { return };
        let before = &text[..text.rfind([',', ';']).map_or(0, |i| i + 1)];
        let whole = format!("{}{}{person}, ", before.trim_end(), if before.is_empty() { "" } else { " " });
        input.update(cx, |i, cx| {
            let end = whole.encode_utf16().count() as u32;
            i.set_value(whole, window, cx);
            i.set_cursor_position(gpui_kit::component::input::Position::new(0, end), window, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    pub fn compose_view(&self, compose: &Compose, p: &Palette, window: &Window, cx: &Context<Self>) -> AnyElement {
        let title = match compose.kind {
            Kind::New if compose.draft.is_some() => "Draft",
            Kind::New => "New message",
            Kind::Reply => "Reply",
            Kind::ReplyAll => "Reply to all",
            Kind::Forward => "Forward",
        };
        let line = |label: &'static str, input: &Entity<InputState>| {
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            let found = if focused && label != "Subject" { suggest(&self.people, &input.read(cx).value()) } else { Vec::new() };
            let rows: Vec<_> = found.iter().enumerate().map(|(i, person)| {
                let (whole, field) = (person.to_string(), input.clone());
                let hover = p.hover;
                div().id((label, i)).flex().items_center().gap(px(8.)).h(px(32.)).px(px(10.)).rounded(px(7.)).cursor_pointer()
                    .when(i == 0, |el| el.bg(p.hover)).hover(move |el| el.bg(hover))
                    .child(div().flex_none().child(person.label().to_owned()))
                    .when(!person.name.is_empty(), |el| el.child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(person.address.clone())))
                    // Before the field loses the keys.
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.accept_person(&field, Some(whole.clone()), window, cx);
                    }))
            }).collect();
            div().relative().flex().flex_none().items_center().h(px(40.)).px(px(20.)).border_b_1().border_color(p.line)
                .child(div().w(px(56.)).flex_none().text_color(p.muted).child(label))
                .child(div().flex_1().min_w_0().child(gpui_kit::component::input::Input::new(input).appearance(false).text_size(px(14.))))
                .when(!rows.is_empty(), |el| el.child(deferred(div().absolute().top(px(38.)).left(px(68.)).w(px(360.)).child(panel(p).p(px(5.)).children(rows))).with_priority(1)))
        };
        let files = (!compose.files.is_empty()).then(|| {
            div().flex().flex_none().flex_wrap().gap(px(8.)).px(px(20.)).pb(px(12.)).children(compose.files.iter().enumerate().map(|(i, file)| {
                div().flex().items_center().gap(px(8.)).h(px(32.)).pl(px(10.)).pr(px(4.)).rounded(px(8.)).border_1().border_color(p.line).bg(p.card)
                    .child(icon("paperclip", 14., p.muted))
                    .child(div().max_w(px(220.)).truncate().child(file.name.clone()))
                    .child(div().text_size(px(12.)).text_color(p.muted).child(crate::view::size_label(file.bytes.len())))
                    .child(small(("remove", i), "x", "Remove", p).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(compose) = this.compose.as_mut().filter(|c| i < c.files.len()) {
                            compose.files.remove(i);
                            compose.error = None;
                            cx.notify();
                        }
                    })))
            }))
        });
        div().id("compose").flex_1().min_w_0().h_full().flex().flex_col().bg(p.card)
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| this.attach(files.paths().to_vec(), cx)))
            .child(div().flex().flex_none().items_center().h(px(52.)).pl(px(20.)).pr(px(12.)).gap(px(8.)).border_b_1().border_color(p.line)
                .child(div().flex_1().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(tool("close-compose", "x", "Close and keep in Drafts (Esc)", true, p).on_click(cx.listener(|this, _, window, cx| {
                    this.put_away(cx);
                    this.focus.focus(window, cx);
                }))))
            .child(line("To", &compose.to).when(!compose.copies, |el| el.child(
                reachable(div().id("copies"), p).flex_none().cursor_pointer().text_size(px(13.)).text_color(p.muted).child("Cc Bcc").on_click(cx.listener(|this, _, window, cx| {
                    if let Some(compose) = &mut this.compose {
                        compose.copies = true;
                        compose.cc.update(cx, |i, cx| i.focus(window, cx));
                        cx.notify();
                    }
                })))))
            .when(compose.copies, |el| el.child(line("Cc", &compose.cc)).child(line("Bcc", &compose.bcc)))
            .child(line("Subject", &compose.subject))
            .child(div().flex_1().min_h_0().px(px(10.)).py(px(10.)).child(Textarea::new(&compose.body).appearance(false).text_size(px(14.)).h(relative(1.))))
            .when(compose.quote.is_some(), |el| {
                let on = compose.quoted;
                el.child(div().flex().flex_none().px(px(20.)).pb(px(12.)).child(
                    reachable(div().id("quote"), p).flex().items_center().gap(px(8.)).cursor_pointer().text_size(px(13.)).text_color(p.muted)
                        .child(div().flex().items_center().justify_center().size(px(16.)).rounded(px(4.)).border_1().border_color(if on { p.accent } else { p.faint })
                            .when(on, |el| el.bg(p.accent).child(icon("check", 11., p.on_accent))))
                        .child(if compose.kind == Kind::Forward { "Include the forwarded message" } else { "Include the message you are answering" })
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(compose) = &mut this.compose {
                                compose.quoted = !compose.quoted;
                                cx.notify();
                            }
                        }))))
            })
            .children(files)
            .children(compose.error.map(|why| div().flex_none().px(px(20.)).pb(px(10.)).text_color(p.danger).child(why)))
            .child(div().flex().flex_none().items_center().gap(px(8.)).h(px(56.)).px(px(20.)).border_t_1().border_color(p.line)
                .child(button("send", "Send", true, p).tooltip(move |window, cx| tip_owned(keys("Ctrl+Enter"), window, cx)).on_click(cx.listener(|this, _, window, cx| this.send(window, cx))))
                .child(tool("attach", "paperclip", "Attach files, or drop them here", true, p).on_click(cx.listener(|this, _, window, cx| this.choose_files(window, cx))))
                .child(div().flex_1())
                .child(tool("discard", "trash", "Discard", true, p).on_click(cx.listener(|this, _, window, cx| this.discard(window, cx)))))
            .into_any_element()
    }
}

fn tip_owned(text: String, window: &mut Window, cx: &mut App) -> AnyView {
    gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
}

fn kind_of(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase().as_str() {
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "odt" => "application/vnd.oasis.opendocument.text",
        _ => "application/octet-stream",
    }
}

fn read(paths: Vec<std::path::PathBuf>, mut total: usize) -> (Vec<Attachment>, Option<&'static str>) {
    let mut files = Vec::new();
    for path in paths {
        let Ok(meta) = path.metadata() else { return (files, Some("One of the files cannot be read.")) };
        if !meta.is_file() {
            return (files, Some("Only files can be attached. Compress a folder first."));
        }
        // Known before reading: a film would fill the memory.
        total = total.saturating_add(meta.len() as usize);
        if total > MAX_ATTACHED {
            return (files, Some("The attachments are too large to send. The limit is 18 MB in all."));
        }
        let Ok(bytes) = std::fs::read(&path) else { return (files, Some("One of the files cannot be read.")) };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        files.push(Attachment { name, kind: kind_of(&path).into(), bytes: bytes.into() });
    }
    (files, None)
}

#[cfg(test)]
mod tests {
    use super::{Attachment, Kind, MAX_ATTACHED, Message, Person, read, start, suggest};

    fn person(name: &str, address: &str) -> Person {
        Person { name: name.into(), address: address.into() }
    }

    fn message() -> Message {
        Message {
            from: person("Ada", "ada@example.org"),
            to: vec![person("Me", "ME@example.com"), person("Bob", "bob@example.org")],
            cc: vec![person("", "carl@example.org"), person("Ada", "ada@example.org")],
            subject: "Lunch".into(),
            message_id: "one@example.org".into(),
            references: vec!["zero@example.org".into()],
            plain: "Shall we?\n> earlier\n".into(),
            attachments: vec![Attachment { name: "menu.pdf".into(), kind: "application/pdf".into(), bytes: b"x"[..].into() }],
            ..Default::default()
        }
    }

    #[test]
    fn answers_go_to_the_right_people() {
        let mail = message();
        let one = start(Kind::Reply, &mail, "me@example.com");
        assert_eq!((one.to.as_str(), one.cc.as_str(), one.subject.as_str()), ("Ada <ada@example.org>", "", "Re: Lunch"));
        assert!(one.files.is_empty() && one.quote.unwrap().ends_with("Ada wrote:\n> Shall we?\n>> earlier"));
        assert_eq!(one.references, ["zero@example.org", "one@example.org"]);
        let all = start(Kind::ReplyAll, &mail, "me@example.com");
        assert_eq!(all.cc, "Bob <bob@example.org>, carl@example.org");
        let list = Message { reply_to: vec![person("", "list@example.org")], subject: "RE: Lunch".into(), ..message() };
        assert_eq!((start(Kind::Reply, &list, "me@example.com").to.as_str(), start(Kind::Reply, &list, "me@example.com").subject.as_str()), ("list@example.org", "RE: Lunch"));
        // One's own, from Sent.
        assert_eq!(start(Kind::Reply, &mail, "ada@example.org").to, "Me <ME@example.com>, Bob <bob@example.org>");
        let on = start(Kind::Forward, &mail, "me@example.com");
        assert_eq!((on.to.as_str(), on.subject.as_str(), on.files.len(), on.in_reply_to), ("", "Fwd: Lunch", 1, None));
    }

    #[test]
    fn suggestions_follow_the_word_being_written() {
        let people = [person("Ada Rossi", "ada@example.org"), person("", "adam@example.org")];
        assert_eq!(suggest(&people, "bob@example.org, ad").len(), 2);
        assert_eq!(suggest(&people, "ross")[0].address, "ada@example.org");
        assert!(suggest(&people, "").is_empty() && suggest(&people, "Ada Rossi <ada@example.org>, ").is_empty() && suggest(&people, "ada@example.org").is_empty());
    }

    #[test]
    fn files_are_read_up_to_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Note.TXT");
        std::fs::write(&file, "hello").unwrap();
        let (files, why) = read(vec![file.clone()], 0);
        assert_eq!((files[0].name.as_str(), files[0].kind.as_str(), &files[0].bytes[..], why), ("Note.TXT", "text/plain", &b"hello"[..], None));
        assert!(read(vec![dir.path().into()], 0).1.is_some());
        assert!(read(vec![file], MAX_ATTACHED).0.is_empty());
    }
}
