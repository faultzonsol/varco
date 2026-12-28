//! Native Telegram client for Varco Desktop.
mod storage;
mod telegram;
mod view;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use grammers_session::types::{PeerId, PeerRef};
use std::collections::HashMap;
use telegram::{Chat, Line, Page, Reply, Request};
use varco_ui::titlebar;

const TITLE: &str = "Varco Chat";

#[derive(Default)]
struct Inbox {
    chats: Vec<Chat>,
    current: Option<PeerRef>,
    messages: Vec<Line>,
    drafts: HashMap<PeerId, String>,
}

impl Inbox {
    fn selected(&self) -> Option<&Chat> {
        self.chats.iter().find(|c| Some(c.peer) == self.current)
    }

    fn set_history(&mut self, peer: PeerRef, lines: Vec<Line>, read: bool) {
        self.current = Some(peer);
        self.messages = lines;
        if let Some(chat) = self.chats.iter_mut().find(|c| c.peer == peer) {
            if read {
                chat.unread = 0;
            }
            if let Some(last) = self.messages.last() {
                chat.preview = last.text.lines().next().unwrap_or_default().chars().take(100).collect();
            }
        }
    }

    fn save_draft(&mut self, draft: String) {
        if let Some(peer) = self.current {
            if draft.is_empty() {
                self.drafts.remove(&peer.id);
            } else {
                self.drafts.insert(peer.id, draft);
            }
        }
    }
}

fn api_id(value: &str) -> Result<i32, &'static str> {
    value
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or("Inserisci un API ID numerico valido.")
}

fn phone_request(number: &str, hash: &str) -> Result<Request, &'static str> {
    let phone: String = number.chars().filter(|c| !matches!(c, ' ' | '-' | '(' | ')')).collect();
    let hash = hash.trim();
    if !phone
        .strip_prefix('+')
        .is_some_and(|s| (5..=15).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("Usa il prefisso internazionale, ad esempio +39.");
    }
    if hash.len() != 32 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Verifica l’API hash di 32 caratteri.");
    }
    Ok(Request::Phone(phone, hash.to_owned()))
}

struct WindowState {
    tx: async_channel::Sender<Request>,
    page: Page,
    input: Entity<InputState>,
    secondary: Option<Entity<InputState>>,
    search: Option<Entity<InputState>>,
    inbox: Inbox,
    history: ScrollHandle,
    busy: bool,
    confirm_logout: bool,
    error: Option<&'static str>,
    pending_text: Option<String>,
    polling: bool,
}

