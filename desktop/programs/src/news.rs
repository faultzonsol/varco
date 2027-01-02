//! Whether something newer is there. Flatpak knows for its apps. An AppImage may say in itself where its
//! next version will be (github.com/AppImage/AppImageSpec, "Update information"), and many do not.
use std::{fs, io::{self, Read}, path::Path};

use serde_json::Value;
use sha1::{Digest as _, Sha1};

use crate::{Kind, Program, Seen, State, appimage::{self, Store}, flat, flatpak, web};

const SILENT: &str = "This app does not say where its new versions are. To change it, download it again from where you got it.";

/// `1.2.3` in `Some App-1.2.3-beta`.
pub fn version(name: &str) -> String {
    name.split(['-', '_', ' ']).map(|part| part.strip_prefix(['v', 'V']).unwrap_or(part))
        .find(|part| part.split('.').take(2).filter(|piece| piece.starts_with(|c: char| c.is_ascii_digit())).count() == 2).unwrap_or_default().to_owned()
}

/// The words of a little HTML, a line for each of its parts.
pub fn words(html: &str) -> String {
    let (mut out, mut tag) = (String::new(), false);
    for c in html.replace("<li>", "\n• ").replace("</p>", "\n").chars() {
        match c { '<' => tag = true, '>' if tag => tag = false, c if !tag => out.push(c), _ => {} }
    }
    let out = out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    out.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

pub fn flatpaks(all: &[Program]) -> Seen {
    let apps: Vec<_> = all.iter().filter(|program| program.kind == Kind::Flatpak && program.id != flat("")).collect();
    if apps.is_empty() { return Seen::new() }
    let newer = match flatpak::newer() {
        Ok(newer) => newer,
        Err(error) => return apps.iter().map(|app| (app.id.clone(), (State::Unknown(format!("Flathub could not be asked. {error}")), None))).collect(),
    };
    let mut seen: Seen = apps.iter().map(|app| {
        let found = newer.iter().find(|(id, _)| flat(id) == app.id);
        (app.id.clone(), found.map_or((State::Current, None), |(id, version)| {
            // A new build of the same version: its notes are not news.
            let name = if version.is_empty() || *version == app.version { "a newer build".to_owned() } else { version.clone() };
            (State::Available(name), if *version == app.version { None } else { flatpak::notes(id) })
        }))
    }).collect();
    if newer.iter().any(|(id, _)| !seen.contains_key(&flat(id))) {
        seen.insert(flat(""), (State::Available("newer".into()), Some("Libraries and drivers that the apps use, with their security fixes.".into())));
    }
    seen
}

/// Where an AppImage says that its next versions are.
#[derive(Debug, PartialEq)]
enum From { Zsync(String), GitHub { user: String, repo: String, tag: String, name: String } }

fn from(text: &str) -> Option<From> {
    let parts: Vec<_> = text.trim_matches(['\0', ' ', '\n']).split('|').collect();
    let named = |part: &str| !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c));
    match parts.as_slice() {
        ["zsync", url] if url.starts_with("https://") => Some(From::Zsync((*url).into())),
        ["gh-releases-zsync", user, repo, tag, name] if named(user) && named(repo) && named(tag) && !name.is_empty() =>
            Some(From::GitHub { user: (*user).into(), repo: (*repo).into(), tag: (*tag).into(), name: (*name).into() }),
        _ => None,
    }
}

/// The text of the section where it is said, read from the file: nothing of it runs.
fn section(file: &mut (impl Read + io::Seek), wanted: &[u8]) -> Option<String> {
    let mut read = |at: u64, long: usize| { let mut bytes = vec![0; long]; file.seek(io::SeekFrom::Start(at)).ok()?; file.read_exact(&mut bytes).ok()?; Some(bytes) };
    let long = |bytes: &[u8], at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    let head = read(0, 64)?;
    let (table, count, names) = (long(&head, 40)?, usize::from(u16::from_le_bytes([head[60], head[61]])), usize::from(u16::from_le_bytes([head[62], head[63]])));
    let sections = read(table, count.checked_mul(64)?)?;
    let one = |i: usize| sections.get(i * 64..i * 64 + 64);
    let strings = one(names)?;
    let strings = read(long(strings, 24)?, usize::try_from(long(strings, 32)?).ok().filter(|long| *long < 1 << 20)?)?;
    let found = (0..count).filter_map(one).find(|section| {
        let at = u32::from_le_bytes(section[..4].try_into().expect("Four bytes")) as usize;
        strings.get(at..).is_some_and(|name| name.split(|byte| *byte == 0).next() == Some(wanted))
    })?;
    let text = read(long(found, 24)?, usize::try_from(long(found, 32)?).ok().filter(|long| *long < 1 << 16)?)?;
    Some(String::from_utf8_lossy(text.split(|byte| *byte == 0).next()?).into_owned())
}

