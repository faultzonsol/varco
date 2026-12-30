//! What other programs reach on the session bus: notifications, and the light or dark setting of
//! the desktop portal, which toolkits follow while they run.
use std::{collections::HashMap, sync::{Arc, atomic::{AtomicBool, AtomicU32, Ordering}}};
use chrono::{DateTime, Local};
use zbus::{blocking::{Connection, connection::Builder}, zvariant::{OwnedValue, Value}};

const NOTES: &str = "/org/freedesktop/Notifications";
const PORTAL: &str = "/org/freedesktop/portal/desktop";
const LOOK: &str = "org.freedesktop.appearance";

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    /// The desktop file's name, when the program gives it.
    pub entry: String,
    pub title: String,
    pub body: String,
    /// Key and label. `default` is what a click on the notification does.
    pub actions: Vec<(String, String)>,
    pub urgent: bool,
    /// Not kept in the list: a volume, a track that begins.
    pub passing: bool,
    /// Milliseconds asked for. 0 stays until it is answered.
    pub timeout: Option<u32>,
    pub at: DateTime<Local>,
}

pub enum Event { Note(Note), Closed(u32) }

struct Notes { events: async_channel::Sender<Event>, last: AtomicU32 }

/// Text in one line for a title, or in a few for the body. Tags are taken out, entities resolved.
fn plain(text: &str, most: usize, lines: bool) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        // `<b>`, `</a>`: a letter or a slash follows. `a < b` stays.
        if c == '<' && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') && let Some(end) = rest.find('>') {
            rest = &rest[end + 1..];
            continue;
        }
        rest = &rest[c.len_utf8()..];
        out.push(if c.is_control() && !(lines && c == '\n') { ' ' } else { c });
    }
    let out = out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&");
    out.trim().chars().take(most).collect()
}

fn note(id: u32, app: &str, title: &str, body: &str, actions: Vec<String>, mut hints: HashMap<String, OwnedValue>, timeout: i32) -> Note {
    let mut actions = actions.into_iter();
    let actions = std::iter::from_fn(|| Some((actions.next()?, actions.next()?))).take(6)
        .map(|(key, label)| (key, plain(&label, 40, false))).collect();
    Note {
        id, app: plain(app, 60, false), title: plain(title, 160, false), body: plain(body, 600, true), actions,
        entry: hints.remove("desktop-entry").and_then(|v| String::try_from(v).ok()).unwrap_or_default(),
        urgent: hints.remove("urgency").and_then(|v| u8::try_from(v).ok()) == Some(2),
        passing: hints.remove("transient").and_then(|v| bool::try_from(v).ok()).unwrap_or_default(),
        timeout: u32::try_from(timeout).ok(), at: Local::now(),
    }
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notes {
    fn get_capabilities(&self) -> Vec<&str> { vec!["actions", "body", "persistence"] }

    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("Varco Panel", "Varco", env!("CARGO_PKG_VERSION"), "1.2")
    }

    // The argument list is fixed by the freedesktop notification protocol.
    #[allow(clippy::too_many_arguments)]
    fn notify(&self, app_name: &str, replaces_id: u32, _app_icon: &str, summary: &str, body: &str,
              actions: Vec<String>, hints: HashMap<String, OwnedValue>, timeout: i32) -> u32 {
        let id = if replaces_id != 0 && replaces_id <= self.last.load(Ordering::Relaxed) { replaces_id }
            else { self.last.fetch_add(1, Ordering::Relaxed) + 1 };
        let _ = self.events.try_send(Event::Note(note(id, app_name, summary, body, actions, hints, timeout)));
        id
    }

    fn close_notification(&self, id: u32) { let _ = self.events.try_send(Event::Closed(id)); }
}

struct Portal(Arc<AtomicBool>);