impl WindowState {
    fn input(
        placeholder: &'static str,
        hidden: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(hidden));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(cx);
            }
        })
        .detach();
        input
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = telegram::start();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(reply) = rx.recv().await {
                if this
                    .update_in(cx, |this, window, cx| this.receive(reply, window, cx))
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.error = Some("Connessione interrotta. Riavvia Varco Chat.");
                cx.notify();
            });
        })
        .detach();

        // Refresh only in the foreground. Never background-read other conversations.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(20)).await;
                if this
                    .update_in(cx, |this, window, cx| {
                        if this.page == Page::Inbox
                            && !this.busy
                            && !this.confirm_logout
                            && this.error.is_none()
                            && window.is_window_active()
                            && this.input.read(cx).value().is_empty()
                        {
                            this.polling = true;
                            this.request(Request::Refresh, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let input = Self::input("API ID", false, window, cx);
        input.update(cx, |state, cx| state.focus(window, cx));
        Self {
            tx,
            page: Page::Setup,
            input,
            secondary: None,
            search: None,
            inbox: Inbox::default(),
            history: ScrollHandle::new(),
            busy: false,
            confirm_logout: false,
            error: None,
            pending_text: None,
            polling: false,
        }
    }

    // Replace the entire editor between steps, including its undo buffer.
    fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.confirm_logout = false;
        self.inbox = Inbox::default();
        self.secondary = (page == Page::Phone).then(|| Self::input("API hash", true, window, cx));
        self.search = (page == Page::Inbox).then(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Cerca chat"));
            cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let query = input.read(cx).value();
                    if let Some(chat) = this.inbox.chats.iter().find(|c| c.matches(&query)) {
                        this.request(Request::Open(chat.peer), cx);
                    }
                }
                cx.notify();
            })
            .detach();
            input
        });
        let (label, hidden) = match page {
            Page::Setup => ("API ID", false),
            Page::Phone => ("Numero con prefisso internazionale", false),
            Page::Code => ("Codice di accesso", true),
            Page::Password => ("Password di verifica", true),
            Page::Inbox => ("Scrivi un messaggio", false),
        };
        self.input = Self::input(label, hidden, window, cx);
        self.search
            .as_ref()
            .unwrap_or(&self.input)
            .update(cx, |input, cx| input.focus(window, cx));
        if page == Page::Inbox {
            self.request(Request::Refresh, cx);
        }
    }

    fn request(&mut self, request: Request, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.confirm_logout && !matches!(request, Request::Logout) {
            return;
        }
        self.error = None;
        self.confirm_logout = false;
        self.pending_text = match &request {
            Request::Send(_, text) => Some(text.clone()),
            _ => None,
        };
        self.busy = self.tx.try_send(request).is_ok();
        if !self.busy {
            self.error = Some("Servizio non disponibile. Riavvia Varco Chat.");
        }
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.confirm_logout {
            return;
        }
        let value = self.input.read(cx).value().to_string();
        let request = match self.page {
            Page::Setup => api_id(&value).map(Request::Connect),
            Page::Phone => phone_request(&value, &self.secondary.as_ref().unwrap().read(cx).value()),
            Page::Code if !value.trim().is_empty() => Ok(Request::Code(value.trim().to_owned())),
            Page::Password if !value.is_empty() => Ok(Request::Password(value)),
            Page::Inbox => {
                let Some(chat) = self.inbox.selected().filter(|c| c.writable) else {
                    return;
                };
                if value.trim().is_empty() {
                    return;
                }
                if value.encode_utf16().count() > 4096 {
                    Err("Messaggio troppo lungo.")
                } else {
                    Ok(Request::Send(chat.peer, value))
                }
            }
            _ => Err("Compila il campo prima di continuare."),
        };
        match request {
            Ok(request) => self.request(request, cx),
            Err(msg) => {
                self.error = Some(msg);
                cx.notify();
            }
        }
    }

    fn receive(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        let pending = self.pending_text.take();
        let polling = std::mem::take(&mut self.polling);
        match reply {
            Reply::Page(page) => self.show(page, window, cx),
            Reply::Error(message) => self.error = Some(message),
            Reply::Reset(message) => {
                self.show(Page::Setup, window, cx);
                self.error = Some(message);
            }
            Reply::Chats(chats) => {
                self.inbox.chats = chats;
                if self.inbox.current.is_some() && self.inbox.selected().is_none() {
                    self.inbox.save_draft(self.input.read(cx).value().to_string());
                    self.inbox.current = None;
                    self.inbox.messages.clear();
                } else if polling
                    && window.is_window_active()
                    && let Some(chat) = self.inbox.selected()
                    && chat.unread > 0
                    && self.history.max_offset().y + self.history.offset().y < px(8.)
                {
                    self.request(Request::Open(chat.peer), cx);
                }
            }
            Reply::History(peer, lines, read) => {
                if self.inbox.current != Some(peer) {
                    self.inbox.save_draft(self.input.read(cx).value().to_string());
                    let draft = self.inbox.drafts.remove(&peer.id).unwrap_or_default();
                    self.input = Self::input("Scrivi un messaggio", false, window, cx);
                    self.input.update(cx, |input, cx| {
                        input.set_value(draft, window, cx);
                        input.focus(window, cx);
                    });
                }
                self.inbox.set_history(peer, lines, read);
                if !read {
                    self.error = Some("Conferma di lettura non riuscita.");
                }
                self.history.scroll_to_bottom();
            }
            Reply::Sent(peer, line) => {
                if self.inbox.current == Some(peer) {
                    if pending.as_deref() == Some(self.input.read(cx).value().as_ref()) {
                        self.input.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                            input.focus(window, cx);
                        });
                    }
                    let mut lines = std::mem::take(&mut self.inbox.messages);
                    lines.push(line);
                    if lines.len() > 50 {
                        lines.remove(0);
                    }
                    self.inbox.set_history(peer, lines, true);
                    self.history.scroll_to_bottom();
                }
            }
        }
        cx.notify();
    }
}

fn main() {
    varco_ui::run(|cx| {
        let bounds = Bounds::centered(None, size(px(940.), px(648.)), cx);
        let options = WindowOptions {
            app_id: Some("varco-chat".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(620.), px(490.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            window.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                WindowState::new(window, cx)
            })
        })
        .expect("open Varco Chat");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::{Chat, Inbox, PeerId, PeerRef, Request, api_id, phone_request};
    use grammers_session::types::PeerAuth;

    fn peer(id: i64) -> PeerRef {
        PeerRef {
            id: PeerId::user(id).unwrap(),
            auth: PeerAuth::default(),
        }
    }

    fn chat(id: i64) -> Chat {
        Chat {
            peer: peer(id),
            name: format!("Caffè {id}"),
            preview: String::new(),
            unread: 2,
            writable: true,
        }
    }

    #[test]
    fn rejects_invalid_credentials_before_request() {
        for id in ["", "abc", "-5", "0", "999999999999"] {
            assert!(api_id(id).is_err());
        }
        assert_eq!(api_id(" 123 "), Ok(123));
        let hash = "a".repeat(32);
        for phone in ["", "123456", "+39", "+12345a", "+0123456789012345"] {
            assert!(phone_request(phone, &hash).is_err());
        }
        assert!(phone_request("+123456", "bad").is_err());
        let Ok(Request::Phone(phone, _)) = phone_request("+39 (000) 000-000", &hash) else {
            panic!()
        };
        assert_eq!(phone, "+39000000000");
    }

    #[test]
    fn draft_and_read_status_follow_the_peer_even_after_sorting() {
        let mut inbox = Inbox {
            chats: vec![chat(1), chat(2)],
            ..Default::default()
        };
        assert!(inbox.chats[1].matches(" CAFFÈ 2 "));
        assert!(!inbox.chats[0].matches("2"));
        inbox.set_history(peer(1), vec![], true);
        inbox.save_draft("Draft".into());
        inbox.chats.reverse();
        assert_eq!(inbox.selected().unwrap().unread, 0);
        inbox.set_history(peer(2), vec![], false);
        assert_eq!(inbox.selected().unwrap().unread, 2);
        assert_eq!(inbox.drafts.get(&peer(1).id).unwrap(), "Draft");
        assert!(!inbox.drafts.contains_key(&peer(2).id));
    }
}
