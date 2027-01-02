//! The applications of this computer: Varco's own, then the desktop files in the XDG data
//! directories, in desktop file ID order of precedence.

use std::{collections::HashSet, env, io, os::unix::fs::PermissionsExt, path::{Path, PathBuf}, process::Command};

use freedesktop_desktop_entry::{DesktopEntry, Iter};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Program {
    /// The desktop file's name without its ending. For Varco's own also the program and the `app_id`.
    pub id: String,
    pub name: String,
    /// The `app_id` of its windows, when the desktop file says it.
    pub window: String,
    /// The picture its desktop file names. Varco's own are in the shared set.
    pub picture: Option<PathBuf>,
    /// In small letters: name, kind and keywords.
    pub words: String,
    /// The program it runs, then what its desktop file always tells it.
    pub run: Vec<String>,
    /// What it can open, as MIME types.
    pub types: Vec<String>,
    /// Its desktop file. `None` runs the program named by `id`.
    pub file: Option<PathBuf>,
}

/// These have no desktop file in the image, or need none to be found in a development session.
const OWN: &[(&str, &str, &str)] = &[
    ("varco", "Browser", "varco web internet www pages"),
    ("varco-files", "Files", "home folder documents file manager"),
    ("varco-terminal", "Terminal", "console shell command line bash"),
    ("varco-settings", "Settings", "preferences panel clock wifi sound bluetooth"),
];

impl Program {
    fn own((id, name, words): &(&str, &str, &str)) -> Self {
        Self { id: (*id).into(), name: (*name).into(), window: (*id).into(), picture: None, words: format!("{name} {words}").to_lowercase(), run: vec![(*id).into()], types: Vec::new(), file: None }
    }

    /// Whether `window` is one of its windows, by `app_id`.
    pub fn owns(&self, window: &str) -> bool {
        self.id.eq_ignore_ascii_case(window) || self.window.eq_ignore_ascii_case(window) || (self.id == "varco" && window == "varco-browser")
    }

    /// Starts it. The program lives on by itself.
    pub fn open(&self) -> io::Result<()> {
        match &self.file {
            None => start(Command::new(&self.id)),
            // GIO handles field codes, terminal selection and D-Bus activation.
            Some(file) => {
                let mut command = Command::new("gio");
                command.arg("launch").arg(file);
                crate::groups::prepare(&mut command, &self.id)?;
                spawn(command)
            }
        }
    }
}

/// Starts a program and collects it when it ends.
pub fn start(mut command: Command) -> io::Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    // The panel starts the idle lock watcher as part of the desktop.
    if name != "varco-lock" {
        crate::groups::prepare(&mut command, &name)?;
    }
    spawn(command)
}

/// Niri keyboard shortcuts replace this process with the requested app.
pub fn launch(program: &std::ffi::OsStr, args: impl Iterator<Item = std::ffi::OsString>) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    command.args(args);
    crate::groups::prepare(&mut command, &program.to_string_lossy())?;
    Err(command.exec())
}

fn spawn(mut command: Command) -> io::Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command.spawn().map_err(|error| io::Error::new(error.kind(), format!("Could not open {name}: {error}")))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Opens a file or a folder in the application made for it.
pub fn open_path(path: &Path) -> io::Result<()> {
    let end = path.extension().and_then(|end| end.to_str()).unwrap_or_default().to_lowercase();
    let own = match end.as_str() {
        _ if path.is_dir() => "varco-files",
        _ if varco_preferences::defaults::elsewhere(path) => "gio",
        "appimage" => "varco-files",
        "html" | "htm" => "varco",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "pdf"
        | "mp3" | "m4a" | "aac" | "ogg" | "oga" | "opus" | "flac" | "wav" | "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" => "varco-viewer",
        "txt" | "md" | "csv" | "tsv" | "json" | "ipynb" | "toml" | "yaml" | "yml" | "ini" | "conf" | "log" | "xml" | "css" | "js" | "ts" | "py" | "rs" | "sh" | "c" | "h" | "" => "varco-notepad",
        _ => "gio",
    };
    let mut command = Command::new(if executable(own) { own } else { "gio" });
    if command.get_program() == "gio" { command.arg("open"); }
    command.arg(path);
    start(command)
}

/// Varco's own applications that are installed, at once.
pub fn own() -> Vec<Program> { OWN.iter().filter(|(id, ..)| executable(id)).map(Program::own).collect() }