impl Portal {
    fn value(&self) -> OwnedValue { OwnedValue::from(if self.0.load(Ordering::Relaxed) { 1u32 } else { 2 }) }
}

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl Portal {
    fn read_one(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedValue> {
        if (namespace, key) == (LOOK, "color-scheme") { Ok(self.value()) }
        else { Err(zbus::fdo::Error::Failed("Requested setting not found".into())) }
    }

    /// The first version of the call wraps the value twice.
    fn read(&self, namespace: &str, key: &str) -> zbus::fdo::Result<OwnedValue> {
        let value = Value::from(self.read_one(namespace, key)?);
        Value::Value(Box::new(value)).try_to_owned().map_err(|error| zbus::fdo::Error::Failed(error.to_string()))
    }

    fn read_all(&self, namespaces: Vec<String>) -> HashMap<&str, HashMap<&str, OwnedValue>> {
        let wanted = namespaces.is_empty() || namespaces.iter().any(|name| name.is_empty() || name == LOOK || name.strip_suffix('*').is_some_and(|start| LOOK.starts_with(start)));
        if wanted { HashMap::from([(LOOK, HashMap::from([("color-scheme", self.value())]))]) } else { HashMap::new() }
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 { 2 }
}

#[derive(Clone)]
pub struct Bus { connection: Connection, dark: Arc<AtomicBool> }

impl Bus {
    pub fn serve(events: async_channel::Sender<Event>, dark: bool) -> zbus::Result<Self> {
        let dark = Arc::new(AtomicBool::new(dark));
        let connection = Builder::session()?
            .serve_at(NOTES, Notes { events, last: AtomicU32::new(0) })?
            .serve_at(PORTAL, Portal(dark.clone()))?
            .name("org.freedesktop.Notifications")?.build()?;
        // Where a whole portal is installed it has the name already, and its own settings.
        if let Err(error) = connection.request_name("org.freedesktop.portal.Desktop") {
            eprintln!("Applications will not follow the light or dark setting: {error}");
        }
        Ok(Self { connection, dark })
    }

    fn signal<B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType>(&self, path: &str, interface: &str, name: &str, body: &B) {
        if let Err(error) = self.connection.emit_signal(None::<&str>, path, interface, name, body) { eprintln!("Could not send {name}: {error}"); }
    }

    pub fn set_dark(&self, dark: bool) {
        if self.dark.swap(dark, Ordering::Relaxed) != dark {
            self.signal(PORTAL, "org.freedesktop.portal.Settings", "SettingChanged", &(LOOK, "color-scheme", Value::from(if dark { 1u32 } else { 2 })));
        }
    }

    pub fn action(&self, id: u32, key: &str) { self.signal(NOTES, "org.freedesktop.Notifications", "ActionInvoked", &(id, key)); }

    /// Why: 1 its time passed, 2 the person closed it, 3 the program did.
    pub fn closed(&self, id: u32, why: u32) { self.signal(NOTES, "org.freedesktop.Notifications", "NotificationClosed", &(id, why)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_becomes_plain_text_with_its_actions() {
        let hints = HashMap::from([
            ("urgency".to_owned(), OwnedValue::from(2u8)), ("transient".to_owned(), OwnedValue::from(true)),
            ("desktop-entry".to_owned(), Value::from("varco-mail").try_to_owned().unwrap()),
        ]);
        let actions = ["default", "Open", "reply", "Reply", "odd"].map(str::to_owned).into();
        let seen = note(4, "Mail", "Anna\nRossi", "See <b>you</b> at 5 &amp; bring\n3 < 4", actions, hints, -1);
        assert_eq!((seen.title.as_str(), seen.body.as_str()), ("Anna Rossi", "See you at 5 & bring\n3 < 4"));
        assert_eq!(seen.actions, [("default".to_owned(), "Open".to_owned()), ("reply".to_owned(), "Reply".to_owned())]);
        assert!(seen.urgent && seen.passing && seen.timeout.is_none() && seen.entry == "varco-mail");
        assert_eq!(plain("<", 10, false), "<");
        assert_eq!(plain("a <b", 10, false), "a <b");
    }

    #[test]
    fn a_new_notification_has_a_new_number_and_a_changed_one_keeps_it() {
        let (events, seen) = async_channel::unbounded();
        let notes = Notes { events, last: AtomicU32::new(0) };
        let send = |id| notes.notify("app", id, "", "Hello", "", vec![], HashMap::new(), 0);
        assert_eq!((send(0), send(0), send(1), send(9)), (1, 2, 1, 3));
        assert_eq!(seen.len(), 4);
    }
}
