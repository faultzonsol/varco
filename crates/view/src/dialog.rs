//! What a page or its server asks before going on: `alert`, `confirm`, `prompt`, leaving a page
//! with something typed in it, a name and a password. One at a time, in the order they came.

use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_api::{AskId, Command, DialogKind};

use crate::menu::card;
use crate::view::PageView;

pub(crate) enum Ask {
    Dialog { id: AskId, kind: DialogKind, message: String, origin: String },
    SignIn { id: AskId, host: String, realm: String, proxy: bool },
}

impl PageView {
    pub(crate) fn ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        self.asks.push_back(ask);
        if self.asks.len() == 1 {
            self.show_ask(window, cx);
        }
        cx.notify();
    }

    /// The first question's fields are made ready and take the keys.
    fn show_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.asks.front() else { return self.focus.focus(window, cx) };
        let hint = if matches!(ask, Ask::SignIn { .. }) { "Username" } else { "" };
        let (text, first) = match ask {
            Ask::Dialog { kind: DialogKind::Prompt(text), .. } => (text.clone(), true),
            Ask::SignIn { .. } => (String::new(), true),
            Ask::Dialog { .. } => (String::new(), false),
        };
        self.password.update(cx, |input, cx| input.set_value("", window, cx));
        self.answer.update(cx, |input, cx| {
            input.set_placeholder(hint, window, cx);
            input.set_value(text, window, cx);
            if first {
                input.focus(window, cx);
                input.select_all(window, cx);
            }
        });
        if !first {
            self.ask_focus.focus(window, cx);
        }
    }

    pub(crate) fn answer_ask(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.asks.pop_front() else { return };
        let (tab, text) = (self.tab, self.answer.read(cx).value().to_string());
        let command = match ask {
            Ask::Dialog { id, .. } => Command::DialogDone { tab, id, accept, text },
            Ask::SignIn { id, .. } => {
                let password = self.password.read(cx).value().to_string();
                Command::SignInDone { tab, id, with: accept.then_some((text, password)) }
            }
        };
        self.send(command, cx);
        self.show_ask(window, cx);
        cx.notify();
    }

    pub(crate) fn render_ask(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.asks.front()?;
        let theme = cx.theme().clone();
        let field = |input: &Entity<_>| {
            div().h(px(34.0)).px(px(4.0)).flex().items_center().rounded(px(8.0)).border_1().border_color(theme.input).child(Input::new(input).appearance(false))
        };
        let (title, message, yes, no): (String, String, &str, Option<&str>) = match ask {
            Ask::Dialog { kind, message, origin, .. } => match kind {
                DialogKind::Alert => (format!("{origin} says"), message.clone(), "OK", None),
                DialogKind::Leave => (
                    "Leave this page?".into(),
                    "What you have typed here may be lost.".into(),
                    "Leave",
                    Some("Stay"),
                ),
                DialogKind::Confirm | DialogKind::Prompt(_) => (format!("{origin} asks"), message.clone(), "OK", Some("Cancel")),
            },
            Ask::SignIn { host, realm, proxy, .. } => {
                let who = if *proxy { format!("The proxy {host}") } else { host.clone() };
                let what = if realm.is_empty() { String::new() } else { format!("The site says: “{realm}”") };
                (format!("Sign in to {who}"), what, "Sign in", Some("Cancel"))
            }
        };
        let fields = match ask {
            Ask::Dialog { kind: DialogKind::Prompt(_), .. } => vec![field(&self.answer)],
            Ask::Dialog { .. } => vec![],
            Ask::SignIn { .. } => vec![field(&self.answer), field(&self.password)],
        };
        let sheet = card(&theme)
            .key_context("PageAsk")
            .track_focus(&self.ask_focus)
            .w(px(400.0))
            .p(px(20.0))
            .gap(px(10.0))
            .rounded(px(14.0))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => this.answer_ask(true, window, cx),
                    "escape" => this.answer_ask(false, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child(title))
            .when(!message.is_empty(), |el| {
                el.child(
                    div().id("ask-message").max_h(px(260.0)).overflow_y_scroll().text_color(theme.muted_foreground).child(message),
                )
            })
            .children(fields)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(8.0))
                    .children(no.map(|no| button("ask-no", no, false, &theme).on_click(cx.listener(|this, _, window, cx| this.answer_ask(false, window, cx)))))
                    .child(button("ask-yes", yes, true, &theme).on_click(cx.listener(|this, _, window, cx| this.answer_ask(true, window, cx)))),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(20.0))
                .bg(hsla(0.0, 0.0, 0.0, if theme.is_dark() { 0.4 } else { 0.18 }))
                .occlude()
                .child(sheet)
                .into_any_element(),
        )
    }
}

fn button(id: &'static str, label: &str, main: bool, theme: &Theme) -> Stateful<Div> {
    let (bg, over, ink) = if main {
        (theme.primary, theme.primary_hover, theme.primary_foreground)
    } else {
        (theme.secondary, theme.secondary_hover, theme.secondary_foreground)
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(32.0))
        .min_w(px(76.0))
        .px(px(14.0))
        .rounded(px(8.0))
        .bg(bg)
        .text_color(ink)
        .font_weight(FontWeight::MEDIUM)
        .hover(move |s| s.bg(over))
        .child(label.to_owned())
}
