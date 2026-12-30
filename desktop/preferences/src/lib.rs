//! Settings and Panel share this file. A new complete document replaces the old one.
pub mod password;

use serde::{Deserialize, Serialize};
use std::{env, fs, io, path::{Path, PathBuf}};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub bottom: bool,
    /// Light windows and panel. `automatic` decides instead when it is on.
    pub light: bool,
    /// Light by day, dark in the evening.
    pub automatic: bool,
    pub twelve_hour: bool,
    pub seconds: bool,
    pub plain_background: bool,
    /// One of `BACKGROUNDS`, or the absolute path of a picture. Empty for the first.
    pub background: String,
    pub quiet: bool,
    /// Applications kept in the panel, by desktop file name without its ending.
    pub pins: Vec<String>,
    /// What is in the Desktop folder, over the background.
    pub desktop_files: bool,
    /// Minutes without a key or the mouse before the screen locks. 0 for never.
    pub lock_after: u32,
    /// The keyboard layout, one of `KEYBOARDS`. Empty leaves the compositor's.
    pub keyboard: String,
}

/// xkeyboard-config's name, and what people call it.
pub const KEYBOARDS: &[(&str, &str)] = &[
    ("us", "English (US)"), ("gb", "English (UK)"), ("it", "Italian"), ("de", "German"), ("fr", "French"), ("es", "Spanish"),
    ("pt", "Portuguese"), ("br", "Portuguese (Brazil)"), ("ch", "Swiss"), ("be", "Belgian"), ("se", "Swedish"), ("no", "Norwegian"),
    ("dk", "Danish"), ("fi", "Finnish"), ("pl", "Polish"), ("cz", "Czech"), ("hu", "Hungarian"), ("ro", "Romanian"),
    ("gr", "Greek"), ("tr", "Turkish"), ("ua", "Ukrainian"), ("ru", "Russian"), ("jp", "Japanese"),
];

/// Name and the two colours of a gradient. The first is the picture that comes with the system.
pub const BACKGROUNDS: &[(&str, u32, u32)] = &[
    ("arches", 0x4b62ad, 0xe59a84),
    ("dawn", 0x5a4b8c, 0xf0a07c),
    ("lagoon", 0x0f4c75, 0x3fb8a8),
    ("meadow", 0x27543f, 0xa3b86c),
    ("graphite", 0x30343f, 0x14161b),
    ("paper", 0xeceae4, 0xcfd3dc),
];

/// What a solid background was before there were others.
const PLAIN: &str = "graphite";

impl Default for Preferences {
    fn default() -> Self {
        Self {
            bottom: true, light: false, automatic: false, twelve_hour: false, seconds: false, plain_background: false,
            background: String::new(), quiet: false,
            pins: ["varco", "varco-files", "varco-mail", "varco-notepad", "varco-terminal"].map(str::to_owned).into(),
            desktop_files: true, lock_after: 10, keyboard: String::new(),
        }
    }
}

pub fn path() -> io::Result<PathBuf> {
    folder().map(|dir| dir.join("desktop.json"))
}

/// Where the session keeps what the person chose.
pub fn folder() -> io::Result<PathBuf> {
    env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|dir| dir.join(".config")))
        .map(|dir| dir.join("varco"))
        .ok_or_else(|| io::Error::other("No configuration directory"))
}

/// Replaces `file` whole, so that a reader never sees half of it.
pub fn replace(file: &Path, contents: &[u8]) -> io::Result<()> {
    let dir = file.parent().ok_or_else(|| io::Error::other("Missing settings directory"))?;
    fs::create_dir_all(dir)?;
    let mut writer = tempfile::NamedTempFile::new_in(dir)?;
    io::Write::write_all(&mut writer, contents)?;
    writer.as_file().sync_all()?;
    writer.persist(file)?;
    Ok(())
}

