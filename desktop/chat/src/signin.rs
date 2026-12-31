//! From nothing to the chats: Telegram's key once, then the number and its code.
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::controls::{Tone, banner, button, field, heading, icon, spinner, tip};
use varco_ui::theme::{Palette, size as sizes};
use varco_ui::titlebar;

use crate::{ChatWindow, Page, service::{Request, Step}};

const KEYS: &str = "https://my.telegram.org/apps";

pub struct SignIn {
    pub id: Entity<InputState>,
    hash: Entity<InputState>,
    number: Entity<InputState>,
    code: Entity<InputState>,
    password: Entity<InputState>,
    pub busy: bool,
    pub error: Option<String>,
}

/// The two values, wherever they are in what was copied from Telegram's page.
fn found(text: &str) -> Option<(i32, String)> {
    let words: Vec<&str> = text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let hash = words.iter().position(|w| w.len() == 32 && w.bytes().all(|b| b.is_ascii_hexdigit()))?;
    // On the page the number comes first. Its title can hold others.
    let id = words[..hash].iter().rev().chain(&words[hash + 1..]).find_map(|w| w.parse::<i32>().ok().filter(|n| *n > 999))?;
    Some((id, words[hash].to_ascii_lowercase()))
}

fn number(text: &str) -> Option<String> {
    let number: String = text.chars().filter(|c| !matches!(c, ' ' | '-' | '(' | ')' | '.' | '/')).collect();
    let number = number.strip_prefix("00").map(|n| format!("+{n}")).unwrap_or(number);
    let digits = number.strip_prefix('+')?;
    ((7..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())).then_some(number)
}

impl SignIn {
    pub fn new(window: &mut Window, cx: &mut Context<ChatWindow>) -> Self {
        let mut input = |placeholder: &'static str, masked: bool| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(masked));
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.next(window, cx),
                InputEvent::Change => {
                    this.sign_in.error = None;
                    cx.notify();
                }
                _ => {}
            })
            .detach();
            input
        };
        let this = Self {
            id: input("1234567", false),
            hash: input("32 letters and digits", true),
            number: input("+39 312 345 6789", false),
            code: input("12345", false),
            password: input("Password", true),
            busy: false,
            error: None,
        };
        cx.subscribe_in(&this.id, window, |this, id, event: &InputEvent, window, cx| {
            // The whole page pasted in the first field fills both.
            if matches!(event, InputEvent::Change) && let Some(both) = found(&id.read(cx).value()) {
                this.fill(both, window, cx);
            }
        })
        .detach();
        this
    }
}

