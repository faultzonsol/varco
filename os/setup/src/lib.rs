//! Writes Varco OS to a disk. The window of the installer asks, and `varco-setup` does it as root.
//!
//! On an empty disk go two partitions: the start, and one for everything else, where the versions of the system are
//! files in a folder of their own, `varco`, beside the home folders. A Linux that is there already gets the same folder
//! on the file system it has, and its home folders are used where they are: no partition is changed, moved or made
//! smaller, and until the firmware is told of the new system the computer starts the old one as before.
#[cfg(target_os = "linux")]
pub mod before;
#[cfg(target_os = "linux")]
pub mod disks;
#[cfg(target_os = "linux")]
pub mod old;
pub mod plan;
#[cfg(target_os = "linux")]
pub mod write;

use std::{io, path::PathBuf};

#[cfg(target_os = "linux")]
pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(target_os = "linux")]
pub(crate) fn fail<T>(words: impl Into<String>) -> Result<T> { Err(words.into().into()) }

use serde::{Deserialize, Serialize};

/// Where the window and the program that writes leave each other what they have to say.
pub const TALK: &str = "/run/varco-setup";

pub fn talk(name: &str) -> PathBuf { PathBuf::from(TALK).join(name) }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Look,
    /// Reads the whole file system of the old system, and writes nothing.
    Check { part: String },
    Install(Box<Choice>),
    /// Puts Varco OS in the place of the Linux on this disk.
    Replace(Box<Replace>),
    /// On an installed system: what is left of the one before, and its end.
    Before,
    /// Starts it, one time.
    Start,
    Remove { keep: Vec<String> },
}

/// What the person saw of the system that is there, by `Linux::mark`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Replace {
    pub disk: String,
    pub seen: String,
    /// Only where the old one cannot be taken over.
    pub password: Option<String>,
    /// Likewise, as in `Choice`.
    pub zone: String,
}

/// All that the person chose.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    /// The disk, and what its table was when the person saw it: another one is not written.
    pub disk: String,
    pub seen: String,
    pub name: String,
    pub account: String,
    pub password: String,
    pub encrypt: bool,
    /// As in `varco_preferences::KEYBOARDS`.
    pub keyboard: String,
    /// As in /usr/share/zoneinfo.
    pub zone: String,
}

/// How far it is, for the window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub step: String,
    /// From 0 to 1.
    pub part: f32,
    pub done: bool,
    pub error: Option<String>,
    /// What opens an encrypted disk when its password is forgotten.
    pub recovery: Option<String>,
    /// What went otherwise, without stopping the installation.
    pub note: Option<String>,
}

/// The name of the system that Varco OS took the place of, while it is still on the disk.
pub fn before() -> Option<String> {
    let linux: plan::Linux = serde_json::from_slice(&std::fs::read("/data/varco/before.json").ok()?).ok()?;
    Some(linux.name)
}

/// Whole at once: who reads finds the old one or the new one.
pub fn leave(name: &str, what: &impl Serialize) -> io::Result<()> {
    let (path, fresh) = (talk(name), talk(&format!("{name}.new")));
    std::fs::write(&fresh, serde_json::to_vec(what)?)?;
    std::fs::rename(fresh, path)
}

pub fn read<T: for<'a> Deserialize<'a>>(name: &str) -> io::Result<T> { Ok(serde_json::from_slice(&std::fs::read(talk(name))?)?) }

/// A name for the account out of the name of a person: `Zoë Vale` is `zoe`.
pub fn account_for(name: &str) -> String {
    let first = name.split_whitespace().next().unwrap_or_default();
    let plain: String = first.chars().flat_map(char::to_lowercase).filter_map(|c| match c {
        'a'..='z' | '0'..='9' => Some(c),
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => Some('a'), 'ç' => Some('c'), 'è' | 'é' | 'ê' | 'ë' => Some('e'),
        'ì' | 'í' | 'î' | 'ï' => Some('i'), 'ñ' => Some('n'), 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => Some('o'),
        'ù' | 'ú' | 'û' | 'ü' => Some('u'), 'ý' | 'ÿ' => Some('y'), _ => None,
    }).take(32).collect();
    plain.trim_start_matches(|c: char| c.is_ascii_digit()).to_owned()
}

/// What is wrong with what the person wrote, in words for them.
pub fn wrong(choice: &Choice) -> Option<&'static str> {
    let account = choice.account.as_bytes();
    if choice.name.trim().is_empty() { return Some("Write your name.") }
    if choice.name.chars().any(|c| c.is_control() || matches!(c, ':' | ',' | '=' | '"' | '\\')) || choice.name.len() > 100 { return Some("The name cannot have those signs in it.") }
    if account.is_empty() || account.len() > 32 || !account[0].is_ascii_lowercase() || !account.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') {
        return Some("The account is made of small letters and numbers, and begins with a letter.");
    }
    if TAKEN.contains(&choice.account.as_str()) { return Some("The system has an account with that name. Choose another.") }
    if choice.password.chars().count() < 6 { return Some("The password needs six characters or more.") }
    if choice.password.chars().any(char::is_control) || choice.password.len() > 256 { return Some("The password cannot have those signs in it.") }
    None
}

/// Accounts and groups of Debian, and ours.
const TAKEN: &[&str] = &[
    "root", "daemon", "bin", "sys", "sync", "games", "man", "lp", "mail", "news", "uucp", "proxy", "backup", "list", "irc", "nobody",
    "adm", "tty", "disk", "kmem", "dialout", "fax", "voice", "cdrom", "floppy", "tape", "sudo", "audio", "dip", "operator", "src", "shadow",
    "utmp", "video", "sasl", "plugdev", "staff", "users", "nogroup", "input", "sgx", "kvm", "render", "netdev", "crontab", "messagebus",
    "polkitd", "avahi", "cups", "lpadmin", "colord", "rtkit", "geoclue", "pulse", "pipewire", "bluetooth", "scanner", "varco",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_comes_out_of_a_name() {
        for (name, account) in [("Zoë Vale", "zoe"), ("  Robin", "robin"), ("3D Maria", "d"), ("Łukasz", "ukasz"), ("李", ""), ("", "")] {
            assert_eq!(account_for(name), account, "{name}");
        }
    }

    #[test]
    fn only_what_every_program_takes_is_accepted() {
        let good = Choice { name: "Robin Vale".into(), account: "robin".into(), password: "a quiet harbour".into(), ..Default::default() };
        assert_eq!(wrong(&good), None);
        for (name, account, password) in [
            ("", "robin", "long enough"), ("Robin:0:0", "robin", "long enough"), ("Robin", "", "long enough"), ("Robin", "Robin", "long enough"),
            ("Robin", "root", "long enough"), ("Robin", "1robin", "long enough"), ("Robin", "-robin", "long enough"), ("Robin", "../x", "long enough"),
            ("Robin", "robin", "short"), ("Robin", "robin", "two\nlines"),
        ] {
            assert!(wrong(&Choice { name: name.into(), account: account.into(), password: password.into(), ..Default::default() }).is_some(), "{name:?} {account:?} {password:?}");
        }
    }
}
