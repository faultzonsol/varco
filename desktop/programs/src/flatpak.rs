//! Flatpak apps from Flathub, for this person alone: nothing of the system changes and no administrator is asked.
use std::{fs, io::{self, Read as _}, path::PathBuf, process::{Command, Stdio}};

use serde_json::{Value, json};

use crate::web;

/// The image brings Flathub's address and its key.
const FLATHUB: &str = "/usr/share/flatpak/remotes.d/flathub.flatpakrepo";

#[derive(Clone, Debug, PartialEq)]
pub struct App { pub id: String, pub name: String, pub version: String, pub bytes: u64 }

/// An app of Flathub that is not here, or may be.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub summary: String,
    /// Who made the app put it there.
    pub verified: bool,
    picture: String,
}

/// An app's name as Flatpak has it, so that it is never read as an option.
fn valid(id: &str) -> bool {
    id.split('.').count() > 2 && id.len() < 256 && id.split('.').all(|part| !part.is_empty() && !part.starts_with('-') && part.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)))
}

fn flatpak(args: &[&str]) -> Command {
    let mut command = Command::new("flatpak");
    command.args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::null());
    command
}

fn answer(args: &[&str]) -> io::Result<String> {
    let done = flatpak(args).output()?;
    if done.status.success() { Ok(String::from_utf8_lossy(&done.stdout).into_owned()) } else { Err(failed(&String::from_utf8_lossy(&done.stderr))) }
}

fn failed(words: &str) -> io::Error {
    let last = words.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("Flatpak stopped.");
    io::Error::other(last.trim_start_matches("error: ").trim_start_matches("Error: ").to_owned())
}

/// `352.1 MB` in bytes. Flatpak writes a space that does not break there.
fn bytes(text: &str) -> u64 {
    let text = text.replace(|c: char| !c.is_ascii(), " ");
    let Some((number, unit)) = text.trim().split_once(' ') else { return 0 };
    let unit = match unit { "kB" | "KB" => 1e3, "MB" => 1e6, "GB" => 1e9, _ => 1. };
    (number.replace(',', ".").parse().unwrap_or(0.) * unit) as u64
}

fn listed(text: &str) -> Vec<App> {
    text.lines().filter_map(|line| {
        let mut parts = line.split('\t');
        let id = parts.next().filter(|id| valid(id))?;
        Some(App { id: id.into(), name: parts.next()?.into(), version: parts.next()?.into(), bytes: bytes(parts.next()?) })
    }).collect()
}

pub fn list() -> Vec<App> {
    answer(&["list", "--user", "--app", "--columns=application,name,version,size"]).map(|text| listed(&text)).unwrap_or_default()
}

/// Whether Flatpak is on this computer.
pub fn there() -> bool { flatpak(&["--version"]).stdout(Stdio::null()).status().is_ok_and(|status| status.success()) }

/// The names of what has a newer build, apps and what they share, with the version where it is said.
pub fn newer() -> io::Result<Vec<(String, String)>> {
    if !data().is_some_and(|dir| dir.join("repo").is_dir()) { return Ok(Vec::new()) }
    let text = answer(&["remote-ls", "--user", "--updates", "--columns=application,version"])?;
    Ok(text.lines().filter_map(|line| { let (id, version) = line.split_once('\t').unwrap_or((line, "")); valid(id).then(|| (id.to_owned(), version.trim().to_owned())) }).collect())
}

fn data() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute()).or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))?;
    Some(base.join("flatpak"))
}

pub fn picture(id: &str) -> Option<PathBuf> {
    let icons = data()?.join("exports/share/icons/hicolor");
    ["128x128", "scalable", "256x256", "64x64", "512x512", "48x48"].iter().flat_map(|size| ["png", "svg"].map(|end| icons.join(size).join("apps").join(format!("{id}.{end}")))).find(|path| path.exists())
}

