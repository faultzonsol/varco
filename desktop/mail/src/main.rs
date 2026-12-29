use gpui_kit::{
    component::input::{InputEvent, InputState, Textarea, TextareaState},
    prelude::FluentBuilder as _,
    *,
};
use std::sync::Arc;
use varco_mail_core::{Account, Action, Inbox, Outcome, Submission};
use varco_ui::{
    controls::{button, field, icon, tool},
    theme::{self, Palette},
    titlebar,
};

const TITLE: &str = "Varco Mail";

struct Setup {
    email: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    imap: Entity<InputState>,
    port: Entity<InputState>,
    smtp: Entity<InputState>,
    mode: Submission,
}

struct Draft {
    to: Entity<InputState>,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
}

struct Mail {
    setup: Option<Setup>,
    account: Option<Arc<Account>>,
    address: String,
    draft: Option<Draft>,
    inbox: Inbox,
    current: Option<usize>,
    text: SharedString,
    search: Entity<InputState>,
    busy: bool,
    status: Option<&'static str>,
    error: Option<&'static str>,
}

impl Mail {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search this page"));
        cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify()
            }
        })
        .detach();
        let setup = Setup {
            email: cx.new(|cx| InputState::new(w, cx).placeholder("you@example.com")),
            username: cx.new(|cx| InputState::new(w, cx).placeholder("Defaults to email address")),
            password: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("Password or app password")
                    .masked(true)
            }),
            imap: cx.new(|cx| InputState::new(w, cx).placeholder("imap.example.com")),
            port: cx.new(|cx| InputState::new(w, cx).default_value("993")),
            smtp: cx.new(|cx| InputState::new(w, cx).placeholder("smtp.example.com")),
            mode: Submission::StartTls587,
        };
        setup.email.update(cx, |a, cx| a.focus(w, cx));
        Self {
            setup: Some(setup),
            account: None,
            address: String::new(),
            draft: None,
            inbox: Inbox {
                offset: 0,
                total: 0,
                rows: Vec::new(),
            },
            current: None,
            text: "".into(),
            search,
            busy: false,
            status: None,
            error: None,
        }
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(s) = &self.setup else { return };
        let val = |input: &Entity<InputState>| input.read(cx).value().to_string();
        self.address = val(&s.email).trim().to_owned();
        match Account::new(
            &self.address,
            &val(&s.username),
            val(&s.password),
            &val(&s.imap),
            &val(&s.port),
            &val(&s.smtp),
            s.mode,
        ) {
            Ok(a) => {
                self.account = Some(Arc::new(a));
                self.run(Action::List(0), cx)
            }
            Err(e) => {
                self.error = Some(e);
                cx.notify()
            }
        }
    }

    fn run(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(account) = self.account.clone() else {
            return;
        };
        self.busy = true;
        self.error = None;
        self.status = Some(match action {
            Action::Send { .. } => "Sending via SMTP…",
            _ => "Syncing with IMAP…",
        });
        cx.notify();
        let job = cx
            .background_executor()
            .spawn(async move { account.run(action) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.status = None;
                match result {
                    Ok(Outcome::Loaded(inbox)) => {
                        this.setup = None;
                        this.current = None;
                        this.text = "".into();
                        this.inbox = inbox;
                    }
                    Ok(Outcome::Sent) => {
                        this.draft = None;
                        this.status = Some("Message accepted by the SMTP server.")
                    }
                    Ok(value) => {
                        if let Some(i) = this.current {
                            let row = &mut this.inbox.rows[i];
                            match value {
                                Outcome::Body(body) => {
                                    row.seen = true;
                                    this.text = if body.trim().is_empty() {
                                        "No text in this message.".into()
                                    } else {
                                        body.into()
                                    };
                                }
                                Outcome::Seen(v) => row.seen = v,
                                Outcome::Star(v) => row.starred = v,
                                _ => unreachable!(),
                            }
                        }
                    }
                    Err(e) => {
                        if this.setup.is_some() {
                            this.account = None;
                        }
                        this.error = Some(e)
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn compose(&mut self, reply: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (to, subject) =
            if let Some(row) = self.current.filter(|_| reply).map(|i| &self.inbox.rows[i]) {
                (
                    row.reply_to.clone(),
                    if row.subject.to_lowercase().starts_with("re:") {
                        row.subject.clone()
                    } else {
                        format!("Re: {}", row.subject)
                    },
                )
            } else {
                (String::new(), String::new())
            };
        let draft = Draft {
            to: cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(to)
                    .placeholder("Recipient address")
            }),
            subject: cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(subject)
                    .placeholder("Subject")
            }),
            body: cx.new(|cx| {
                TextareaState::new(w, cx)
                    .placeholder("Write a message…")
                    .rows(10)
            }),
        };
        draft.to.update(cx, |a, cx| a.focus(w, cx));
        self.draft = Some(draft);
        self.status = None;
        self.error = None;
        cx.notify()
    }

    fn setup_view(&self, s: &Setup, p: Palette, cx: &Context<Self>) -> Div {
        let input = |label: &'static str, a: &Entity<InputState>| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                )
                .child(field(a, None, false, &p))
        };
        let mode = |key: &'static str, label: &'static str, mode| {
            button(key, label, s.mode == mode, &p).on_click(cx.listener(move |this, _, _, cx| {
                if !this.busy
                    && let Some(s) = &mut this.setup
                {
                    s.mode = mode;
                    cx.notify()
                }
            }))
        };
        let line = || div().flex().items_end().gap(px(14.));
        let card =
            div()
                .w(px(612.))
                .flex()
                .flex_col()
                .gap(px(17.))
                .bg(p.card)
                .border_1()
                .border_color(p.line)
                .rounded(px(16.))
                .p(px(26.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .child(
                            div()
                                .size(px(44.))
                                .rounded(px(12.))
                                .bg(p.wash)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("mail", 25., p.accent)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(21.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Add an email account"),
                                )
                                .child(
                                    div()
                                        .text_color(p.muted)
                                        .child("Use the mail server settings from your provider."),
                                ),
                        ),
                )
                .child(
                    line()
                        .child(input("Email address", &s.email))
                        .child(input("Username (optional)", &s.username)),
                )
                .child(line().child(input("Password for both servers", &s.password)))
                .child(div().h(px(1.)).bg(p.line))
                .child(
                    line()
                        .child(input("Incoming mail · IMAP over TLS", &s.imap))
                        .child(div().w(px(108.)).child(input("Port", &s.port))),
                )
                .child(
                    line()
                        .child(input("Outgoing mail · SMTP", &s.smtp))
                        .child(mode("starttls", "587 · STARTTLS", Submission::StartTls587))
                        .child(mode("tls", "465 · TLS", Submission::Tls465)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .pt(px(6.))
                        .gap(px(9.))
                        .child(icon("lock", 15., p.muted))
                        .child(div().flex_1().text_size(px(13.)).text_color(p.muted).child(
                            "Your settings stay in memory until you sign out or close Mail.",
                        ))
                        .child(
                            button("connect", "Open inbox", true, &p)
                                .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                        ),
                );
        div().flex_1().min_h_0().child(
            div().id("setup").size_full().overflow_y_scroll().child(
                div()
                    .min_h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(14.))
                    .child(card),
            ),
        )
    }

    fn draft_view(&self, d: &Draft, p: Palette, cx: &Context<Self>) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(20.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("New message"),
            )
            .child(format!("From   {}", self.address))
            .child(field(&d.to, Some("mail"), false, &p))
            .child(field(&d.subject, None, false, &p))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(Textarea::new(&d.body).h(relative(1.))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(button("send", "Send", true, &p).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(d) = &this.draft {
                                this.run(
                                    Action::Send {
                                        to: d.to.read(cx).value().to_string(),
                                        subject: d.subject.read(cx).value().to_string(),
                                        body: d.body.read(cx).value().to_string(),
                                    },
                                    cx,
                                );
                            }
                        },
                    )))
                    .child(button("cancel", "Discard", false, &p).on_click(cx.listener(
                        |this, _, _, cx| {
                            if !this.busy {
                                this.draft = None;
                                this.error = None;
                                cx.notify()
                            }
                        },
                    ))),
            )
    }

    fn inbox_view(&self, p: Palette, cx: &Context<Self>) -> Div {
        let q = self.search.read(cx).value().trim().to_lowercase();
        let mut list = div()
            .id(("messages", self.inbox.offset as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut count = 0;
        for (i, row) in self.inbox.rows.iter().enumerate() {
            if !q.is_empty()
                && !row.sender.to_lowercase().contains(&q)
                && !row.subject.to_lowercase().contains(&q)
            {
                continue;
            }
            count += 1;
            list = list.child(
                div()
                    .id(("row", i))
                    .cursor_pointer()
                    .border_b_1()
                    .border_color(p.line)
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .hover(move |s| s.bg(p.hover))
                    .when(self.current == Some(i), |el| el.bg(p.wash))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .items_center()
                            .when(row.starred, |el| {
                                el.child(icon("star-filled", 14., p.warning))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .child(row.sender.clone())
                                    .when(!row.seen, |el| {
                                        el.text_color(p.accent).font_weight(FontWeight::SEMIBOLD)
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.muted)
                            .truncate()
                            .child(row.subject.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.busy
                            && let Some(h) = this.inbox.rows.get(i)
                        {
                            this.current = Some(i);
                            this.text = "".into();
                            this.run(h.read(), cx)
                        }
                    })),
            );
        }
        if count == 0 {
            list = list.child(div().p(px(14.)).text_color(p.muted).child(
                if self.inbox.total == 0 {
                    "Your inbox is empty."
                } else {
                    "No matches on this page."
                },
            ));
        }
        let mut pages = div().p(px(10.)).flex().gap(px(8.));
        for (key, label, page) in [
            ("newer", "Newer", self.inbox.newer()),
            ("older", "Older", self.inbox.older()),
        ] {
            if let Some(offset) = page {
                pages = pages.child(button(key, label, false, &p).on_click(cx.listener(
                    move |this, _, w, cx| {
                        if !this.busy {
                            this.search
                                .update(cx, |field, cx| field.set_value("", w, cx));
                            this.run(Action::List(offset), cx)
                        }
                    },
                )))
            }
        }
        let mut detail = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(10.))
            .p(px(18.))
            .bg(p.card);
        if let Some(i) = self.current {
            let row = &self.inbox.rows[i];
            let (id, seen, starred) = (row.id, row.seen, row.starred);
            detail = detail
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(18.))
                        .truncate()
                        .child(row.subject.clone()),
                )
                .child(div().truncate().child(row.sender.clone()))
                .child(div().text_color(p.muted).child(row.date.clone()))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            button("reply", "Reply", true, &p)
                                .on_click(cx.listener(|this, _, w, cx| this.compose(true, w, cx))),
                        )
                        .child(
                            button(
                                "read",
                                if seen { "Mark unread" } else { "Mark read" },
                                false,
                                &p,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.run(Action::Seen(id, !seen), cx),
                            )),
                        )
                        .child(
                            button("star", if starred { "Unstar" } else { "Star" }, false, &p)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.run(Action::Star(id, !starred), cx)
                                })),
                        ),
                )
                .child(
                    div()
                        .id(("body", i))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(self.text.clone()),
                );
        } else {
            detail = detail
                .items_center()
                .justify_center()
                .text_color(p.muted)
                .child(icon("mail", 34., p.muted))
                .child("Select a message");
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .p(px(12.))
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Inbox · {}", self.inbox.total)),
                    )
                    .child(
                        tool("reload", "rotate-cw", "Refresh inbox", !self.busy, &p)
                            .on_click(cx.listener(|this, _, _, cx| this.run(Action::List(0), cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(p.muted)
                            .child(self.address.clone()),
                    )
                    .child(
                        button("compose", "New message", true, &p)
                            .on_click(cx.listener(|this, _, w, cx| this.compose(false, w, cx))),
                    )
                    .child(
                        button("logout", "Sign out", false, &p).on_click(cx.listener(
                            |this, _, w, cx| {
                                if !this.busy {
                                    *this = Self::new(w, cx);
                                    cx.notify()
                                }
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .w(px(288.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .border_r_1()
                            .border_color(p.line)
                            .child(div().p(px(10.)).child(field(
                                &self.search,
                                Some("search"),
                                false,
                                &p,
                            )))
                            .child(list)
                            .child(pages),
                    )
                    .child(detail),
            )
    }
}

impl Render for Mail {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(w.appearance());
        theme::apply(&p, cx);
        let view = if let Some(s) = &self.setup {
            self.setup_view(s, p, cx)
        } else if let Some(d) = &self.draft {
            self.draft_view(d, p, cx)
        } else {
            self.inbox_view(p, cx)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.))
            .when(titlebar::visible(w), |el| {
                el.child(titlebar::bar(w, cx, &p, "mail", TITLE, None))
            })
            .child(view)
            .when_some(self.error.or(self.status), |el, msg| {
                el.child(
                    div()
                        .p(px(10.))
                        .bg(p.bar)
                        .text_color(if self.error.is_some() {
                            p.danger
                        } else {
                            p.text
                        })
                        .child(msg),
                )
            })
            .children(titlebar::resize_handles(w))
    }
}
fn main() {
    varco_ui::run(|cx| {
        let options = WindowOptions {
            app_id: Some("varco-mail".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(960.), px(646.)),
                cx,
            ))),
            window_min_size: Some(size(px(740.), px(410.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |w, cx| {
            w.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(w, |_, _, cx| cx.notify())
                    .detach();
                Mail::new(w, cx)
            })
        })
        .expect("open mail");
        cx.activate(true);
    });
}
