//! What a page or its server asks before going on: `alert`, `confirm`, `prompt`, leaving a page
//! with something typed in it, a name and a password. One at a time, in the order they came.

use gpui_kit::component::input::{Input, InputState};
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

actions!(varco_view, [NextField, PreviousField]);

/// The keys of the sheet, and Tab for the page: the root of a gpui-component window would take it.
pub(crate) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NoAction, Some("Page")),
        KeyBinding::new("shift-tab", NoAction, Some("Page")),
        KeyBinding::new("tab", NextField, Some("PageAsk")),
        KeyBinding::new("shift-tab", PreviousField, Some("PageAsk")),
        KeyBinding::new("tab", NextField, Some("PageAsk > Input")),
        KeyBinding::new("shift-tab", PreviousField, Some("PageAsk > Input")),
    ]);
}

impl PageView {
    /// The app draws the page's questions itself ([`PageView::sheet`]), where a page can't draw one
    /// that looks the same: across the edge of its own bar.
    pub fn sheets_outside(mut self) -> Self {
        self.sheets_outside = true;
        self
    }

    /// The page or its server waits for an answer.
    pub fn is_asking(&self) -> bool {
        !self.asks.is_empty()
    }

    /// Say no to what is asked.
    pub fn dismiss_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.answer_ask(false, window, cx);
    }

    /// The page takes the keys, or the sheet over it.
    pub fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.asks.front() {
            None => self.focus.focus(window, cx),
            Some(Ask::Dialog { kind: DialogKind::Prompt(_), .. } | Ask::SignIn { .. }) => self.answer.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            }),
            Some(Ask::Dialog { .. }) => self.yes_focus.focus(window, cx),
        }
    }

    /// The page that asked is gone: its questions are not the next one's.
    pub(crate) fn drop_asks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.is_asking() {
            self.answer_ask(false, window, cx);
        }
    }

    pub(crate) fn ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        self.asks.push_back(ask);
        if self.asks.len() == 1 {
            self.show_ask(window, cx);
        }
        self.changed(cx);
    }

    /// The first question's fields are made ready; they take the keys if the page is on screen.
    fn show_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (hint, text) = match self.asks.front() {
            Some(Ask::SignIn { .. }) => ("Username", String::new()),
            Some(Ask::Dialog { kind: DialogKind::Prompt(text), .. }) => ("", text.clone()),
            _ => ("", String::new()),
        };
        self.password.update(cx, |input, cx| input.set_value("", window, cx));
        self.answer.update(cx, |input, cx| {
            input.set_placeholder(hint, window, cx);
            input.set_value(text, window, cx);
        });
        if self.shown {
            self.take_focus(window, cx);
        }
    }

    pub(crate) fn answer_ask(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.asks.pop_front() else { return };
        let (tab, text) = (self.tab, self.answer.read(cx).value().to_string());
        if matches!(ask, Ask::Dialog { kind: DialogKind::Leave, .. }) && !accept {
            self.stay();
        }
        let command = match ask {
            Ask::Dialog { id, .. } => Command::DialogDone { tab, id, accept, text },
            Ask::SignIn { id, .. } => {
                let password = self.password.read(cx).value().to_string();
                Command::SignInDone { tab, id, with: accept.then_some((text, password)) }
            }
        };
        self.send(command, cx);
        self.show_ask(window, cx);
        self.changed(cx);
    }

    /// The fields and the buttons of the sheet, in the order Tab goes through them.
    fn step_field(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let (answer, password) = (self.answer.focus_handle(cx), self.password.focus_handle(cx));
        let (no, yes) = (self.no_focus.clone(), self.yes_focus.clone());
        let order = match self.asks.front() {
            None => return,
            Some(Ask::SignIn { .. }) => vec![answer, password, no, yes],
            Some(Ask::Dialog { kind: DialogKind::Prompt(_), .. }) => vec![answer, no, yes],
            Some(Ask::Dialog { kind: DialogKind::Alert, .. }) => vec![yes],
            Some(Ask::Dialog { .. }) => vec![no, yes],
        };
        let at = order.iter().position(|handle| handle.is_focused(window)).map_or(0, |at| (at as isize + by).rem_euclid(order.len() as isize));
        order[at as usize].focus(window, cx);
        cx.notify();
    }

    pub(crate) fn render_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.sheets_outside {
            return None;
        }
        let sheet = self.sheet(window, cx)?;
        let shade = rgba(0x0f0e0c47);
        Some(div().absolute().inset_0().flex().justify_center().items_start().pt(px(20.0)).bg(shade).occlude().child(sheet).into_any_element())
    }

    /// The sheet of what the page or its server asks, 380 px wide, for an app that places it
    /// itself ([`PageView::sheets_outside`]).
    pub fn sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.asks.front()?;
        let theme = cx.theme().clone();
        let field = |input: &Entity<InputState>| {
            let focused = input.focus_handle(cx).is_focused(window);
            div()
                .h(px(32.0))
                .flex()
                .items_center()
                .rounded(px(6.0))
                .border(px(1.5))
                .map(|el| if focused { el.border_color(theme.ring).bg(theme.background) } else { el.border_color(transparent_black()).bg(theme.secondary) })
                .child(Input::new(input).appearance(false).text_size(px(13.0)))
        };
        let end = |name: &str| crate::name_end(name, 36);
        let (title, message, yes, no): (String, String, &str, Option<&str>) = match ask {
            Ask::Dialog { kind, message, origin, .. } => match kind {
                DialogKind::Alert => (format!("{} says", end(origin)), message.clone(), "OK", None),
                DialogKind::Leave => ("Leave this page?".into(), "Changes you made may not be saved.".into(), "Leave", Some("Stay")),
                DialogKind::Confirm | DialogKind::Prompt(_) => (format!("{} says", end(origin)), message.clone(), "OK", Some("Cancel")),
            },
            Ask::SignIn { host, realm, proxy, .. } => {
                let title = if *proxy { format!("Sign in to the proxy {}", end(host)) } else { format!("Sign in to {}", end(host)) };
                let words = if realm.is_empty() { String::new() } else { format!("Message from the site: “{realm}”") };
                (title, words, "Sign in", Some("Cancel"))
            }
        };
        let fields = match ask {
            Ask::Dialog { kind: DialogKind::Prompt(_), .. } => vec![field(&self.answer)],
            Ask::Dialog { .. } => vec![],
            Ask::SignIn { .. } => vec![field(&self.answer), field(&self.password)],
        };
        let sheet = card(&theme)
            .key_context("PageAsk")
            .on_action(cx.listener(|this, _: &NextField, window, cx| this.step_field(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousField, window, cx| this.step_field(-1, window, cx)))
            .w(px(380.0))
            .max_w_full()
            .p(px(20.0))
            .gap(px(12.0))
            .line_height(px(18.0))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let (no, yes) = (this.no_focus.is_focused(window), this.yes_focus.is_focused(window));
                match event.keystroke.key.as_str() {
                    // In a field, Enter is the field's to say.
                    "enter" | "space" if no || yes => this.answer_ask(yes, window, cx),
                    "escape" => this.answer_ask(false, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(div().text_size(px(15.0)).line_height(px(20.0)).font_weight(FontWeight::SEMIBOLD).child(title))
            .when(!message.is_empty(), |el| {
                el.child(div().id("ask-message").max_h(px(260.0)).overflow_y_scroll().text_color(theme.muted_foreground).child(message))
            })
            .children(fields)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(6.0))
                    .children(no.map(|no| {
                        button("ask-no", no, false, &self.no_focus, window, &theme)
                            .on_click(cx.listener(|this, _, window, cx| this.answer_ask(false, window, cx)))
                    }))
                    .child(
                        button("ask-yes", yes, true, &self.yes_focus, window, &theme)
                            .on_click(cx.listener(|this, _, window, cx| this.answer_ask(true, window, cx))),
                    ),
            );
        Some(sheet.into_any_element())
    }
}

fn button(id: &'static str, label: &str, main: bool, focus: &FocusHandle, window: &Window, theme: &Theme) -> Stateful<Div> {
    let (bg, over, ink) = if main {
        (theme.primary, theme.primary_hover, theme.primary_foreground)
    } else {
        (theme.secondary, theme.secondary_hover, theme.secondary_foreground)
    };
    // A ring around the one that has the keys, a step away from it.
    let ring = |color: Hsla, spread: f32| BoxShadow { color, offset: Point::default(), blur_radius: px(0.0), spread_radius: px(spread), inset: false };
    div()
        .id(id)
        .track_focus(focus)
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.0))
        .px(px(12.0))
        .rounded(px(6.0))
        .when(focus.is_focused(window), |el| el.shadow(vec![ring(theme.ring, 4.0), ring(theme.popover, 2.0)]))
        .bg(bg)
        .text_color(ink)
        .font_weight(FontWeight::MEDIUM)
        .hover(move |s| s.bg(over))
        .child(label.to_owned())
}
