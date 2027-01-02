//! After Varco OS took the place of another Linux, with the same home folder: the programs that were used
//! there come back from Flathub and find their accounts, settings and data. What they had is copied, and
//! the old folders stay as they are, for the old system can still be started.

use std::{fs, io, path::{Path, PathBuf}, sync::atomic::{AtomicU64, Ordering::Relaxed}};

use crate::flatpak;

/// Where a program had something, the places it may be in, and where its Flatpak looks for it.
type Part = (&'static [&'static str], &'static str);

struct Move {
    id: &'static str,
    name: &'static str,
    parts: &'static [Part],
    /// What it makes again by itself, by the name of the folder.
    skip: &'static [&'static str],
    /// What does not come along.
    again: &'static str,
}

const CACHES: &[&str] = &["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "GraphiteDawnCache", "GrShaderCache", "ShaderCache", "Service Worker", "Crashpad", "Crash Reports",
    "CachedData", "CachedExtensionVSIXs", "logs", "component_crx_cache", "extensions_crx_cache", "SingletonLock", "SingletonSocket", "SingletonCookie"];
const MOZILLA: &[&str] = &["cache2", "startupCache", "crashes", "minidumps", "lock", ".parentlock", "compatibility.ini"];
const WALLET: &str = "Sign in again if it asks: the old system kept the key in its own wallet.";

