//! The accounts, kept in the system's secret storage and nowhere else.
use async_channel::{Receiver, Sender};
use gpui_kit::{App, Task};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use varco_mail_core::Settings;

const PLACE: &str = "varco-mail";
/// The storage shows this name to whoever opens it: it says nothing of the person.
const NAME: &str = "accounts";

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Vault {
    pub accounts: Vec<Settings>,
    /// The one that opens first.
    pub current: usize,
    pub silent: bool,
}

/// Taken while the storage is read, changed and written: one change at a time.
static TURN: LazyLock<(Sender<()>, Receiver<()>)> = LazyLock::new(|| async_channel::bounded(1));

impl Vault {
    /// The accounts, and whether the system has a place to keep them.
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

    /// Changes what the system keeps now, whoever wrote it. The answer is all it holds after, or None when it
    /// could not be read or written: then nothing in it has changed.
    pub fn change(change: impl FnOnce(&mut Self) + 'static, cx: &App) -> Task<Option<Self>> {
        cx.spawn(async move |cx| {
            let _ = TURN.0.send(()).await;
            let done = async {
                let found = cx.update(|cx| cx.read_credentials(PLACE)).await.ok()?;
                let mut vault = Self::held(found.as_ref().map(|(_, secret)| &secret[..]))?;
                change(&mut vault);
                if vault.accounts.is_empty() {
                    if found.is_some() {
                        cx.update(|cx| cx.delete_credentials(PLACE)).await.ok()?;
                    }
                } else {
                    let secret = serde_json::to_vec(&vault).ok()?;
                    cx.update(|cx| cx.write_credentials(PLACE, NAME, &secret)).await.ok()?;
                }
                Some(vault)
            }
            .await;
            let _ = TURN.1.try_recv();
            done
        })
    }

    /// A new account, or new settings for one that is here.
    pub fn put(&mut self, settings: Settings) {
        match self.accounts.iter().position(|a| a.address.eq_ignore_ascii_case(&settings.address)) {
            Some(i) => {
                self.accounts[i] = settings;
                self.current = i;
            }
            None => {
                self.accounts.push(settings);
                self.current = self.accounts.len() - 1;
            }
        }
    }

    pub fn remove(&mut self, address: &str) {
        self.accounts.retain(|a| a.address != address);
        self.current = 0;
    }

    /// The one that opens first, when it is here.
    pub fn choose(&mut self, address: &str) {
        if let Some(i) = self.accounts.iter().position(|a| a.address.eq_ignore_ascii_case(address)) {
            self.current = i;
        }
    }

    /// The ones the storage did not take before.
    pub fn add_missing(&mut self, accounts: Vec<Settings>) {
        for account in accounts {
            if !self.accounts.iter().any(|a| a.address.eq_ignore_ascii_case(&account.address)) {
                self.accounts.push(account);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use varco_mail_core::Submission;

    fn account(address: &str, password: &str) -> Settings {
        Settings {
            address: address.into(),
            name: String::new(),
            username: address.into(),
            password: password.into(),
            imap: "imap.example.org".into(),
            port: 993,
            smtp: "smtp.example.org".into(),
            smtp_port: 465,
            submission: Submission::Tls465,
            signature: String::new(),
        }
    }

    #[test]
    fn accounts_are_replaced_added_and_removed() {
        let mut vault = Vault::default();
        vault.put(account("ada@example.org", "one"));
        vault.put(account("bob@example.org", "two"));
        vault.put(account("Ada@example.org", "three"));
        assert_eq!((vault.accounts.len(), vault.current, vault.accounts[0].password.as_str()), (2, 0, "three"));
        let kept: Vault = serde_json::from_slice(&serde_json::to_vec(&vault).unwrap()).unwrap();
        assert!(kept.accounts == vault.accounts);
        vault.remove("bob@example.org");
        assert_eq!(vault.accounts.len(), 1);
    }

    #[test]
    fn what_cannot_be_read_is_not_taken_for_nothing() {
        assert!(Vault::held(None).is_some_and(|v| v.accounts.is_empty()));
        assert!(Vault::held(Some(b"of a later version")).is_none());
    }

    #[test]
    fn accounts_the_storage_missed_join_the_ones_it_has() {
        let mut held = Vault { accounts: vec![account("ada@example.org", "one")], ..Default::default() };
        held.add_missing(vec![account("Ada@example.org", "old"), account("bob@example.org", "two")]);
        held.choose("bob@example.org");
        assert_eq!((held.accounts.len(), held.accounts[0].password.as_str(), held.current), (2, "one", 1));
    }
}