/// `*` is any letters.
fn alike(pattern: &str, name: &str) -> bool {
    let Some((first, rest)) = pattern.split_once('*') else { return pattern == name };
    let Some(mut name) = name.strip_prefix(first) else { return false };
    let mut parts: Vec<_> = rest.split('*').collect();
    let last = parts.pop().unwrap_or_default();
    for part in parts { let Some(at) = name.find(part) else { return false }; name = &name[at + part.len()..]; }
    name.ends_with(last)
}

/// The newest version, as its maker describes it.
#[derive(Debug, PartialEq)]
struct Newest { url: String, name: String, bytes: u64, sha1: String }

fn newest(head: &[u8], at: &str) -> Option<Newest> {
    let end = head.windows(2).position(|two| two == b"\n\n")?;
    let head = std::str::from_utf8(&head[..end]).ok()?;
    let field = |name: &str| head.lines().find_map(|line| line.split_once(": ").filter(|(known, _)| *known == name).map(|(_, value)| value.trim()));
    let (url, name) = (field("URL")?, field("Filename").unwrap_or_default());
    // Most give only the name: it is beside this file.
    let url = if url.starts_with("https://") { url.to_owned() } else if url.contains("://") || url.starts_with('/') { return None } else { format!("{}/{url}", at.rsplit_once('/')?.0) };
    let sha1 = field("SHA-1")?.to_lowercase();
    let sane = sha1.len() == 40 && sha1.bytes().all(|c| c.is_ascii_hexdigit());
    Some(Newest { name: if name.is_empty() { url.rsplit('/').next()?.to_owned() } else { name.rsplit('/').next()?.to_owned() }, url, bytes: field("Length")?.parse().ok()?, sha1 }).filter(|_| sane)
}

fn ask(from: From) -> io::Result<(Newest, String, Option<String>)> {
    let strange = || io::Error::other("The place of its new versions does not answer as it should.");
    let (url, version, notes) = match from {
        From::Zsync(url) => (url, String::new(), None),
        From::GitHub { user, repo, tag, name } => {
            let releases = format!("https://api.github.com/repos/{user}/{repo}/releases");
            let any = tag == "latest-pre" || tag == "latest-all";
            let asked = if any { format!("{releases}?per_page=10") } else if tag == "latest" { format!("{releases}/latest") } else { format!("{releases}/tags/{tag}") };
            let all: Value = serde_json::from_slice(&web::get(&asked)?)?;
            let release = if any { all.as_array().and_then(|all| all.iter().find(|release| tag == "latest-all" || release["prerelease"] == true)) } else { Some(&all) }.ok_or_else(strange)?;
            let url = release["assets"].as_array().into_iter().flatten().filter(|asset| asset["name"].as_str().is_some_and(|known| alike(&name, known)))
                .find_map(|asset| asset["browser_download_url"].as_str()).ok_or_else(strange)?;
            let text = |name: &str| release[name].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
            (url.to_owned(), text("tag_name").unwrap_or_default().trim_start_matches('v').to_owned(), text("body").or_else(|| text("html_url")))
        }
    };
    let newest = newest(&web::get(&url)?, &url).ok_or_else(strange)?;
    Ok((newest, version, notes))
}

fn sha1(file: &Path) -> io::Result<String> {
    let (mut file, mut hash, mut part) = (fs::File::open(file)?, Sha1::new(), vec![0; 256 * 1024]);
    loop {
        let n = file.read(&mut part)?;
        if n == 0 { return Ok(format!("{:x}", hash.finalize())) }
        hash.update(&part[..n]);
    }
}

pub fn appimage(id: &str) -> (State, Option<String>) {
    let Ok(file) = Store::user().and_then(|store| store.file(id)) else { return (State::Unknown("This app has changed since it was installed.".into()), None) };
    let Some(from) = fs::File::open(&file).ok().and_then(|mut file| section(&mut file, b".upd_info")).and_then(|text| from(&text)) else { return (State::Unknown(SILENT.into()), None) };
    match ask(from) {
        Ok((newest, ..)) if sha1(&file).is_ok_and(|now| now == newest.sha1) => (State::Current, None),
        Ok((newest, tag, notes)) => {
            let name = version(Path::new(&newest.name).file_stem().unwrap_or_default().to_string_lossy().as_ref());
            (State::Available(if !name.is_empty() { name } else if !tag.is_empty() { tag } else { "a newer one".into() }), notes)
        }
        Err(error) => (State::Unknown(format!("Its new versions could not be looked for. {error}")), None),
    }
}