/// How far it all is, from the last line of a terminal: `Installing 2/7… ████ 47%  3.1 MB/s`.
fn percent(text: &str) -> Option<f32> {
    let end = text.rfind('%')?;
    let start = text[..end].rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + 1);
    let here = (text[start..end].parse::<f32>().ok()? / 100.).min(1.);
    let line = text[..start].rsplit(['\n', '\r']).next()?;
    let steps = line.split_whitespace().find_map(|word| {
        let (step, all) = word.split_once('/')?;
        let all: f32 = all.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()?;
        Some((step.parse::<f32>().ok()?, all))
    });
    Some(match steps { Some((step, all)) if step >= 1. && step <= all => (step - 1. + here) / all, _ => here })
}

/// What a terminal shows, without what moves its cursor and paints it.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut letters = text.chars();
    while let Some(c) = letters.next() {
        match c {
            '\u{1b}' => if letters.next() == Some('[') { let _ = letters.find(|c| c.is_ascii_alphabetic()); },
            '\r' => out.push('\n'),
            c => out.push(c),
        }
    }
    out
}

/// Flatpak says how far it is only to a terminal: `script` gives it one.
fn watched(what: &str, progress: &(dyn Fn(f32) + Sync)) -> io::Result<()> {
    let mut child = Command::new("script").args(["-qefc", what, "/dev/null"]).env("LC_ALL", "C.UTF-8").env("TERM", "xterm").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut from = child.stdout.take().expect("It is a pipe");
    let (mut all, mut part, mut most) = (Vec::new(), [0; 4096], 0.);
    loop {
        let n = from.read(&mut part)?;
        if n == 0 { break }
        all.extend_from_slice(&part[..n]);
        if all.len() > 64 * 1024 { all.drain(..32 * 1024); }
        // It finds more to do on the way: what was said is not taken back.
        if let Some(now) = percent(&String::from_utf8_lossy(&part[..n])).filter(|now| *now > most) { most = now; progress(now) }
    }
    if child.wait()?.success() { return Ok(()) }
    let words = plain(&String::from_utf8_lossy(&all));
    let said = words.lines().rev().find(|line| line.trim_start().to_lowercase().starts_with("error:"));
    Err(failed(said.unwrap_or("Flatpak could not finish. Check the network and the free space, then try again.")))
}

pub fn install(id: &str, progress: &(dyn Fn(f32) + Sync)) -> io::Result<()> {
    if !valid(id) { return Err(io::Error::other("This is not the name of an app.")) }
    answer(&["remote-add", "--user", "--if-not-exists", "flathub", FLATHUB])?;
    watched(&format!("flatpak install --user -y flathub {id}"), progress)
}

/// `id` empty is what the apps share.
pub fn update(id: &str, progress: &(dyn Fn(f32) + Sync)) -> io::Result<()> {
    if id.is_empty() { return watched("flatpak update --user -y", progress) }
    if !valid(id) { return Err(io::Error::other("This is not the name of an app.")) }
    watched(&format!("flatpak update --user -y {id}"), progress)
}

/// Takes the app away, and what no other app uses. Its own files stay.
pub fn remove(id: &str) -> io::Result<()> {
    if !valid(id) { return Err(io::Error::other("This is not the name of an app.")) }
    answer(&["uninstall", "--user", "-y", "--noninteractive", id])?;
    let _ = answer(&["uninstall", "--user", "-y", "--noninteractive", "--unused"]);
    Ok(())
}

/// Lets an app see one more folder.
pub fn allow(id: &str, folder: &std::path::Path) -> io::Result<()> {
    answer(&["override", "--user", &format!("--filesystem={}", folder.display()), id]).map(drop)
}

pub fn open(id: &str) -> io::Result<()> {
    if !valid(id) { return Err(io::Error::other("This is not the name of an app.")) }
    crate::start("flatpak".as_ref(), &["run", "--user", id], "The app stopped as it opened.")
}

