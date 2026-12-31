//! Writing a message, beside the list it may answer.
use crate::{Mail, Notice, Page, Undo, day_line};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Duration;
use varco_documents::choose::{Choice, choose};
use varco_mail_core::{Action, Attachment, Id, MAX_ATTACHED, Message, Outcome, Outgoing, Person, Role, valid_people};
use varco_ui::controls::{button, checkbox, icon, panel, plain, reachable, small, tip, tool};
use varco_ui::theme::{Palette, size as sizes};
use varco_ui::titlebar;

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
    /// A draft with more than plain text says.
    pub formatted: bool,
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
    /// Names it, for what comes back to it later.
    number: u64,
    /// The account it was written with.
    pub from: String,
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
    /// Files on their way in.
    reading: usize,
    formatted: bool,
    draft: Option<(String, Id)>,
    /// As it was opened: an untouched message is not worth a draft.
    first: String,
    error: Option<&'static str>,
}

impl Compose {
    pub fn new(number: u64, kind: Kind, start: Start, draft: Option<(String, Id)>, from: String, signature: &str, window: &mut Window, cx: &mut Context<Mail>) -> Self {
        let mut line = |value: &str| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value.to_owned()));
            cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { secondary: true, .. } => this.send(window, cx),
                InputEvent::PressEnter { .. } => this.accept_person(input, None, true, window, cx),
                // Tab goes on to the next line with the one that was first.
                InputEvent::Blur if window.last_input_was_keyboard() => this.accept_person(input, None, false, window, cx),
                InputEvent::Change | InputEvent::Focus | InputEvent::Blur => cx.notify(),
            })
            .detach();
            input
        };
        let (to, cc, bcc) = (line(&start.to), line(&start.cc), line(&start.bcc));
        let subject = line(&start.subject);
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
            number,
            from,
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
            reading: 0,
            formatted: start.formatted,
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
            // The formatted one is not replaced by its plain text.
            draft: self.draft.clone().filter(|_| !self.formatted),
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

/// None once the address is whole: Enter would put someone else in its place.
fn suggest<'a>(people: &'a [Person], text: &str) -> Vec<&'a Person> {
    let word = last(text).to_lowercase();
    let whole = word.rsplit_once('@').is_some_and(|(_, place)| place.contains('.')) && valid_people(&word);
    if word.is_empty() || whole || people.iter().any(|p| p.to_string().to_lowercase() == word || p.address.to_lowercase() == word) {
        return Vec::new();
    }
    people.iter().filter(|p| p.address.to_lowercase().contains(&word) || p.name.to_lowercase().contains(&word)).take(5).collect()
}

