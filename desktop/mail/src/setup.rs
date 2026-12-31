//! Signing in: an address and a password, and the servers only for who has to say them.
use crate::{Mail, Page};
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_mail_core::{Account, Settings, Submission, providers};
use varco_ui::controls::{button, field, icon, reachable, spinner};
use varco_ui::theme::Palette;

pub struct Setup {
    pub email: Entity<InputState>,
    password: Entity<InputState>,
    name: Entity<InputState>,
    username: Entity<InputState>,
    imap: Entity<InputState>,
    port: Entity<InputState>,
    smtp: Entity<InputState>,
    smtp_port: Entity<InputState>,
    signature: Entity<TextareaState>,
    servers: bool,
    /// The person wrote the servers: the address no longer changes them.
    own_servers: bool,
    /// The account being changed, when it is not a new one.
    editing: Option<Settings>,
    busy: bool,
    error: Option<&'static str>,
    hint: Option<&'static str>,
}

impl Setup {
    pub fn new(editing: Option<Settings>, window: &mut Window, cx: &mut Context<Mail>) -> Self {
        let old = editing.clone();
        let get = |f: fn(&Settings) -> String| old.as_ref().map(f).unwrap_or_default();
        let mut input = |placeholder: &'static str, value: String, masked: bool| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value).masked(masked));
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.sign_in(window, cx);
                }
            })
            .detach();
            input
        };
        let email = input("you@example.com", get(|s| s.address.clone()), false);
        let this = Self {
            password: input("Password", get(|s| s.password.clone()), true),
            name: input("Shown to the people you write to", get(|s| s.name.clone()), false),
            username: input("Same as the address", get(|s| if s.username == s.address { String::new() } else { s.username.clone() }), false),
            imap: input("imap.example.com", get(|s| s.imap.clone()), false),
            port: input("993", old.as_ref().map_or("993".into(), |s| s.port.to_string()), false),
            smtp: input("smtp.example.com", get(|s| s.smtp.clone()), false),
            smtp_port: input("587", old.as_ref().map_or("587".into(), |s| s.smtp_port.to_string()), false),
            signature: cx.new(|cx| TextareaState::new(window, cx).placeholder("Added at the end of what you write").rows(3).default_value(get(|s| s.signature.clone()))),
            servers: false,
            own_servers: editing.is_some(),
            editing,
            busy: false,
            error: None,
            hint: None,
            email,
        };
        cx.subscribe_in(&this.email, window, |this, email, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(setup) = &mut this.setup
            {
                let address = email.read(cx).value().to_string();
                setup.address_changed(&address, window, cx);
                cx.notify();
            }
        })
        .detach();
        for server in [&this.imap, &this.smtp] {
            cx.subscribe(server, |this, server, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Focus)
                    && let Some(setup) = &mut this.setup
                {
                    let _ = server.read(cx);
                    setup.own_servers = true;
                }
            })
            .detach();
        }
        let first = if this.editing.is_some() { &this.name } else { &this.email };
        first.update(cx, |i, cx| i.focus(window, cx));
        this
    }

    fn address_changed(&mut self, address: &str, window: &mut Window, cx: &mut Context<Mail>) {
        self.error = None;
        self.hint = providers::refused(address);
        if self.own_servers {
            return;
        }
        let servers = providers::servers(address);
        let set = |input: &Entity<InputState>, value: String, window: &mut Window, cx: &mut Context<Mail>| input.update(cx, |i, cx| i.set_value(value, window, cx));
        if let Some(found) = &servers {
            self.hint = self.hint.or(found.hint);
            set(&self.port, found.port.to_string(), window, cx);
            set(&self.smtp_port, found.submission.port().to_string(), window, cx);
        }
        set(&self.imap, servers.as_ref().map(|s| s.imap.clone()).unwrap_or_default(), window, cx);
        set(&self.smtp, servers.map(|s| s.smtp).unwrap_or_default(), window, cx);
    }

    fn settings(&self, cx: &App) -> Result<Settings, &'static str> {
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let port = |input: &Entity<InputState>| value(input).parse::<u16>().map_err(|_| "Enter a port between 1 and 65535.");
        let smtp_port = port(&self.smtp_port)?;
        if value(&self.email).is_empty() {
            return Err("Enter your email address.");
        }
        if self.password.read(cx).value().is_empty() {
            return Err("Enter your password.");
        }
        Ok(Settings {
            address: value(&self.email),
            name: value(&self.name),
            username: value(&self.username),
            password: self.password.read(cx).value().to_string(),
            imap: value(&self.imap),
            port: port(&self.port)?,
            smtp: value(&self.smtp),
            smtp_port,
            // 465 is encrypted from the start, every other port turns encryption on first.
            submission: if smtp_port == 465 { Submission::Tls465 } else { self.editing.as_ref().filter(|s| s.smtp_port == smtp_port).map_or(Submission::StartTls587, |s| s.submission) },
            signature: self.signature.read(cx).value().trim_end().to_owned(),
        })
    }
}

