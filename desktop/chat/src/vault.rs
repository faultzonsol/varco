//! What signs in, kept in the system's secret storage and nowhere else.
use async_channel::{Receiver, Sender};
use gpui_kit::{App, Task};
use grammers_session::{SessionData, storages::MemorySession};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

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
    /// Whether both come from the same sign-in: keys are added to one as it is used.
    pub fn akin(&self, other: &Self) -> bool {
        self.keys.iter().any(|key| other.keys.contains(key))
    }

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

/// Taken while the storage is read, changed and written: one change at a time.
static TURN: LazyLock<(Sender<()>, Receiver<()>)> = LazyLock::new(|| async_channel::bounded(1));

impl Vault {
    /// What signs in, and whether the system has a place to keep it.
    pub fn load(cx: &App) -> Task<(Self, bool)> {
        let read = cx.read_credentials(PLACE);
        cx.background_executor().spawn(async move {
            match read.await.ok().and_then(|found| Self::held(found.as_ref().map(|(_, secret)| &secret[..]))) {
                Some(vault) => (vault, true),
                None => (Self::default(), false),
            }
        })
    }

    /// None: something is there that cannot be read. It is not taken for nothing, or the next change would erase it.
    fn held(secret: Option<&[u8]>) -> Option<Self> {
        secret.map_or_else(|| Some(Self::default()), |secret| serde_json::from_slice(secret).ok())
    }

    /// Changes what the system keeps now, whoever wrote it: another window may have signed in or out. The answer is
    /// all it holds after, or None when it could not be read or written.
    pub fn change(change: impl FnOnce(&mut Self) + 'static, cx: &App) -> Task<Option<Self>> {
        cx.spawn(async move |cx| {
            let _ = TURN.0.send(()).await;
            let done = async {
                let found = cx.update(|cx| cx.read_credentials(PLACE)).await.ok()?;
                let mut vault = Self::held(found.as_ref().map(|(_, secret)| &secret[..]))?;
                change(&mut vault);
                let secret = serde_json::to_vec(&vault).ok()?;
                cx.update(|cx| cx.write_credentials(PLACE, NAME, &secret)).await.ok()?;
                Some(vault)
            }
            .await;
            let _ = TURN.1.try_recv();
            done
        })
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
        let grown = Session { home: 2, keys: [kept.keys.clone(), vec![(5, hex(&[1; 256]))]].concat() };
        assert!(kept.akin(&grown) && !kept.akin(&Session { home: 4, keys: vec![(4, hex(&[9; 256]))] }));
        assert!(unhex("zz").is_none() && unhex("abc").is_none());
    }

    #[test]
    fn what_cannot_be_read_is_not_taken_for_nothing() {
        assert!(Vault::held(None).is_some_and(|v| v == Vault::default()));
        assert!(Vault::held(Some(b"of a later version")).is_none());
    }
}
