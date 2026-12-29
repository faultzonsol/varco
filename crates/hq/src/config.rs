use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::{Error, Result};

/// Where hq lives and how to authenticate. Same rules as the official CLI:
/// `HQ_URL` / `HQ_TOKEN` override the `url` / `token` fields of
/// `$XDG_CONFIG_HOME/hq/config.json` (default `~/.config/hq/config.json`;
/// `~` is `%USERPROFILE%` on Windows).
#[derive(Clone, PartialEq, Eq)]
pub struct Config {
    /// Base URL without a trailing slash, e.g. `https://hq.example.com`.
    pub url: String,
    pub token: String,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .finish()
    }
}

#[derive(Deserialize, Default)]
struct FileConfig {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    token: Option<String>,
}

impl Config {
    pub fn new(url: impl Into<String>, token: impl Into<String>) -> Self {
        Config {
            url: url.into().trim_end_matches('/').to_owned(),
            token: token.into(),
        }
    }

    /// Loads from the environment and the config file.
    pub fn load() -> Result<Self> {
        let path = Self::path();
        // A variable set to nothing (`HQ_URL=`) is no override.
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Self::resolve(path.as_deref(), env("HQ_URL"), env("HQ_TOKEN"))
    }

    /// The config file path (whether or not it exists).
    pub fn path() -> Option<PathBuf> {
        let base = match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            Some(xdg) => PathBuf::from(xdg),
            None => home_dir()?.join(".config"),
        };
        Some(base.join("hq").join("config.json"))
    }

    /// Env values win over the file; the file is only required when the env
    /// does not provide both.
    fn resolve(
        path: Option<&Path>,
        env_url: Option<String>,
        env_token: Option<String>,
    ) -> Result<Self> {
        let not_logged_in = || Error::NotLoggedIn {
            path: path.map(Path::to_path_buf),
        };
        let need_file = env_url.is_none() || env_token.is_none();
        let file = match (need_file, path) {
            (true, Some(p)) => read_file(p)?,
            _ => FileConfig::default(),
        };
        let url = env_url.or(file.url).unwrap_or_default();
        let token = env_token.or(file.token).unwrap_or_default();
        let config = Config::new(url.trim(), token.trim());
        if config.url.is_empty() || config.token.is_empty() {
            return Err(not_logged_in());
        }
        Ok(config)
    }
}

fn read_file(path: &Path) -> Result<FileConfig> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(FileConfig::default()),
        Err(e) => {
            return Err(Error::Config {
                path: path.to_owned(),
                message: e.to_string(),
            });
        }
    };
    serde_json::from_str(&text).map_err(|e| Error::Config {
        path: path.to_owned(),
        message: e.to_string(),
    })
}

fn home_dir() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        var("USERPROFILE").or_else(|| var("HOME"))
    } else {
        var("HOME")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config(name: &str, body: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("brains-hq-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.json");
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn file_then_env_override() {
        let p = temp_config(
            "a",
            r#"{"url":"https://file.example/","token":"file-token"}"#,
        );
        let c = Config::resolve(Some(&p), None, None).unwrap();
        assert_eq!(c.url, "https://file.example");
        assert_eq!(c.token, "file-token");

        let c = Config::resolve(Some(&p), Some("https://env.example".into()), None).unwrap();
        assert_eq!(c.url, "https://env.example");
        assert_eq!(c.token, "file-token");

        let c = Config::resolve(Some(&p), None, Some("env-token".into())).unwrap();
        assert_eq!(c.url, "https://file.example");
        assert_eq!(c.token, "env-token");
    }

    #[test]
    fn env_alone_needs_no_file() {
        let missing = std::env::temp_dir().join("brains-hq-definitely-missing/config.json");
        let c =
            Config::resolve(Some(&missing), Some("https://e".into()), Some("t".into())).unwrap();
        assert_eq!(c, Config::new("https://e", "t"));
        assert!(matches!(
            Config::resolve(Some(&missing), None, None),
            Err(Error::NotLoggedIn { .. })
        ));
    }

    #[test]
    fn bad_file_is_reported() {
        let p = temp_config("b", "{not json");
        assert!(matches!(
            Config::resolve(Some(&p), None, None),
            Err(Error::Config { .. })
        ));
        // ...but not when the env covers both values.
        assert!(Config::resolve(Some(&p), Some("https://e".into()), Some("t".into())).is_ok());
    }

    #[test]
    fn debug_hides_token() {
        let s = format!("{:?}", Config::new("https://x", "s3cret"));
        assert!(!s.contains("s3cret"));
    }
}