impl Preferences {
    pub fn load(file: &Path) -> io::Result<Self> {
        match fs::File::open(file) {
            Ok(reader) => Ok(serde_json::from_reader(reader)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        replace(file, &serde_json::to_vec_pretty(self)?)
    }

    /// Reads the file, changes it and writes it: another program may have written since.
    pub fn change(change: impl FnOnce(&mut Self)) -> io::Result<Self> {
        let file = path()?;
        let mut prefs = Self::load(&file)?;
        change(&mut prefs);
        prefs.save(&file)?;
        Ok(prefs)
    }

    /// Whether the desktop is dark at this hour of the day.
    pub fn dark(&self, hour: u32) -> bool {
        if self.automatic { !(7..19).contains(&hour) } else { !self.light }
    }

    pub fn background(&self) -> &str {
        match self.background.as_str() {
            "" if self.plain_background => PLAIN,
            "" => BACKGROUNDS[0].0,
            name => name,
        }
    }

    /// The picture behind the windows, if the background is one that can be read.
    pub fn picture(&self) -> Option<PathBuf> {
        let name = self.background();
        let path = if name == BACKGROUNDS[0].0 {
            // Beside the programs: /usr/bin and /usr/share in the system, the staged tree in a test.
            env::current_exe().ok()?.parent()?.parent()?.join("share/varco-arches.png")
        } else {
            PathBuf::from(name)
        };
        (path.is_absolute() && path.is_file()).then_some(path)
    }

    /// The two colours that stand where there is no picture.
    pub fn colours(&self) -> (u32, u32) {
        let (_, top, bottom) = BACKGROUNDS.iter().find(|(name, ..)| *name == self.background()).unwrap_or(&BACKGROUNDS[0]);
        (*top, *bottom)
    }

    pub fn set_background(&mut self, name: &str) {
        self.plain_background = false;
        self.background = name.to_owned();
    }

    /// Whether `app` is now in the panel.
    pub fn toggle_pin(&mut self, app: &str) -> bool {
        let before = self.pins.len();
        self.pins.retain(|pin| pin != app);
        let added = self.pins.len() == before;
        if added { self.pins.push(app.to_owned()); }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_settings_and_existing_partial_documents() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("varco/desktop.json");
        assert_eq!(Preferences::load(&file).unwrap(), Preferences::default());
        assert!(Preferences::default().bottom);
        let mut prefs = Preferences { bottom: false, seconds: true, ..Default::default() };
        prefs.save(&file).unwrap();
        assert_eq!(Preferences::load(&file).unwrap(), prefs);
        prefs.bottom = true;
        prefs.save(&file).unwrap();
        assert_eq!(Preferences::load(&file).unwrap(), prefs);
        fs::write(&file, r#"{"seconds": true}"#).unwrap();
        assert_eq!(Preferences::load(&file).unwrap(), prefs);
        fs::write(&file, "{").unwrap();
        assert!(Preferences::load(&file).is_err());
    }

    #[test]
    fn a_file_of_the_first_version_keeps_its_choices() {
        let old = r#"{"bottom":false,"light":true,"twelve_hour":true,"seconds":false,"plain_background":true,"quiet":true}"#;
        let mut prefs: Preferences = serde_json::from_str(old).unwrap();
        assert!(!prefs.bottom && prefs.twelve_hour && prefs.quiet);
        assert!(!prefs.dark(23));
        assert_eq!(prefs.background(), "graphite");
        prefs.set_background("arches");
        assert_eq!(prefs.background(), "arches");
    }

    #[test]
    fn the_look_follows_the_day_only_when_asked() {
        let mut prefs = Preferences::default();
        assert!(prefs.dark(12) && prefs.dark(22));
        prefs.automatic = true;
        assert!(!prefs.dark(7) && !prefs.dark(18) && prefs.dark(19) && prefs.dark(6));
    }

    #[test]
    fn a_pin_comes_and_goes() {
        let mut prefs = Preferences::default();
        let before = prefs.pins.clone();
        assert!(prefs.toggle_pin("varco-chat"));
        assert!(!prefs.toggle_pin("varco-chat"));
        assert_eq!(prefs.pins, before);
    }
}