const fn plain(id: &'static str, name: &'static str, parts: &'static [Part]) -> Move { Move { id, name, parts, skip: &["logs", "log.txt", "lock", "lockfile", "ipc-socket", "art"], again: "" } }

/// One made with Chromium inside.
const fn chromium(id: &'static str, name: &'static str, parts: &'static [Part]) -> Move { Move { id, name, parts, skip: CACHES, again: WALLET } }

/// By name.
const MOVES: &[Move] = &[
    chromium("com.brave.Browser", "Brave", &[(&[".config/BraveSoftware/Brave-Browser", "snap/brave/current/.config/BraveSoftware/Brave-Browser"], "config/BraveSoftware/Brave-Browser")]),
    chromium("com.google.Chrome", "Chrome", &[(&[".config/google-chrome"], "config/google-chrome")]),
    chromium("org.chromium.Chromium", "Chromium", &[(&["snap/chromium/common/chromium", ".config/chromium"], "config/chromium")]),
    chromium("com.visualstudio.code-oss", "Code - OSS", &[(&[".config/Code - OSS"], "config/Code - OSS"), (&[".vscode-oss/extensions"], "data/vscode/extensions")]),
    chromium("com.discordapp.Discord", "Discord", &[(&["snap/discord/current/.config/discord", ".config/discord"], "config/discord")]),
    chromium("im.riot.Riot", "Element", &[(&[".config/Element"], "config/Element")]),
    // Its codes are locked with a key that stays in the wallet, so the copy would be of no use.
    Move { id: "io.ente.auth", name: "Ente Auth", again: "Sign in again: the codes come back from your account. If you used it without an account, save them from the old system first.", skip: &[],
        parts: &[(&[".local/share/io.ente.auth", ".local/share/enteauth", ".config/io.ente.auth", ".config/enteauth"], "")] },
    Move { id: "org.mozilla.firefox", name: "Firefox", again: "", skip: MOZILLA,
        parts: &[(&[".config/mozilla/firefox", "snap/firefox/common/.mozilla/firefox", ".mozilla/firefox"], ".mozilla/firefox")] },
    plain("org.gimp.GIMP", "GIMP", &[(&[".config/GIMP", "snap/gimp/current/.config/GIMP"], "config/GIMP")]),
    plain("org.libreoffice.LibreOffice", "LibreOffice", &[(&[".config/libreoffice", "snap/libreoffice/current/.config/libreoffice"], "config/libreoffice")]),
    plain("com.obsproject.Studio", "OBS Studio", &[(&[".config/obs-studio", "snap/obs-studio/current/.config/obs-studio"], "config/obs-studio")]),
    plain("com.parsecgaming.parsec", "Parsec", &[(&[".parsec"], ".parsec")]),
    plain("org.qbittorrent.qBittorrent", "qBittorrent", &[(&[".config/qBittorrent"], "config/qBittorrent"), (&[".local/share/qBittorrent"], "data/qBittorrent")]),
    chromium("com.slack.Slack", "Slack", &[(&["snap/slack/current/.config/Slack", ".config/Slack"], "config/Slack")]),
    chromium("com.spotify.Client", "Spotify", &[(&["snap/spotify/current/.config/spotify", ".config/spotify"], "config/spotify")]),
    Move { id: STEAM, name: "Steam", again: "Steam may ask for your password once. The games stay where they are.", skip: &["htmlcache", "logs"], parts: &[] },
    Move { id: "org.telegram.desktop", name: "Telegram", again: "", skip: &["cache", "media_cache", "emoji", "log.txt"],
        parts: &[(&[".local/share/TelegramDesktop", "snap/telegram-desktop/current/.local/share/TelegramDesktop"], "data/TelegramDesktop")] },
    plain("org.videolan.VLC", "VLC", &[(&[".config/vlc", "snap/vlc/current/.config/vlc"], "config/vlc"), (&[".local/share/vlc", "snap/vlc/current/.local/share/vlc"], "data/vlc")]),
    Move { id: "org.mozilla.thunderbird", name: "Thunderbird", again: "", skip: MOZILLA,
        parts: &[(&[".thunderbird", "snap/thunderbird/common/.thunderbird"], ".thunderbird")] },
    chromium("com.visualstudio.code", "Visual Studio Code", &[(&[".config/Code", "snap/code/current/.config/Code"], "config/Code"), (&[".vscode/extensions"], "data/vscode/extensions")]),
    chromium("com.vscodium.codium", "VSCodium", &[(&[".config/VSCodium"], "config/VSCodium"), (&[".vscode-oss/extensions"], "data/codium/extensions")]),
];

const STEAM: &str = "com.valvesoftware.Steam";
/// The accounts, the settings and what belongs to a person. The rest is the program, and the games.
const STEAMS: &[&str] = &["config", "userdata"];

/// A program of the old system that can come back.
#[derive(Clone, Debug, PartialEq)]
pub struct Old {
    pub id: &'static str,
    pub name: &'static str,
    /// What is copied.
    pub bytes: u64,
    /// What the person does again. Empty when everything comes along.
    pub again: &'static str,
    /// From where to where, whole paths.
    parts: Vec<(PathBuf, PathBuf)>,
    /// Steam's games, where they are.
    games: Option<PathBuf>,
}

/// The mark of a system that took the place of another, until the question is answered.
fn mark(home: &Path) -> PathBuf { home.join(".local/state/varco/moved") }

/// The question was answered, one way or the other.
pub fn answered() -> io::Result<()> {
    let home = std::env::home_dir().ok_or(io::ErrorKind::NotFound)?;
    match fs::remove_file(mark(&home)) { Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error), _ => Ok(()) }
}

pub fn found() -> Vec<Old> {
    let mut all = std::env::home_dir().map(|home| look(&home)).unwrap_or_default();
    for old in &mut all { old.bytes = old.weigh(); }
    all
}

/// Whether there is anything to bring, without measuring it.
pub fn any() -> bool { std::env::home_dir().is_some_and(|home| !look(&home).is_empty()) }

fn look(home: &Path) -> Vec<Old> {
    MOVES.iter().filter_map(|known| {
        let base = home.join(".var/app").join(known.id);
        if known.id == STEAM { return steam(home, &base, known) }
        // The one used last, where there are two.
        let source = |places: &[&str]| places.iter().map(|place| home.join(place)).filter(|dir| dir.is_dir()).max_by_key(|dir| used(dir));
        let parts: Vec<_> = known.parts.iter().filter_map(|(places, to)| Some((source(places)?, base.join(to)))).collect();
        // What the new one already has is never covered.
        if parts.is_empty() || parts.iter().any(|(_, to)| *to != base.join("") && to.exists()) { return None }
        let parts: Vec<_> = parts.into_iter().filter(|(_, to)| *to != base.join("")).collect();
        Some(Old { id: known.id, name: known.name, bytes: 0, again: known.again, parts, games: None })
    }).collect()
}

fn steam(home: &Path, base: &Path, known: &Move) -> Option<Old> {
    let own = home.join(".local/share/Steam");
    let root = [home.join(".steam/root"), home.join(".steam/steam"), own.clone()].into_iter().filter_map(|dir| dir.canonicalize().ok()).find(|dir| dir.join("config").is_dir() && !dir.starts_with(base))?;
    let to = base.join(".local/share/Steam");
    if to.join("config").exists() { return None }
    let mut parts: Vec<_> = STEAMS.iter().map(|name| (root.join(name), to.join(name))).filter(|(from, _)| from.is_dir()).collect();
    let registry = home.join(".steam/registry.vdf");
    if registry.is_file() { parts.push((registry, base.join(".steam/registry.vdf"))); }
    Some(Old { id: known.id, name: known.name, bytes: 0, again: known.again, parts, games: Some(root.join("steamapps")).filter(|dir| dir.is_dir()) })
}

/// When something in the folder itself changed last.
fn used(dir: &Path) -> Option<std::time::SystemTime> {
    fs::read_dir(dir).ok()?.flatten().filter_map(|entry| entry.metadata().ok()?.modified().ok()).max()
}

fn weigh(path: &Path, skip: &[&str]) -> u64 {
    let Ok(about) = path.symlink_metadata() else { return 0 };
    if !about.is_dir() { return about.len() }
    fs::read_dir(path).into_iter().flatten().flatten().filter(|entry| !left(&entry.file_name(), skip)).map(|entry| weigh(&entry.path(), skip)).sum()
}

fn left(name: &std::ffi::OsStr, skip: &[&str]) -> bool { skip.iter().any(|known| name == *known) }

fn copy(from: &Path, to: &Path, skip: &[&str], done: &AtomicU64, tell: &dyn Fn()) -> io::Result<()> {
    let about = from.symlink_metadata()?;
    if about.is_symlink() { return std::os::unix::fs::symlink(fs::read_link(from)?, to) }
    if about.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            if !left(&entry.file_name(), skip) { copy(&entry.path(), &to.join(entry.file_name()), skip, done, tell)?; }
        }
        return fs::set_permissions(to, about.permissions());
    }
    // A socket or a pipe of a program that ran belongs to nobody now.
    if !about.is_file() { return Ok(()) }
    fs::copy(from, to)?;
    done.fetch_add(about.len(), Relaxed);
    tell();
    Ok(())
}

