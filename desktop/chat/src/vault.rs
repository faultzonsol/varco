//! What signs in, kept in the system's secret storage and nowhere else.
use gpui_kit::{App, Task};
use grammers_session::{SessionData, storages::MemorySession};
use serde::{Deserialize, Serialize};

const PLACE: &str = "varco-chat";
/// The storage shows this name to whoever opens it: it says nothing of the person.
const NAME: &str = "session";

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vault {
    pub api_id: i32,
    pub api_hash: String,
    pub session: Option<Session>,
    pub silent: bool,
}

/// What Telegram knows this computer by.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub home: i32,
    /// The key agreed with each data center, in hexadecimal.
    pub keys: Vec<(i32, String)>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 256]> {
    let bytes: Option<Vec<u8>> = (0..text.len() / 2).map(|i| u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    bytes?.try_into().ok()
}

impl Session {
    pub fn of<S: grammers_session::Session>(session: &S) -> Option<Self> {
        let keys: Vec<_> = (1..=5).filter_map(|id| Some((id, hex(&session.dc_option(id).ok()??.auth_key?)))).collect();
        (!keys.is_empty()).then_some(Self { home: session.home_dc_id().ok()?, keys })
    }

    pub fn open(&self) -> MemorySession {
        let mut data = SessionData { home_dc: self.home, ..Default::default() };
        for (id, key) in &self.keys {
            if let Some(dc) = data.dc_options.get_mut(id) {
                dc.auth_key = unhex(key);
            }
        }
        data.into()
    }
}

impl Vault {
    /// What is kept, and whether the system has a place for it.
    pub fn load(cx: &App) -> Task<(Self, bool)> {
        let read = cx.read_credentials(PLACE);
        cx.background_executor().spawn(async move {
            match read.await {
                Ok(Some((_, secret))) => (serde_json::from_slice(&secret).unwrap_or_default(), true),
                Ok(None) => (Self::default(), true),
                Err(_) => (Self::default(), false),
            }
        })
    }

    /// Whether it could be kept.
    pub fn save(&self, cx: &App) -> Task<bool> {
        let Ok(secret) = serde_json::to_vec(self) else { return Task::ready(false) };
        let task = cx.write_credentials(PLACE, NAME, &secret);
        cx.background_executor().spawn(async move { task.await.is_ok() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_comes_back_as_it_was() {
        assert!(Session::of(&MemorySession::default()).is_none());
        let kept = Session { home: 4, keys: vec![(2, hex(&[7; 256])), (4, hex(&[0xab; 256]))] };
        let vault = Vault { api_id: 1, session: Some(kept.clone()), ..Default::default() };
        let vault: Vault = serde_json::from_slice(&serde_json::to_vec(&vault).unwrap()).unwrap();
        assert!(Session::of(&vault.session.unwrap().open()).unwrap() == kept);
        assert!(unhex("zz").is_none() && unhex("abc").is_none());
    }
}