/// Puts the newest version in the place of this one. The old one goes only when the new one is whole.
pub fn replace(id: &str, progress: &(dyn Fn(f32) + Sync)) -> io::Result<()> {
    let store = Store::user()?;
    let file = store.file(id)?;
    let from = section(&mut fs::File::open(&file)?, b".upd_info").and_then(|text| from(&text)).ok_or_else(|| io::Error::other(SILENT))?;
    let (newest, ..) = ask(from)?;
    if sha1(&file)? == newest.sha1 { return Ok(()) }
    let room = tempfile::tempdir_in(file.parent().ok_or(io::ErrorKind::NotFound)?)?;
    let name = if appimage::matches(Path::new(&newest.name)) { newest.name.clone() } else { format!("{}.AppImage", newest.name) };
    let new = room.path().join(name);
    web::download(&newest.url, &new, newest.bytes, progress)?;
    if new.metadata()?.len() != newest.bytes || sha1(&new)? != newest.sha1 { return Err(io::Error::other("The download is not whole. Nothing was changed.")) }
    let new = store.replace(id, &new)?;
    // Its place in the panel is by this name.
    let (before, now) = (format!("appimage-{id}"), format!("appimage-{new}"));
    let pinned = varco_preferences::path().and_then(|file| varco_preferences::Preferences::load(&file)).is_ok_and(|prefs| prefs.pins.contains(&before));
    if pinned && let Err(error) = varco_preferences::Preferences::change(|prefs| for pin in &mut prefs.pins { if *pin == before { pin.clone_from(&now); } }) { eprintln!("The panel keeps the old version: {error}"); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_the_next_version_is() {
        assert_eq!(from("zsync|https://example.org/a.zsync\0\0"), Some(From::Zsync("https://example.org/a.zsync".into())));
        assert_eq!(from("gh-releases-zsync|me|app|latest|App-*x86_64.AppImage.zsync"), Some(From::GitHub { user: "me".into(), repo: "app".into(), tag: "latest".into(), name: "App-*x86_64.AppImage.zsync".into() }));
        for bad in ["", "zsync|http://example.org/a", "pling-v1-zsync|1|a", "gh-releases-zsync|me/../you|app|latest|a"] { assert_eq!(from(bad), None, "{bad}"); }
        assert!(alike("App-*x86_64.AppImage.zsync", "App-1.2-x86_64.AppImage.zsync") && alike("a*b*c", "a1b2c") && alike("a", "a"));
        assert!(!alike("App-*x86_64.AppImage.zsync", "App-1.2-aarch64.AppImage.zsync") && !alike("a*b", "b"));
    }

    #[test]
    fn what_the_maker_says_of_it() {
        let head = b"zsync: 0.6.2\nFilename: App-1.3.AppImage\nLength: 12\nURL: App-1.3.AppImage\nSHA-1: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n\n\x01\x02";
        let found = newest(head, "https://example.org/files/a.zsync").unwrap();
        assert_eq!((found.url.as_str(), found.bytes, found.sha1.len()), ("https://example.org/files/App-1.3.AppImage", 12, 40));
        assert_eq!(newest(&head.to_vec().iter().map(|c| if *c == b'U' { b'X' } else { *c }).collect::<Vec<_>>(), "https://a/b"), None);
        assert_eq!((version("Some App-1.2.3"), version("App_v2.0-beta"), version("nvim-linux-x86_64.appimage")), ("1.2.3".into(), "2.0".into(), String::new()));
        assert_eq!(words("<p>Fixes &amp; more:</p><ul><li>One</li><li>Two</li></ul>"), "Fixes & more:\n• One\n• Two");
    }

    #[test]
    fn a_section_is_read_from_the_file() {
        // A head, the names, the words, then three sections.
        let names = b"\0.upd_info\0.shstrtab\0";
        let text = b"zsync|https://example.org/a\0\0\0";
        let table = 64 + names.len() + text.len();
        let mut file = vec![0; 64];
        file[40..48].copy_from_slice(&(table as u64).to_le_bytes());
        (file[60], file[62]) = (3, 2);
        file.extend(names);
        file.extend(text);
        let entry = |name: u32, at: usize, long: usize| { let mut entry = [0; 64]; entry[..4].copy_from_slice(&name.to_le_bytes()); entry[24..32].copy_from_slice(&(at as u64).to_le_bytes()); entry[32..40].copy_from_slice(&(long as u64).to_le_bytes()); entry };
        for section in [entry(0, 0, 0), entry(1, 64 + names.len(), text.len()), entry(11, 64, names.len())] { file.extend(section); }
        assert_eq!(section(&mut io::Cursor::new(&file), b".upd_info").as_deref(), Some("zsync|https://example.org/a"));
        assert_eq!(section(&mut io::Cursor::new(&file), b".other"), None);
        assert_eq!(section(&mut io::Cursor::new(&file[..100]), b".upd_info"), None);
    }
}