/// All of them, by name.
pub fn all() -> Vec<Program> {
    let user = env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".local/share")));
    let dirs = env::var_os("XDG_DATA_DIRS").filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let data: Vec<_> = user.into_iter().chain(env::split_paths(&dirs)).filter(|dir| dir.is_absolute()).collect();
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter()
        .filter_map(|key| env::var(key).ok()).find(|s| !s.is_empty()).unwrap_or_default();
    let mut apps = own();
    let own: HashSet<_> = OWN.iter().map(|(id, ..)| *id).collect();
    let found = discover(&data, &desktop, &locale);
    for app in &mut apps { if let Some(file) = found.iter().find(|file| file.id == app.id) { app.types.clone_from(&file.types); } }
    apps.extend(found.into_iter().filter(|app| match app.id.as_str() {
        "varco-shell" => false,
        // Its desktop file can be there without the program, in a session made from a build.
        id if id.starts_with("varco-") => !own.contains(id) && executable(id),
        id => !own.contains(id),
    }));
    apps.sort_by_cached_key(|app| app.name.to_lowercase());
    apps
}

/// The places in `apps` of those that contain every word, the names that begin with it first.
pub fn matching(apps: &[Program], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let named = |app: &Program, word: &str| app.name.to_lowercase().contains(word);
    // The keywords are not in sight: two letters of one would bring what nobody can explain.
    let known = |app: &Program, word: &str| word.chars().count() > 2 && app.words.split([' ', ';', '.']).any(|known| known.starts_with(word));
    let mut result: Vec<_> = (0..apps.len()).filter(|&i| query.split_whitespace().all(|word| named(&apps[i], word) || known(&apps[i], word))).collect();
    // Prefer a name match to a related application with the same keyword.
    result.sort_by_key(|&i| {
        let name = apps[i].name.to_lowercase();
        (!name.starts_with(&query), !name.contains(&query))
    });
    if result.is_empty() && query.chars().count() > 3 {
        // One letter wrong, missing or too many, or two that changed places.
        result = (0..apps.len()).filter(|&i| apps[i].name.to_lowercase().split_whitespace().any(|word| near(&query, word))).collect();
    }
    result
}

/// Whether `typed` is the beginning of `word` with one mistake in it.
fn near(typed: &str, word: &str) -> bool {
    let (a, b): (Vec<_>, Vec<_>) = (typed.chars().collect(), word.chars().collect());
    let at = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let rest = |i: usize, j: usize| b.get(j..).is_some_and(|rest| a.get(i..).is_some_and(|typed| rest.starts_with(typed)));
    rest(at + 1, at + 1) || rest(at, at + 1) || rest(at + 1, at)
        || (at + 1 < a.len() && a.get(at) == b.get(at + 1) && a.get(at + 1) == b.get(at) && rest(at + 2, at + 2))
}

fn discover(data: &[PathBuf], desktop: &str, locale: &str) -> Vec<Program> {
    let (locale, modifier) = locale.split_once('@').unwrap_or((locale, ""));
    let region = locale.split('.').next().unwrap_or_default();
    let language = region.split('_').next().unwrap_or_default();
    let mut locales = vec![region.to_string(), language.to_string()];
    if !modifier.is_empty() {
        locales.insert(1, format!("{language}@{modifier}"));
        locales.insert(0, format!("{region}@{modifier}"));
    }
    let desktops: Vec<_> = desktop.split(':').filter(|s| !s.is_empty()).collect();
    let visible = |names: Vec<&str>| names.iter().any(|name| desktops.contains(name));
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for app in Iter::new(data.iter().map(|dir| dir.join("applications"))).entries(Some(&locales)) {
        // A user entry with just Hidden=true masks the vendor's entire desktop file.
        if !seen.insert(app.id().to_owned()) || app.hidden() || app.no_display()
            || app.type_() != Some("Application")
            || app.only_show_in().is_some_and(|names| !visible(names))
            || app.not_show_in().is_some_and(visible)
            || app.try_exec().is_some_and(|name| !executable(name))
            || (!app.dbus_activatable() && app.exec().is_none_or(|value| value.trim().is_empty()))
        {
            continue;
        }
        let Some(name) = localized(&app, "Name", &locales).filter(|s| !s.trim().is_empty()) else { continue };
        let id = app.id().trim_end_matches(".desktop").to_owned();
        let words = format!("{name} {id} {} {}", localized(&app, "GenericName", &locales).unwrap_or_default(),
            localized(&app, "Keywords", &locales).unwrap_or_default()).to_lowercase();
        let picture = if id.starts_with("varco-") { None } else { app.icon().and_then(|icon| picture(data, icon)) };
        // `env` and what it sets come before the program. The icon and the name are for its window alone.
        let mut run = app.parse_exec().unwrap_or_default();
        if run.first().is_some_and(|word| word == "env") {
            run = run.into_iter().skip(1).skip_while(|word| word.contains('=')).collect();
        }
        let mut first = true;
        run.retain(|word| std::mem::take(&mut first) || (Some(word.as_str()) != app.icon() && word != name));
        apps.push(Program {
            types: app.mime_type().unwrap_or_default().into_iter().filter(|kind| !kind.is_empty()).map(str::to_owned).collect(),
            run,
            name: name.strip_prefix("Varco ").unwrap_or(name).to_owned(),
            window: app.startup_wm_class().unwrap_or_default().to_owned(), picture, words, file: Some(app.path.clone()), id,
        });
    }
    apps.sort_by_cached_key(|app| app.name.to_lowercase());
    apps
}