/// A field of recipients as the names in it, and whether each can be written to.
fn recipients(text: &str) -> Vec<(String, bool)> {
    let mut quoted = false;
    let pieces = text.split(|c| {
        quoted ^= c == '"';
        !quoted && matches!(c, ',' | ';')
    });
    pieces.map(str::trim).filter(|piece| !piece.is_empty()).map(|piece| {
        let name = piece.split_once('<').map_or("", |(name, _)| name.trim().trim_matches('"').trim());
        (if name.is_empty() { piece.trim_matches(['<', '>']).to_owned() } else { name.to_owned() }, valid_people(piece))
    }).collect()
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
        self.composes += 1;
        self.compose = Some(Compose::new(self.composes, kind, start, draft, self.address(), &signature, window, cx));
        self.drawer = false;
        cx.notify();
    }

    /// Closes what is being written. What is worth keeping goes to Drafts.
    pub fn put_away(&mut self, cx: &mut Context<Self>) {
        let Some(mut compose) = self.compose.take() else { return };
        if compose.state(cx) != compose.first {
            compose.reading = 0;
            self.save_draft(compose, cx);
        }
        cx.notify();
    }

    /// All that is written here and nowhere else.
    pub fn unsaved(&self, cx: &App) -> String {
        let open = self.compose.as_ref().filter(|c| c.state(cx) != c.first);
        open.into_iter().chain(&self.kept).map(|c| c.state(cx)).collect::<Vec<_>>().join("\n")
    }

    /// What could not leave opens again. When its account is not the open one, or something else is being written,
    /// it waits aside.
    fn bring_back(&mut self, compose: Compose, why: &'static str, cx: &mut Context<Self>) {
        let (quitting, staying) = (std::mem::take(&mut self.quitting), self.signing_out.take().is_some());
        let compose = Compose { error: Some(why), ..compose };
        let mut text = why.to_owned();
        if self.compose.is_none() && self.page == Page::Mail && compose.from.eq_ignore_ascii_case(&self.address()) {
            self.compose = Some(compose);
            self.fail(why);
        } else {
            text = format!("A message from {} could not leave. {why}", compose.from);
            self.kept.push(compose);
            self.offer(text.clone());
        }
        if staying {
            text += " You are still signed in.";
        }
        if quitting {
            text += " Close again to leave without it.";
            self.asked = Some(self.unsaved(cx));
        }
        if let Some(notice) = &mut self.notice {
            notice.text = text.into();
        }
    }

    fn save_draft(&mut self, compose: Compose, cx: &mut Context<Self>) {
        let folder = self.folder_for(Role::Drafts);
        let draft = Box::new(compose.outgoing(None, cx));
        let (into, epoch) = (folder.clone(), self.epoch);
        self.say("Saving the draft…", cx);
        self.closing += 1;
        self.ask_anyway(Action::SaveDraft { folder, draft }, cx, move |this, result, cx| {
            this.closing -= 1;
            match result {
                Ok(_) => {
                    this.say("Saved in Drafts.", cx);
                    if this.epoch == epoch && this.folder == into {
                        this.reload(cx);
                    }
                }
                Err(why) => this.bring_back(compose, why, cx),
            }
            this.leave(cx);
        });
    }

    pub fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut compose) = self.compose.take() else { return };
        compose.reading = 0;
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
        } else if compose.reading > 0 {
            Some("A file is still being added. Try again in a moment.")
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
                        if this.compose.is_some() && compose.from.eq_ignore_ascii_case(&this.address()) {
                            this.save_draft(compose, cx);
                            this.fail(why);
                        } else {
                            this.bring_back(compose, why, cx);
                        }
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

    /// To the message they were chosen for, which may be closed by now.
    fn attach(&mut self, to: u64, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        const CLOSED: &str = "The message is closed: the files were not attached.";
        if paths.is_empty() {
            return;
        }
        cx.notify();
        let Some(compose) = self.compose.as_mut().filter(|c| c.number == to) else { return self.fail(CLOSED) };
        compose.reading += 1;
        let already: usize = compose.files.iter().map(|f| f.bytes.len()).sum();
        let job = cx.background_executor().spawn(async move { read(paths, already) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                match this.compose.as_mut().filter(|c| c.number == to) {
                    Some(compose) => {
                        compose.reading = compose.reading.saturating_sub(1);
                        compose.error = result.1;
                        compose.files.extend(result.0);
                    }
                    None => this.fail(CLOSED),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(to) = self.compose.as_ref().map(|c| c.number) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let mut answer = cx.background_executor().spawn(async { choose(Choice::Files, None) }).await;
            // Without Varco Files, the window of the desktop this runs on.
            if answer.is_err() && let Ok(ask) = cx.update(|_, cx| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) })) && let Ok(Ok(paths)) = ask.await {
                answer = Ok(paths.unwrap_or_default());
            }
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(paths) => this.attach(to, paths, cx),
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

    /// Takes the first suggestion, or the one pressed, and `stay`s there to write another.
    fn accept_person(&mut self, input: &Entity<InputState>, person: Option<String>, stay: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = input.read(cx).value().to_string();
        let compose = self.compose.as_ref();
        if !compose.is_some_and(|c| [&c.to, &c.cc, &c.bcc].contains(&input)) {
            if let Some(compose) = compose.filter(|_| stay) {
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
            if stay {
                i.set_cursor_position(gpui_kit::component::input::Position::new(0, end), window, cx);
                i.focus(window, cx);
            }
        });
        cx.notify();
    }

    /// How high the text is, to put what follows right under it. A long one takes what there is, and scrolls.
    fn text_height(&self, compose: &Compose, window: &Window, cx: &App) -> Option<Pixels> {
        let body = compose.body.read(cx);
        let (text, width) = (body.value(), body.input_bounds().size.width);
        if text.len() > 8000 || width <= px(0.) {
            return None;
        }
        let run = TextRun { len: text.len(), font: font(varco_ui::assets::FONT), color: black(), background_color: None, underline: None, strikethrough: None };
        let lines = window.text_system().shape_text(text, px(14.), &[run], Some(width), None).ok()?;
        let rows: usize = lines.iter().map(|line| line.wrap_boundaries().len() + 1).sum();
        // A line more, for the next one that is written.
        Some(px((rows + 1) as f32 * 22.))
    }

    pub fn compose_view(&self, compose: &Compose, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = compose.state(cx);
        let changed = state != compose.first;
        let saved = compose.draft.is_some();
        let height = self.text_height(compose, window, cx);
        let bar = titlebar::bar("compose-bar", window, cx).when(!self.single, |el| el.pl(px(20.)))
            .when(self.single, |el| el.child(tool("back", "arrow-left", if changed { "Keep in Drafts  Esc" } else { "Back  Esc" }, true, p).on_click(cx.listener(|this, _, window, cx| {
                this.put_away(cx);
                this.focus.focus(window, cx);
            }))))
            .child(button("send", "Send", true, p).mr(px(6.)).tooltip(tip("Send  Ctrl+Enter")).on_click(cx.listener(|this, _, window, cx| this.send(window, cx))))
            .child(tool("attach", "paperclip", "Attach files, or drop them here", true, p).on_click(cx.listener(|this, _, window, cx| this.choose_files(window, cx))))
            .child(tool("discard", "trash", "Discard", true, p).on_click(cx.listener(|this, _, window, cx| this.discard(window, cx))))
            .child(div().flex_1())
            .when(!self.single, |el| if changed {
                el.child(plain("keep", "Keep in Drafts", p).font_weight(FontWeight::NORMAL).text_color(p.muted).tooltip(tip("Close and keep in Drafts  Esc")).on_click(cx.listener(|this, _, window, cx| {
                    this.put_away(cx);
                    this.focus.focus(window, cx);
                })))
            } else {
                el.when(saved, |el| el.child(div().flex_none().px(px(8.)).text_size(px(sizes::SMALL)).text_color(p.muted).child("Saved in Drafts")))
            })
            .children(self.close_buttons(window, p, cx));
        let window = &*window;
        let line = |label: &'static str, input: &Entity<InputState>| {
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            let people = label != "Subject";
            let text = input.read(cx).value();
            let found = if focused && people { suggest(&self.people, &text) } else { Vec::new() };
            let rows: Vec<_> = found.iter().enumerate().map(|(i, person)| {
                let (whole, field) = (person.to_string(), input.clone());
                let hover = p.hover;
                div().id((label, i)).flex().items_center().gap(px(8.)).h(px(sizes::CONTROL)).px(px(10.)).rounded(px(sizes::RADIUS))
                    .map(|el| if i == 0 { el.bg(p.selected) } else { el.hover(move |el| el.bg(hover)) })
                    .child(div().flex_none().child(person.label().to_owned()))
                    .when(!person.name.is_empty(), |el| el.child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(person.address.clone())))
                    // Before the field loses the keys.
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.accept_person(&field, Some(whole.clone()), true, window, cx);
                    }))
            }).collect();
            let chosen = if people && !focused { recipients(&text) } else { Vec::new() };
            let value = if chosen.is_empty() {
                div().flex_1().min_w_0().ml(px(-12.)).child(Input::new(input).appearance(false).text_size(px(sizes::TEXT)))
            } else {
                // The names, until someone goes on writing there.
                let handle = input.read(cx).focus_handle(cx);
                let field = input.clone();
                div().flex_1().min_w_0().h_full().flex().items_center().gap(px(6.)).overflow_hidden().cursor_text().track_focus(&handle)
                    .children(chosen.into_iter().map(|(name, whole)| {
                        div().flex_initial().min_w(px(36.)).px(px(7.)).h(px(22.)).flex().items_center().rounded(px(4.)).bg(p.field).when(!whole, |el| el.text_color(p.danger)).child(div().min_w_0().truncate().child(name))
                    }))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        field.update(cx, |field, cx| {
                            let end = field.value().encode_utf16().count() as u32;
                            field.set_cursor_position(gpui_kit::component::input::Position::new(0, end), window, cx);
                            field.focus(window, cx);
                        });
                    })
            };
            div().relative().flex().flex_none().items_center().h(px(40.)).mx(px(28.)).border_b_1().border_color(p.line)
                .child(div().w(px(64.)).flex_none().text_color(p.muted).child(label))
                .child(value)
                .when(!rows.is_empty(), |el| el.child(deferred(div().absolute().top(px(38.)).left(px(54.)).w(px(340.)).max_w(relative(0.86)).child(panel(p).p(px(5.)).children(rows))).with_priority(1)))
        };
        let files = compose.files.iter().enumerate().map(|(i, file)| {
            div().flex().flex_none().items_center().gap(px(10.)).h(px(32.)).px(px(28.))
                .child(icon(crate::view::file_glyph(&file.kind, &file.name), 16., p.muted))
                .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(file.name.clone()))
                .child(div().flex_none().text_size(px(sizes::SMALL)).text_color(p.muted).child(crate::view::size_label(file.bytes.len())))
                .child(small(("remove", i), "x", "Remove", p).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(compose) = this.compose.as_mut().filter(|c| i < c.files.len()) {
                        compose.files.remove(i);
                        compose.error = None;
                        cx.notify();
                    }
                })))
        });
        let below = compose.body.clone();
        div().id("compose").flex_1().min_w_0().h_full().flex().flex_col()
            .on_drop(cx.listener({
                let to = compose.number;
                move |this, files: &ExternalPaths, _, cx| this.attach(to, files.paths().to_vec(), cx)
            }))
            .child(bar)
            .children(self.banner_view(p, cx).filter(|_| compose.error.is_none()))
            .child(line("To", &compose.to).when(!compose.copies, |el| el.child(
                reachable(div().id("copies"), p).flex_none().ml(px(8.)).px(px(6.)).mr(px(-6.)).h(px(24.)).flex().items_center().gap(px(8.)).rounded(px(4.)).text_color(p.muted).child("Cc").child("Bcc").on_click(cx.listener(|this, _, window, cx| {
                    if let Some(compose) = &mut this.compose {
                        compose.copies = true;
                        compose.cc.update(cx, |i, cx| i.focus(window, cx));
                        cx.notify();
                    }
                })))))
            .when(compose.copies, |el| el.child(line("Cc", &compose.cc)).child(line("Bcc", &compose.bcc)))
            .child(line("Subject", &compose.subject))
            .children(compose.error.map(|why| div().flex_none().flex().items_center().gap(px(8.)).px(px(28.)).pt(px(10.)).text_color(p.danger).child(icon("circle-alert", 16., p.danger)).child(why)))
            .child(div().min_h(px(66.)).max_w(px(776.)).px(px(16.)).mt(px(8.)).map(|el| match height {
                    Some(height) => el.flex_initial().h(height + px(16.)),
                    None => el.flex_1(),
                })
                .child(Textarea::new(&compose.body).appearance(false).text_size(px(14.)).line_height(px(22.)).h(relative(1.))))
            .children(files)
            .when(compose.quote.is_some(), |el| el.child(div().flex().flex_none().px(px(24.)).pt(px(2.)).child(
                checkbox("quote", if compose.kind == Kind::Forward { "Include the forwarded message" } else { "Include the message you are answering" }, compose.quoted, p)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(compose) = &mut this.compose {
                            compose.quoted = !compose.quoted;
                            cx.notify();
                        }
                    })))))
            .when(compose.formatted, |el| el.child(div().flex_none().px(px(28.)).py(px(8.)).text_size(px(sizes::SMALL)).text_color(p.muted)
                .child("This draft has formatting from another app, and Mail writes plain text. The formatted one stays in Drafts.")))
            // The rest of the page is the text's too.
            .when(height.is_some(), |el| el.child(div().id("below").flex_1().min_h(px(8.)).cursor_text().on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.prevent_default();
                below.update(cx, |body, cx| body.focus(window, cx));
            })))
            .into_any_element()
    }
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
    use super::{Attachment, Kind, MAX_ATTACHED, Message, Person, read, recipients, start, suggest};

    #[test]
    fn recipients_are_shown_by_their_names() {
        let shown = recipients("\"Vale, Robin\" <robin@example.org>, ada@example.org; <bo@example.org>, half@, ");
        assert_eq!(shown, [("Vale, Robin".to_owned(), true), ("ada@example.org".into(), true), ("bo@example.org".into(), true), ("half@".into(), false)]);
    }

    #[test]
    fn a_whole_address_is_not_taken_for_a_longer_one() {
        let people = [person("Joann", "joann@example.org")];
        assert!(suggest(&people, "ann@example.org").is_empty());
        assert_eq!(suggest(&people, "Ada <ada@example.org>, joann@ex").len(), 1);
    }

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

