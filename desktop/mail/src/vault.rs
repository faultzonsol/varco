//! The accounts, kept in the system's secret storage and nowhere else.
use gpui_kit::{App, Task};
use serde::{Deserialize, Serialize};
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

impl Vault {
    /// The accounts, and whether the system has a place to keep them.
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
        let task = if self.accounts.is_empty() {
            cx.delete_credentials(PLACE)
        } else {
            let Ok(secret) = serde_json::to_vec(self) else { return Task::ready(false) };
            cx.write_credentials(PLACE, NAME, &secret)
        };
        cx.background_executor().spawn(async move { task.await.is_ok() })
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
}
