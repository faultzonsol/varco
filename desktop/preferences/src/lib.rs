//! Settings and Panel share this file. A new complete document replaces the old one.
use serde::{Deserialize, Serialize};
use std::{env, fs, io, path::{Path, PathBuf}};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub bottom: bool,
    pub light: bool,
    pub twelve_hour: bool,
    pub seconds: bool,
    pub plain_background: bool,
    pub quiet: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self { bottom: true, light: false, twelve_hour: false, seconds: false, plain_background: false, quiet: false }
    }
}

pub fn path() -> io::Result<PathBuf> {
    env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|dir| dir.join(".config")))
        .map(|dir| dir.join("varco/desktop.json"))
        .ok_or_else(|| io::Error::other("No configuration directory"))
}

impl Preferences {
    pub fn load(file: &Path) -> io::Result<Self> {
        match fs::File::open(file) {
            Ok(reader) => Ok(serde_json::from_reader(reader)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(self, file: &Path) -> io::Result<()> {
        let dir = file.parent().ok_or_else(|| io::Error::other("Missing settings directory"))?;
        fs::create_dir_all(dir)?;
        let mut writer = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut writer, &self)?;
        writer.as_file().sync_all()?;
        writer.persist(file)?;
        Ok(())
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
}
