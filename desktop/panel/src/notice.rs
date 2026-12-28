//! A single, bounded, plain-text notification in the panel. Actions and markup are unsupported.
use std::{collections::HashMap, sync::{Arc, Mutex}, time::{Duration, Instant}};
use zbus::{blocking::{Connection, connection::Builder}, zvariant::OwnedValue};

#[derive(Default, Clone)]
pub struct Notices(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    id: u32,
    message: Option<(String, Instant)>,
}

impl Notices {
    pub fn serve(&self) -> zbus::Result<Connection> {
        Builder::session()?.name("org.freedesktop.Notifications")?
            .serve_at("/org/freedesktop/Notifications", self.clone())?.build()
    }

    pub fn current(&self, quiet: bool) -> String {
        let mut state = self.0.lock().unwrap();
        if let Some((text, until)) = &state.message
            && !quiet && Instant::now() < *until
        {
            return text.clone();
        }
        state.message = None;
        String::new()
    }
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notices {
    fn get_capabilities(&self) -> Vec<String> { vec!["body".to_owned()] }

    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("Varco Panel", "Varco", env!("CARGO_PKG_VERSION"), "1.2")
    }

    // The argument list is fixed by the freedesktop notification protocol.
    #[allow(clippy::too_many_arguments)]
    fn notify(&self, _app_name: &str, replaces_id: u32, _app_icon: &str, summary: &str, body: &str,
              _actions: Vec<String>, _hints: HashMap<String, OwnedValue>, timeout: i32) -> u32 {
        let mut state = self.0.lock().unwrap();
        if replaces_id == 0 || replaces_id != state.id || state.message.is_none() {
            state.id = state.id.wrapping_add(1).max(1);
        }
        let text = summary.chars().chain("  ".chars()).chain(body.chars())
            .filter(|c| !c.is_control()).take(160).collect::<String>();
        let duration = if timeout <= 0 { 5000 } else { timeout.clamp(1000, 30000) };
        state.message = Some((text.trim().to_owned(), Instant::now() + Duration::from_millis(duration as u64)));
        state.id
    }

    fn close_notification(&self, id: u32) {
        let mut state = self.0.lock().unwrap();
        if state.id == id { state.message = None; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_close_and_mute() {
        let notices = Notices::default();
        let send = |id, title| notices.notify("app", id, "", title, "", vec![], HashMap::new(), -1);
        let id = send(0, "One");
        assert_ne!(id, 0);
        assert_eq!(send(id, "Two"), id);
        notices.close_notification(id + 1);
        assert_eq!(notices.current(false), "Two");
        notices.close_notification(id);
        assert_eq!(notices.current(false), "");
        send(0, "Private");
        assert_eq!(notices.current(true), "");
        assert_eq!(notices.current(false), "");
    }
}