#[cfg(test)]
mod leaving {
    use super::{Kind, Mail, Start};
    use crate::Ask;
    use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
    use varco_mail_core::{Account, Settings, Submission};

    /// Of a server on this computer that does not answer.
    fn account(address: &str) -> Account {
        Account::new(Settings {
            address: address.into(),
            name: String::new(),
            username: String::new(),
            password: "invented".into(),
            imap: "127.0.0.1".into(),
            port: 1,
            smtp: "127.0.0.1".into(),
            smtp_port: 1,
            submission: Submission::Tls465,
            signature: String::new(),
        })
        .unwrap()
    }

    fn window(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Mail>) {
        cx.executor().allow_parking();
        let opened = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| cx.new(|cx| Mail::new(window, cx))).unwrap()
        });
        settle(cx);
        opened
    }

    /// The servers refuse at once, on threads of their own.
    fn settle(cx: &mut TestAppContext) {
        for _ in 0..40 {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_message_that_could_not_leave_is_not_taken_by_another_account(cx: &mut TestAppContext) {
        let (window, mail) = window(cx);
        cx.update_window(window, |_, window, cx| {
            mail.update(cx, |mail, cx| {
                mail.open_account(account("one@example.org"), window, cx);
                let start = Start { to: "ada@example.org".into(), subject: "From one".into(), ..Default::default() };
                mail.open_compose(Kind::New, start, None, window, cx);
                mail.send(window, cx);
                assert!(mail.leaving.is_some());
                mail.open_account(account("two@example.org"), window, cx);
            })
        })
        .unwrap();
        settle(cx);
        mail.read_with(cx, |mail, _| assert!(mail.compose.is_none() || mail.address() == "one@example.org", "it would now leave from {}", mail.address()));
        // It waits aside, comes back with its account, and holds the window until the person was told.
        assert!(mail.read_with(cx, |mail, _| mail.kept.len() == 1 && mail.closing == 0));
        cx.update_window(window, |_, window, cx| mail.update(cx, |mail, cx| {
            assert!(!mail.may_close(cx) && mail.may_close(cx), "the window closes when asked twice, not at once");
            mail.open_account(account("one@example.org"), window, cx);
            assert_eq!(mail.compose.as_ref().map(|c| c.subject.read(cx).value().to_string()).as_deref(), Some("From one"));
        }))
        .unwrap();
    }

    /// Signs out with a draft that no server takes.
    fn sign_out(window: AnyWindowHandle, mail: &Entity<Mail>, cx: &mut TestAppContext) {
        cx.update_window(window, |_, window, cx| {
            mail.update(cx, |mail, cx| {
                mail.vault.put(account("one@example.org").settings().clone());
                mail.open_account(account("one@example.org"), window, cx);
                mail.open_compose(Kind::New, Start::default(), None, window, cx);
                let body = mail.compose.as_ref().unwrap().body.clone();
                body.update(cx, |body, cx| body.set_value("two pages of text", window, cx));
                mail.question = Some(Ask::SignOut);
                mail.confirm(window, cx);
            })
        })
        .unwrap();
        settle(cx);
    }

    #[gpui_kit::test]
    fn a_draft_that_could_not_be_saved_at_the_sign_out_is_said(cx: &mut TestAppContext) {
        let (window, mail) = window(cx);
        sign_out(window, &mail, cx);
        mail.read_with(cx, |mail, _| {
            assert!(mail.compose.is_some() && mail.notice.as_ref().is_some_and(|n| n.error), "the draft was not saved and nothing says so");
            assert_eq!(mail.address(), "one@example.org", "the account goes only once the draft is safe");
        });
    }

    #[gpui_kit::test]
    fn the_window_closes_after_a_sign_out_with_something_half_written(cx: &mut TestAppContext) {
        let (window, mail) = window(cx);
        sign_out(window, &mail, cx);
        // The first time it tries to save the draft again, and says that closing once more loses it.
        cx.update(|cx| mail.update(cx, |mail, cx| assert!(!mail.may_close(cx))));
        settle(cx);
        cx.update(|cx| mail.update(cx, |mail, cx| assert!(mail.may_close(cx), "the window does not close any more")));
    }

    #[gpui_kit::test]
    fn files_are_attached_to_the_message_they_were_chosen_for(cx: &mut TestAppContext) {
        let (window, mail) = window(cx);
        let file = tempfile::NamedTempFile::new().unwrap();
        cx.update_window(window, |_, window, cx| {
            mail.update(cx, |mail, cx| {
                mail.open_account(account("one@example.org"), window, cx);
                mail.open_compose(Kind::New, Start::default(), None, window, cx);
                let first = mail.compose.as_ref().unwrap().number;
                mail.open_compose(Kind::New, Start::default(), None, window, cx);
                mail.attach(first, vec![file.path().into()], cx);
            })
        })
        .unwrap();
        settle(cx);
        mail.read_with(cx, |mail, _| assert!(mail.compose.as_ref().unwrap().files.is_empty() && mail.notice.as_ref().is_some_and(|n| n.error)));
    }
}
