//! The places beside the list: the person's own folders, the ones they pinned, the disks.

use std::fs;
use std::path::{Path, PathBuf};
use varco_documents::transfer::display_name;
use varco_documents::trash::mounts;
use varco_system::disks::{self, Disk};

#[derive(Clone, PartialEq)]
pub struct Place {
    pub name: String,
    pub glyph: &'static str,
    pub path: PathBuf,
    /// A disk that the system can mount and let go.
    pub disk: Option<Disk>,
}

/// The folders that `user-dirs.dirs` names, else the usual ones, as far as they exist.
pub fn personal(home: &Path) -> Vec<Place> {
    let config = varco_documents::config_dir().and_then(|dir| fs::read_to_string(dir.join("user-dirs.dirs")).ok()).unwrap_or_default();
    let mut places = vec![Place { name: "Home".into(), glyph: "house", path: home.to_owned(), disk: None }];
    for (key, name, glyph) in [
        ("DESKTOP", "Desktop", "monitor"), ("DOCUMENTS", "Documents", "file-text"), ("DOWNLOAD", "Downloads", "download"),
        ("PICTURES", "Pictures", "image"), ("MUSIC", "Music", "music"), ("VIDEOS", "Videos", "video"),
    ] {
        let path = named(&config, key, home).unwrap_or_else(|| home.join(name));
        // A folder that is not used is set to the home itself.
        if path != home && path.is_dir() { places.push(Place { name: display_name(&path), glyph, path, disk: None }) }
    }
    places
}

fn named(config: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let line = format!("XDG_{key}_DIR=");
    let value = config.lines().find_map(|text| text.trim().strip_prefix(&line))?.trim_matches('"');
    Some(match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => Some(PathBuf::from(value)).filter(|path| path.is_absolute())?,
    })
}

/// Disks that were plugged in, and the computer's own.
pub fn disks() -> Vec<Place> {
    let known = disks::read();
    let mut places: Vec<_> = mounts().into_iter()
        .filter(|path| ["/media", "/run/media", "/mnt"].iter().any(|root| path.starts_with(root)))
        .filter(|path| !known.iter().any(|disk| disk.path.as_ref() == Some(path)))
        .map(|path| Place { name: display_name(&path), glyph: "hard-drive", path, disk: None }).collect();
    places.sort_by(|a, b| a.path.cmp(&b.path));
    places.dedup_by(|a, b| a.path == b.path);
    places.splice(0..0, known.into_iter().map(|disk| Place {
        name: disk.name.clone(), glyph: if disk.away { "usb" } else { "hard-drive" }, path: disk.path.clone().unwrap_or_default(), disk: Some(disk),
    }));
    places.push(Place { name: "Computer".into(), glyph: "hard-drive", path: "/".into(), disk: None });
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_have_the_names_the_person_gave() {
        let config = "# made by a tool\nXDG_DOWNLOAD_DIR=\"$HOME/Scaricati\"\nXDG_MUSIC_DIR=\"$HOME/\"\nXDG_VIDEOS_DIR=\"/data/video\"\nXDG_PICTURES_DIR=\"odd\"\n";
        let home = Path::new("/home/me");
        assert_eq!(named(config, "DOWNLOAD", home), Some("/home/me/Scaricati".into()));
        assert_eq!(named(config, "MUSIC", home).as_deref(), Some(home));
        assert_eq!(named(config, "VIDEOS", home), Some("/data/video".into()));
        assert_eq!(named(config, "PICTURES", home), None);
        assert_eq!(named(config, "DESKTOP", home), None);
    }
}