impl Mail {
    pub fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut().filter(|s| !s.busy) else { return };
        let settings = match setup.settings(cx) {
            Ok(settings) => settings,
            Err(why) => {
                setup.error = Some(why);
                return cx.notify();
            }
        };
        setup.busy = true;
        setup.error = None;
        let guessed = !setup.own_servers && !providers::servers(&settings.address).is_some_and(|s| s.known);
        let job = cx.background_executor().spawn(async move { Account::sign_in(settings, guessed) });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(account) => {
                        let settings = account.settings().clone();
                        this.keep(move |vault| vault.put(settings.clone()), cx);
                        this.open_account(account, window, cx);
                    }
                    Err(why) => {
                        if let Some(setup) = &mut this.setup {
                            setup.busy = false;
                            setup.error = Some(why);
                            // What went wrong is most often here.
                            setup.servers |= !why.starts_with("Sign-in");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn setup_view(&self, setup: &Setup, p: &Palette, window: &Window, cx: &Context<Self>) -> AnyElement {
        let input = |label: &'static str, state: &Entity<InputState>| {
            let focused = state.read(cx).focus_handle(cx).is_focused(window);
            div().flex_1().min_w_0().flex().flex_col().gap(px(6.))
                .child(div().text_size(px(13.)).text_color(p.muted).child(label))
                .child(field(state, None, focused, p).pl(px(8.)))
        };
        let row = || div().flex().gap(px(12.));
        let editing = setup.editing.is_some();
        let others = !self.vault.accounts.is_empty();
        let foot = if self.can_keep {
            "Kept in your system's secret storage, and sent only to your mail servers."
        } else {
            "This system has no secret storage: Mail will ask for the password again next time."
        };
        let card = div().w(px(440.)).flex_none().flex().flex_col().gap(px(16.)).p(px(28.))
            .bg(p.page).border_1().border_color(p.line).rounded(px(16.))
            .child(div().flex().flex_col().gap(px(4.))
                .child(div().text_size(px(21.)).font_weight(FontWeight::SEMIBOLD).child(if editing { "Account settings" } else { "Sign in to your mail" }))
                .when(!editing, |el| el.child(div().text_color(p.muted).child("Works with any provider that offers IMAP."))))
            .when(!editing, |el| el.child(input("Email address", &setup.email)))
            .when(editing, |el| el.child(div().text_color(p.muted).child(setup.email.read(cx).value())).child(input("Your name", &setup.name)))
            .child(input("Password", &setup.password))
            .children(setup.hint.map(|hint| div().flex().gap(px(8.)).text_size(px(13.)).text_color(p.warning)
                .child(icon("info", 15., p.warning).mt(px(2.))).child(div().flex_1().min_w_0().child(hint))))
            .when(editing, |el| el.child(div().flex().flex_col().gap(px(6.))
                .child(div().text_size(px(13.)).text_color(p.muted).child("Signature"))
                .child(Textarea::new(&setup.signature).text_size(px(13.5)))))
            .child(reachable(div().id("servers"), p).rounded(px(6.)).py(px(4.)).flex().items_center().gap(px(6.)).cursor_pointer().text_size(px(13.)).text_color(p.muted)
                .child(icon(if setup.servers { "chevron-down" } else { "chevron-right" }, 14., p.muted))
                .child("Server settings")
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(setup) = &mut this.setup {
                        setup.servers = !setup.servers;
                        cx.notify();
                    }
                })))
            .when(setup.servers, |el| el
                .child(row().child(input("Incoming server (IMAP)", &setup.imap)).child(div().w(px(84.)).child(input("Port", &setup.port))))
                .child(row().child(input("Outgoing server (SMTP)", &setup.smtp)).child(div().w(px(84.)).child(input("Port", &setup.smtp_port))))
                .child(input("Username", &setup.username)))
            .children(setup.error.map(|why| div().text_color(p.danger).child(why)))
            .child(div().flex().items_center().gap(px(10.)).pt(px(4.))
                .child(div().flex_1())
                .when(others, |el| el.child(button("back", "Cancel", false, p).on_click(cx.listener(|this, _, window, cx| {
                    if this.account.is_some() {
                        this.setup = None;
                        this.page = Page::Mail;
                        this.focus.focus(window, cx);
                    } else {
                        this.start(window, cx);
                    }
                    cx.notify();
                }))))
                .child(if setup.busy {
                    div().flex().items_center().gap(px(8.)).h(px(32.)).px(px(12.)).text_color(p.muted).child(spinner("signing-in", 16., p.accent)).child("Signing in…").into_any_element()
                } else {
                    button("sign-in", if editing { "Save" } else { "Sign in" }, true, p).on_click(cx.listener(|this, _, window, cx| this.sign_in(window, cx))).into_any_element()
                }))
            .child(div().flex().gap(px(8.)).pt(px(12.)).border_t_1().border_color(p.line).text_size(px(12.)).text_color(p.muted)
                .child(icon(if self.can_keep { "lock" } else { "lock-open" }, 14., p.muted).mt(px(1.)))
                .child(div().flex_1().min_w_0().child(foot)));
        div().id("setup").flex_1().min_h_0().overflow_y_scroll()
            .child(div().min_h_full().flex().items_center().justify_center().p(px(16.)).child(card))
            .into_any_element()
    }
}