fn hits(answer: &Value) -> Vec<Found> {
    let text = |hit: &Value, name: &str| hit[name].as_str().unwrap_or_default().to_owned();
    answer["hits"].as_array().into_iter().flatten().filter_map(|hit| {
        let id = hit["app_id"].as_str().filter(|id| valid(id))?;
        let here = hit["arches"].as_array().is_none_or(|all| all.iter().any(|arch| arch == std::env::consts::ARCH));
        here.then(|| Found { id: id.into(), name: text(hit, "name"), summary: text(hit, "summary"), verified: hit["verification_verified"] == true, picture: text(hit, "icon") })
    }).collect()
}

/// Apps of Flathub for these words, the best first.
pub fn search(words: &str) -> io::Result<Vec<Found>> {
    let asked = json!({"query": words, "filters": [], "hits_per_page": 20}).to_string();
    Ok(hits(&serde_json::from_slice(&web::post("https://flathub.org/api/v2/search", &asked)?)?))
}

impl Found {
    /// Its icon, from the last time or from the network.
    pub fn picture(&self) -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|dir| dir.is_absolute()).or_else(|| std::env::home_dir().map(|home| home.join(".cache")))?;
        let file = base.join("varco/flathub").join(format!("{}.png", self.id));
        if file.exists() { return Some(file) }
        if !self.picture.starts_with("https://dl.flathub.org/") { return None }
        let picture = web::get(&self.picture).ok().filter(|bytes| bytes.starts_with(b"\x89PNG"))?;
        fs::create_dir_all(file.parent()?).ok()?;
        fs::write(&file, picture).ok()?;
        Some(file)
    }
}

/// What is new in the last version of an app: its words, or where they are.
pub fn notes(id: &str) -> Option<String> {
    let about: Value = serde_json::from_slice(&web::get(&format!("https://flathub.org/api/v2/appstream/{id}")).ok()?).ok()?;
    let last = &about["releases"][0];
    last["description"].as_str().map(crate::news::words).filter(|text| !text.is_empty()).or_else(|| last["url"].as_str().map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_flatpak_prints_becomes_a_list() {
        let all = listed("org.mozilla.firefox\tFirefox\t162.0.2\t352.1\u{a0}MB\n--bad\tx\ty\tz\norg.gnome.Chess\tGNOME Chess\t\t4.2 MB\n");
        assert_eq!(all, [
            App { id: "org.mozilla.firefox".into(), name: "Firefox".into(), version: "162.0.2".into(), bytes: 352_100_000 },
            App { id: "org.gnome.Chess".into(), name: "GNOME Chess".into(), version: String::new(), bytes: 4_200_000 },
        ]);
        assert!(!valid("org.x") && !valid("org.-x.y") && !valid("org.x.y; rm") && valid("com.valvesoftware.Steam"));
    }

    #[test]
    fn how_far_it_is_and_why_it_stopped() {
        assert_eq!(percent("Installing 1/1… \u{1b}[2m██\u{1b}[22m 47%  3.1\u{a0}MB/s  00:07"), Some(0.47));
        assert_eq!(percent("Installing 1/4…  90%\r\nInstalling 3/4…  \u{1b}[2m█\u{1b}[22m 50%"), Some(0.625));
        assert_eq!(percent("nothing"), None);
        let shown = plain("\u{1b}[?25l\u{1b}[1mLooking for matches…\r\u{1b}[31merror:\u{1b}[0m Nothing matches org.nope.Nope\r\n");
        assert!(shown.contains("error: Nothing matches org.nope.Nope"), "{shown:?}");
        assert_eq!(failed("warning: x\nerror: No space\n\n").to_string(), "No space");
    }

    #[test]
    fn flathubs_answer_becomes_apps() {
        let answer = json!({"hits": [
            {"app_id": "org.mozilla.firefox", "name": "Firefox", "summary": "Fast", "verification_verified": true, "icon": "https://dl.flathub.org/a.png", "arches": ["x86_64", "aarch64"]},
            {"app_id": "a.b.c", "name": "Other", "summary": null, "arches": ["riscv64"]}, {"app_id": "../x"},
        ]});
        let all = hits(&answer);
        assert_eq!(all.len(), 1);
        assert!(all[0].verified && all[0].name == "Firefox");
    }
}