/// The largest picture of an icon in the theme every application installs into.
fn picture(data: &[PathBuf], icon: &str) -> Option<PathBuf> {
    if icon.contains('/') { return Some(PathBuf::from(icon)).filter(|path| path.is_absolute() && path.is_file()) }
    let icon = icon.trim_end_matches(".png").trim_end_matches(".svg");
    data.iter().find_map(|dir| {
        ["scalable", "512x512", "256x256", "192x192", "128x128", "96x96", "64x64", "48x48"].iter()
            .flat_map(|size| ["svg", "png"].map(|end| dir.join(format!("icons/hicolor/{size}/apps/{icon}.{end}"))))
            .chain(["svg", "png"].map(|end| dir.join(format!("pixmaps/{icon}.{end}"))))
            .find(|path| path.is_file())
    })
}

// Match country before language, and keep modifiers such as sr@latin.
fn localized<'a>(app: &'a DesktopEntry, key: &str, locales: &[String]) -> Option<&'a str> {
    let (fallback, translations) = app.groups.desktop_entry()?.0.get(key)?;
    Some(locales.iter().find_map(|locale| translations.get(locale)).unwrap_or(fallback))
}

pub fn executable(name: &str) -> bool {
    let check = |path: &Path| path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.contains('/') {
        return Path::new(name).is_absolute() && check(Path::new(name));
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default()).any(|dir| check(&dir.join(name)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    /// Varco's own applications, installed or not.
    pub fn own() -> Vec<Program> { OWN.iter().map(Program::own).collect() }

    fn apps(files: &[(&str, &str)], desktop: &str, locale: &str) -> Vec<Program> {
        let root = tempfile::tempdir().unwrap();
        for (path, data) in files {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("[Desktop Entry]\n{data}\n")).unwrap();
        }
        let dirs = ["user", "system"].map(|dir| root.path().join(dir));
        discover(&dirs, desktop, locale)
    }

    #[test]
    fn native_apps_are_searchable_in_start() {
        for (name, entry, term) in [
            ("notepad", include_str!("../../notepad/varco-notepad.desktop"), "blocco note"),
            ("monitor", include_str!("../../monitor/varco-monitor.desktop"), "processi"),
            ("viewer", include_str!("../../viewer/varco-viewer.desktop"), "pdf"),
            ("mail", include_str!("../../mail/varco-mail.desktop"), "posta"),
        ] {
            let path = format!("system/applications/varco-{name}.desktop");
            let entries = apps(&[(&path, entry.trim_start_matches("[Desktop Entry]"))], "Varco", "it_IT");
            assert_eq!(entries.len(), 1);
            assert!(entries[0].words.contains(term));
            assert!(entries[0].owns(&format!("varco-{name}")));
        }
    }

    #[test]
    fn chat_is_discoverable_by_service_name() {
        let entries = apps(&[("user/applications/varco-chat.desktop",
            include_str!("../../chat/varco-chat.desktop").trim_start_matches("[Desktop Entry]"))], "Varco", "it_IT");
        assert_eq!(entries[0].name, "Chat");
        assert!(entries[0].words.contains("telegram"));
    }

    #[test]
    fn user_entries_shadow_system_files_even_if_hidden_or_nested() {
        let entries = apps(&[
            ("user/applications/drop.desktop", "Hidden=true"),
            ("system/applications/drop.desktop", "Type=Application\nName=Removed\nExec=removed"),
            ("user/applications/tools/draw.desktop", "Type=Application\nName=Paint\nExec=paint"),
            ("system/applications/tools-draw.desktop", "Type=Application\nName=Painter\nExec=other"),
        ], "Varco", "it_IT.UTF-8");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Paint");
    }

    #[test]
    fn filters_by_kind_visibility_environment_and_activation() {
        let files = [
            ("user/applications/menu.desktop", "Type=Directory\nName=Menu\nExec=foo"),
            ("user/applications/hidden.desktop", "Type=Application\nName=Hidden\nExec=foo\nNoDisplay=true"),
            ("user/applications/other.desktop", "Type=Application\nName=Other\nExec=foo\nOnlyShowIn=KDE;"),
            ("user/applications/except.desktop", "Type=Application\nName=Except\nExec=foo\nNotShowIn=GNOME;Varco;"),
            ("user/applications/missing.desktop", "Type=Application\nName=Absent\nExec=foo\nTryExec=/no/such/tool"),
            ("user/applications/noexec.desktop", "Type=Application\nName=No exec"),
            ("user/applications/bus.desktop", "Type=Application\nName=Bus\nDBusActivatable=true"),
            ("user/applications/show.desktop", "Type=Application\nName=Here\nOnlyShowIn=sway;\nTryExec=/bin/sh\nExec=foo"),
        ];
        let entries = apps(&files, "Varco:sway", "C");
        assert_eq!(entries.iter().map(|app| app.name.as_str()).collect::<Vec<_>>(), ["Bus", "Here"]);
        let entries = apps(&files, "", "C");
        assert_eq!(entries.iter().map(|app| app.name.as_str()).collect::<Vec<_>>(), ["Bus", "Except"]);
    }

    #[test]
    fn says_what_an_entry_runs() {
        let entries = apps(&[
            ("user/applications/draw.desktop", "Type=Application\nName=Draw\nIcon=draw\nExec=env SIZE=2 draw --icon draw --new %U"),
            ("user/applications/notes.desktop", "Type=Application\nName=Notes\nExec=python3 \"/opt/my notes/main.py\" %f"),
        ], "Varco", "C");
        assert_eq!(entries[0].run, ["draw", "--icon", "--new"]);
        assert_eq!(entries[1].run, ["python3", "/opt/my notes/main.py"]);
    }

    #[test]
    fn locale_respects_country_encoding_and_modifier() {
        let files = [("user/applications/lang.desktop", "Type=Application\nExec=demo\nName=Default\nName[sr]=Language\nName[sr@latin]=Script\nName[sr_RS]=Country\nName[sr_RS@latin]=Exact")];
        for (locale, expected) in [("sr_RS.UTF-8@latin", "Exact"), ("sr_RS", "Country"), ("sr_ME@latin", "Script"), ("sr_ME", "Language"), ("fr", "Default")] {
            assert_eq!(apps(&files, "Varco", locale)[0].name, expected);
        }
    }

    #[test]
    fn search_prefers_a_name_to_a_keyword() {
        let mut apps: Vec<_> = OWN.iter().map(Program::own).collect();
        apps.push(Program::own(&("console", "Console", "terminal réseau")));
        assert_eq!(matching(&apps, "").len(), 5);
        assert_eq!(matching(&apps, "  console "), [4, 2]);
        assert_eq!(matching(&apps, "RÉSEAU Ter"), [4]);
        assert_eq!((matching(&apps, "so"), matching(&apps, "nso"), matching(&apps, "con")), (vec![4], vec![4], vec![4, 2]));
        assert!(matching(&apps, "unknown").is_empty());
        for typed in ["temrinal", "termnal", "terminall", "tarminal", "setings"] { assert_eq!(matching(&apps, typed).len(), 1, "{typed}"); }
        assert!(matching(&apps, "tremnial").is_empty());
    }

    #[test]
    fn pictures_come_from_the_shared_theme() {
        let root = tempfile::tempdir().unwrap();
        let place = root.path().join("icons/hicolor/64x64/apps");
        fs::create_dir_all(&place).unwrap();
        fs::write(place.join("draw.png"), "").unwrap();
        let data = [root.path().to_owned()];
        assert_eq!(picture(&data, "draw"), Some(place.join("draw.png")));
        assert_eq!(picture(&data, "../draw"), None);
        assert_eq!(picture(&data, "other"), None);
    }
}