impl ChatWindow {
    pub fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.sign_in.busy = false;
        self.sign_in.error = None;
        let (field, empty) = match &page {
            Page::Key => (Some(&self.sign_in.id), false),
            Page::Step(Step::Phone) => (Some(&self.sign_in.number), false),
            Page::Step(Step::Code) => (Some(&self.sign_in.code), true),
            Page::Step(Step::Password(_)) => (Some(&self.sign_in.password), true),
            _ => (None, false),
        };
        if let Some(field) = field {
            field.update(cx, |f, cx| {
                if empty {
                    f.set_value("", window, cx);
                }
                f.focus(window, cx);
            });
        }
        self.page = page;
        cx.notify();
    }

    fn fill(&mut self, (id, hash): (i32, String), window: &mut Window, cx: &mut Context<Self>) {
        self.sign_in.id.update(cx, |f, cx| f.set_value(id.to_string(), window, cx));
        self.sign_in.hash.update(cx, |f, cx| {
            f.set_value(hash, window, cx);
            f.focus(window, cx);
        });
        self.sign_in.error = None;
        cx.notify();
    }

    fn paste_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match cx.read_from_clipboard().and_then(|c| c.text()).and_then(|t| found(&t)) {
            Some(both) => self.fill(both, window, cx),
            None => self.sign_in.error = Some("What you copied holds no API ID and hash. On Telegram's page select everything with Ctrl+A, copy it, and press this again.".into()),
        }
        cx.notify();
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in.busy {
            return;
        }
        let s = &self.sign_in;
        let value = |f: &Entity<InputState>| f.read(cx).value().trim().to_owned();
        let request = match &self.page {
            Page::Key => {
                let (id, hash) = (value(&s.id).parse::<i32>().ok().filter(|id| *id > 0), value(&s.hash));
                match id {
                    None => Err("The API ID is a number."),
                    Some(_) if hash.len() != 32 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) => Err("The API hash is 32 letters and digits long."),
                    Some(id) => {
                        self.keep(move |vault| (vault.api_id, vault.api_hash) = (id, hash.clone()), cx);
                        return self.connect(window, cx);
                    }
                }
            }
            Page::Step(Step::Phone) => number(&value(&s.number)).map(|number| Request::Phone { number, api_hash: self.vault.api_hash.clone() }).ok_or("Write the number with its country prefix, like +39 or +44."),
            Page::Step(Step::Code) if !value(&s.code).is_empty() => Ok(Request::Code(value(&s.code))),
            // Spaces can be part of a password.
            Page::Step(Step::Password(_)) if !s.password.read(cx).value().is_empty() => Ok(Request::Password(s.password.read(cx).value().to_string())),
            Page::Step(_) => Err("Fill this in to go on."),
            _ => return,
        };
        match request {
            Ok(request) => {
                self.sign_in.busy = true;
                self.sign_in.error = None;
                self.ask(request);
            }
            Err(why) => self.sign_in.error = Some(why.into()),
        }
        cx.notify();
    }

    pub fn sign_in_view(&self, p: &Palette, window: &Window, cx: &Context<Self>) -> AnyElement {
        let s = &self.sign_in;
        let input = |label: &'static str, state: &Entity<InputState>| {
            let focused = state.read(cx).focus_handle(cx).is_focused(window);
            div().flex().flex_col().gap(px(4.)).child(heading(label, p).line_height(px(16.))).child(field(state, None, focused, p))
        };
        let step = |n: &'static str, text: &'static str, act: Option<Stateful<Div>>| {
            div().flex().gap(px(12.)).items_center()
                .child(div().flex_none().w(px(8.)).text_color(p.muted).child(n))
                .child(div().flex_1().min_w_0().child(text))
                .children(act)
        };
        let (title, detail) = match &self.page {
            Page::Key => ("Connect your Telegram account".to_owned(), "Telegram gives every app a key of its own. You make yours once, for free, and it stays in this computer's secret storage.".to_owned()),
            Page::Step(Step::Phone) => ("Sign in to Telegram".into(), "A code comes in the Telegram app of another device, or by text message.".into()),
            Page::Step(Step::Code) => ("Enter the code".into(), format!("Telegram has sent it for {}.", s.number.read(cx).value())),
            Page::Step(Step::Password(hint)) => ("Your Telegram password".into(), match hint.as_deref().filter(|h| !h.is_empty()) {
                Some(hint) => format!("Your account asks for a password too. Your hint: {hint}"),
                None => "Your account asks for a password too.".into(),
            }),
            _ => return div().into_any_element(),
        };
        let key = self.page == Page::Key;
        let form = div().w(px(if key { 440. } else { 320. })).max_w_full().flex().flex_col().gap(px(12.)).line_height(px(18.))
            .child(div().flex().flex_col().gap(px(4.)).pb(px(4.))
                .child(div().text_size(px(sizes::PAGE)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_color(p.muted).child(detail)))
            .map(|el| match &self.page {
                Page::Key => el
                    .when(self.earlier.is_some(), |el| el.child(banner(Tone::Info, "You are still signed in from before: after this step your chats open straight away.", p)))
                    .child(div().flex().flex_col().gap(px(10.)).pb(px(8.))
                        .child(step("1", "Sign in on Telegram's page with your number.", Some(button("keys", "Open the page", false, p).tooltip(tip("my.telegram.org")).on_click(|_, _, cx| cx.open_url(KEYS)))))
                        .child(step("2", "Under “API development tools” give the app any title and short name, and create it.", None))
                        .child(step("3", "Copy the whole page that follows: both values are found in it.", Some(button("paste", "Paste it", false, p).on_click(cx.listener(|this, _, window, cx| this.paste_key(window, cx)))))))
                    .child(div().flex().gap(px(12.))
                        .child(input("API ID", &s.id).w(px(130.)).flex_none())
                        .child(input("API hash", &s.hash).flex_1().min_w_0())),
                Page::Step(Step::Phone) => el.child(input("Phone number", &s.number)),
                Page::Step(Step::Code) => el.child(input("Code", &s.code)),
                _ => el.child(input("Password", &s.password)),
            })
            .children(s.error.clone().map(|e| div().flex().gap(px(8.)).text_color(p.danger).child(icon("circle-alert", 16., p.danger).mt(px(1.))).child(div().flex_1().min_w_0().child(e))))
            .when(!self.can_keep, |el| el.child(heading("This system has no secret storage, so nothing is kept: Chat will ask again the next time it opens.", p).line_height(px(16.))))
            .child(div().flex().items_center().justify_end().gap(px(8.)).pt(px(4.))
                .when(s.busy, |el| el.child(spinner("signing", 16., p.muted)))
                .when(!key, |el| el.child(button("back", if self.page == Page::Step(Step::Phone) { "Change the key" } else { "Back" }, false, p).on_click(cx.listener(|this, _, window, cx| {
                    let to = if this.page == Page::Step(Step::Phone) { Page::Key } else { Page::Step(Step::Phone) };
                    this.show(to, window, cx);
                }))))
                .child(button("next", if key { "Connect" } else { "Continue" }, true, p).on_click(cx.listener(|this, _, window, cx| this.next(window, cx)))));
        div().id("sign-in").flex_1().min_h_0().overflow_y_scroll()
            .child(div().min_h_full().flex().items_center().justify_center().px(px(16.)).pb(px(titlebar::HEIGHT)).child(form)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{found, number};

    #[test]
    fn the_key_is_found_in_the_page_that_shows_it() {
        let hash = "0123456789abcdef0123456789ABCDEF";
        let page = format!("App configuration\nApp api_id: 1234567\nApp api_hash:\n{hash}\nApp title: Desk 2024\nTest configuration: 149.154.167.40:443");
        assert_eq!(found(&page), Some((1234567, hash.to_lowercase())));
        assert_eq!(found(&format!("{hash} 7654321")).unwrap().0, 7654321);
        assert!(found(hash).is_none() && found("api_id 1234567").is_none());
    }

    #[test]
    fn numbers_are_taken_as_people_write_them() {
        assert_eq!(number("+39 312-345 6789").as_deref(), Some("+393123456789"));
        assert_eq!(number("0044 (20) 7946 0958").as_deref(), Some("+442079460958"));
        assert!(number("312 345 6789").is_none() && number("+39 call me").is_none());
    }
}