/// Copies one part whole, or leaves nothing of it.
fn carry(from: &Path, to: &Path, skip: &[&str], done: &AtomicU64, tell: &dyn Fn()) -> io::Result<()> {
    if to.exists() { return Ok(()) }
    let dir = to.parent().ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir_all(dir)?;
    let room = tempfile::Builder::new().prefix(".bring-").tempdir_in(dir)?;
    let new = room.path().join("part");
    copy(from, &new, skip, done, tell)?;
    fs::rename(new, to)
}

impl Old {
    fn skip(&self) -> &'static [&'static str] { MOVES.iter().find(|known| known.id == self.id).map_or(&[], |known| known.skip) }

    fn weigh(&self) -> u64 { self.parts.iter().map(|(from, _)| weigh(from, self.skip())).sum() }

    /// Installs the program and gives it what it had. `progress` hears from 0 to 1.
    pub fn bring(&self, progress: &(dyn Fn(f32) + Sync)) -> io::Result<()> {
        let skip = self.skip();
        // First what it had: the new one must not begin from nothing if it is opened meanwhile.
        let done = AtomicU64::new(0);
        let tell = || progress(done.load(Relaxed) as f32 / self.bytes.max(1) as f32 * 0.5);
        for (from, to) in &self.parts { carry(from, to, skip, &done, &tell)?; }
        if let Some((_, here)) = HERE.iter().find(|(id, _)| *id == self.id) { for (_, to) in &self.parts { mozilla(to, here)?; } }
        for (from, to) in self.parts.iter().filter(|(from, _)| from.ends_with("extensions")) { extensions(from, to)?; }
        flatpak::install(self.id, &|now| progress(0.5 + now / 2.))?;
        if let Some(games) = &self.games { flatpak::allow(self.id, games)?; }
        Ok(())
    }
}

/// Each copy of Firefox or Thunderbird has a profile of its own, known by where the copy is installed. The one in use
/// becomes the one of every copy.
fn mozilla(dir: &Path, here: &str) -> io::Result<()> {
    let file = dir.join("profiles.ini");
    let _ = fs::remove_file(dir.join("installs.ini"));
    let new = profiles(&fs::read_to_string(&file)?, here);
    fs::write(file, new)
}

