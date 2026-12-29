//! Installed applications from XDG data directories, in desktop file ID order of precedence.

use std::{collections::HashSet, env, os::unix::fs::PermissionsExt, path::{Path, PathBuf}};

use freedesktop_desktop_entry::{DesktopEntry, Iter};

use super::{Entry, Target};

pub fn installed() -> Vec<Entry> {
    let user = env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".local/share")));
    let dirs = env::var_os("XDG_DATA_DIRS").filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let paths = user.into_iter().chain(env::split_paths(&dirs)).filter(|dir| dir.is_absolute()).map(|dir| dir.join("applications"));
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter()
        .filter_map(|key| env::var(key).ok()).find(|s| !s.is_empty()).unwrap_or_default();
    discover(paths, &desktop, &locale)
}

fn discover(paths: impl Iterator<Item = PathBuf>, desktop: &str, locale: &str) -> Vec<Entry> {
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
    for app in Iter::new(paths).entries(Some(&locales)) {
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
        let categories = app.desktop_entry("Categories").unwrap_or_default();
        let icon = match app.id().trim_end_matches(".desktop") {
            "varco-notepad" => "pencil",
            "varco-desk" => "panel-top",
            "varco-monitor" => "monitor",
            "varco-viewer" => "camera",
            "varco-mail" => "chat",
            "varco-tasks" => "check",
            _ if categories.split(';').any(|c| c == "InstantMessaging") => "chat",
            _ => categories.split(';').find_map(category_icon).unwrap_or("app-window"),
        };
        let keywords = format!("{} {} {}", app.id(), localized(&app, "GenericName", &locales).unwrap_or_default(),
            localized(&app, "Keywords", &locales).unwrap_or_default());
        apps.push(Entry::new(name, icon, &keywords, Target::Desktop(app.path.clone())));
    }
    apps.sort_by_cached_key(|app| app.label.to_lowercase());
    apps
}

// Match country before language, and keep modifiers such as sr@latin.
fn localized<'a>(app: &'a DesktopEntry, key: &str, locales: &[String]) -> Option<&'a str> {
    let (fallback, translations) = app.groups.desktop_entry()?.0.get(key)?;
    Some(locales.iter().find_map(|locale| translations.get(locale)).unwrap_or(fallback))
}

pub(super) fn executable(name: &str) -> bool {
    let check = |path: &Path| path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.contains('/') {
        return Path::new(name).is_absolute() && check(Path::new(name));
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default()).any(|dir| check(&dir.join(name)))
}

fn category_icon(category: &str) -> Option<&'static str> {
    Some(match category {
        "FileManager" => "folder",
        "Network" | "WebBrowser" => "globe",
        "Settings" => "settings",
        "Audio" | "AudioVideo" => "volume-2",
        "Video" => "camera",
        "Graphics" => "palette",
        "Office" | "TextEditor" => "file",
        "Game" => "rocket",
        "System" | "Development" => "monitor",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn apps(files: &[(&str, &str)], desktop: &str, locale: &str) -> Vec<Entry> {
        let root = tempfile::tempdir().unwrap();
        for (path, data) in files {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("[Desktop Entry]\n{data}\n")).unwrap();
        }
        let dirs = ["user", "system"].map(|dir| root.path().join(dir).join("applications"));
        discover(dirs.into_iter(), desktop, locale)
    }

    #[test]
    fn native_apps_are_searchable_in_start() {
        for (name, entry, term, icon) in [
            ("notepad", include_str!("../../notepad/varco-notepad.desktop"), "blocco note", "pencil"),
            ("monitor", include_str!("../../monitor/varco-monitor.desktop"), "processi", "monitor"),
            ("viewer", include_str!("../../viewer/varco-viewer.desktop"), "pdf", "camera"),
            ("desk", include_str!("../../desk/varco-desk.desktop"), "progetti", "panel-top"),
            ("mail", include_str!("../../desk/varco-mail.desktop"), "posta", "chat"),
            ("tasks", include_str!("../../desk/varco-tasks.desktop"), "attività", "check"),
        ] {
            let path = format!("system/applications/varco-{name}.desktop");
            let entries = apps(&[(&path, entry.trim_start_matches("[Desktop Entry]"))], "Varco", "it_IT");
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].icon, icon);
            assert!(entries[0].search.contains(term));
        }
    }

    #[test]
    fn chat_is_discoverable_by_service_name() {
        let entries = apps(&[("user/applications/varco-chat.desktop",
            include_str!("../../chat/varco-chat.desktop").trim_start_matches("[Desktop Entry]"))], "Varco", "it_IT");
        assert_eq!(entries[0].label, "Varco Chat");
        assert_eq!(entries[0].icon, "chat");
        assert!(entries[0].search.contains("telegram"));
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
        assert_eq!(entries[0].label, "Paint");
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
        assert_eq!(entries.iter().map(|app| app.label.as_str()).collect::<Vec<_>>(), ["Bus", "Here"]);
        let entries = apps(&files, "", "C");
        assert_eq!(entries.iter().map(|app| app.label.as_str()).collect::<Vec<_>>(), ["Bus", "Except"]);
    }

    #[test]
    fn locale_respects_country_encoding_and_modifier() {
        let files = [("user/applications/lang.desktop", "Type=Application\nExec=demo\nName=Default\nName[sr]=Language\nName[sr@latin]=Script\nName[sr_RS]=Country\nName[sr_RS@latin]=Exact")];
        for (locale, expected) in [("sr_RS.UTF-8@latin", "Exact"), ("sr_RS", "Country"), ("sr_ME@latin", "Script"), ("sr_ME", "Language"), ("fr", "Default")] {
            assert_eq!(apps(&files, "Varco", locale)[0].label, expected);
        }
    }
}