fn profiles(text: &str, here: &str) -> String {
    let parts: Vec<(&str, Vec<&str>)> = text.split("\n[").map(|part| { let mut lines = part.trim_start_matches('[').lines(); (lines.next().unwrap_or_default().trim_end_matches(']'), lines.filter(|line| !line.trim().is_empty()).collect()) }).collect();
    let value = |lines: &[&str], name: &str| lines.iter().find_map(|line| line.split_once('=').filter(|(known, _)| *known == name)).map(|(_, value)| value.to_owned());
    let used = parts.iter().find(|(name, _)| name.starts_with("Install")).and_then(|(_, lines)| value(lines, "Default"))
        .or_else(|| parts.iter().find(|(name, lines)| name.starts_with("Profile") && value(lines, "Default").as_deref() == Some("1")).and_then(|(_, lines)| value(lines, "Path")));
    let mut out = String::new();
    for (name, lines) in parts.iter().filter(|(name, _)| !name.is_empty() && !name.starts_with("Install")) {
        out += &format!("[{name}]\n");
        for line in lines.iter().filter(|line| !name.starts_with("Profile") || !line.starts_with("Default=")) { out += &format!("{line}\n"); }
        if name.starts_with("Profile") && used.is_some() && value(lines, "Path") == used { out += "Default=1\n"; }
        out.push('\n');
    }
    if let Some(used) = used { out += &format!("[Install{here}]\nDefault={used}\nLocked=1\n"); }
    out
}

/// What the copies of Flathub are called there: it comes from the folder they are installed in.
const HERE: &[(&str, &str)] = &[("org.mozilla.firefox", "CF146F38BCAB2D21"), ("org.mozilla.thunderbird", "BD520B11F73A6B64")];

/// The list of the extensions names the folder of each.
fn extensions(from: &Path, to: &Path) -> io::Result<()> {
    let file = to.join("extensions.json");
    let Ok(text) = fs::read_to_string(&file) else { return Ok(()) };
    fs::write(file, text.replace(&*from.to_string_lossy(), &to.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(home: &Path, file: &str, text: &str) {
        let file = home.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    #[test]
    fn what_a_program_had_is_copied_and_the_old_stays() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        write(home, "snap/chromium/common/chromium/Default/Cookies", "cookies");
        write(home, "snap/chromium/common/chromium/Default/Cache/big", "a lot of it");
        write(home, ".parsec/config.txt", "x");
        write(home, ".var/app/com.parsecgaming.parsec/.parsec/config.txt", "newer");
        write(home, ".local/share/enteauth/db", "locked");
        let all = look(home);
        assert_eq!(all.iter().map(|old| (old.name, old.weigh(), old.parts.len())).collect::<Vec<_>>(), [("Chromium", 7, 1), ("Ente Auth", 0, 0)]);
        let (from, to) = &all[0].parts[0];
        carry(from, to, CACHES, &AtomicU64::new(0), &|| {}).unwrap();
        assert_eq!(fs::read_to_string(home.join(".var/app/org.chromium.Chromium/config/chromium/Default/Cookies")).unwrap(), "cookies");
        assert!(!to.join("Default/Cache").exists() && from.join("Default/Cache/big").exists());
        assert!(!look(home).iter().any(|old| old.name == "Chromium"));
    }

    #[test]
    fn steam_keeps_its_games_where_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        write(&home, ".local/share/Steam/config/loginusers.vdf", "me");
        write(&home, ".local/share/Steam/steamapps/common/Game/data", "big");
        write(&home, ".steam/registry.vdf", "r");
        std::os::unix::fs::symlink(home.join(".local/share/Steam"), home.join(".steam/root")).unwrap();
        let all = look(&home);
        assert_eq!((all.len(), all[0].weigh(), all[0].games.as_deref()), (1, 3, Some(&*home.join(".local/share/Steam/steamapps"))));
    }

    #[test]
    fn firefox_opens_the_profile_that_was_in_use() {
        let old = "[Install4F96D1932A9F858E]\nDefault=ab.default-release\nLocked=1\n\n[Profile1]\nName=default\nIsRelative=1\nPath=zz.default\nDefault=1\n\n[Profile0]\nName=default-release\nIsRelative=1\nPath=ab.default-release\n\n[General]\nStartWithLastProfile=1\nVersion=2\n";
        let new = profiles(old, "0123456789ABCDEF");
        assert!(new.contains("Path=ab.default-release\nDefault=1\n"), "{new}");
        assert!(!new.contains("4F96D1932A9F858E") && !new.contains("Path=zz.default\nDefault"), "{new}");
        assert!(new.ends_with("[Install0123456789ABCDEF]\nDefault=ab.default-release\nLocked=1\n"), "{new}");
    }
}
