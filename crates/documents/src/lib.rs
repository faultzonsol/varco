//! Storage shared by desktop editors and hosts that provide their own UI.
//! Keep the last complete on-disk snapshot to detect concurrent edits.

pub mod formats;
mod preview;
#[cfg(feature = "picture")]
pub mod picture;
pub mod store;
#[cfg(all(target_os = "linux", feature = "archive"))]
pub mod archive;
#[cfg(target_os = "linux")]
pub mod choose;
#[cfg(target_os = "linux")]
pub mod transfer;
#[cfg(target_os = "linux")]
pub mod trash;
pub use formats::Kind;
pub use preview::{diff, preview};

pub const NOTES_FILE: &str = "floating-notes.md";
pub const AUTOSAVE: std::time::Duration = std::time::Duration::from_millis(500);

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::NamedTempFile;

fn base_dir(variable: &str, fallback: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(fallback)))
}

pub fn data_dir() -> Option<PathBuf> {
    base_dir("XDG_DATA_HOME", ".local/share")
}

pub fn config_dir() -> Option<PathBuf> {
    base_dir("XDG_CONFIG_HOME", ".config")
}

pub const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Document {
    path: PathBuf,
    saved: Option<Arc<str>>,
    crlf: bool,
    quick: bool,
}

fn validate(text: &str, quick: bool) -> io::Result<()> {
    if text.contains('\0')
        || (!quick && (text.len() > MAX_BYTES || text.lines().take(50001).count() > 50000))
    {
        return Err(io::Error::other(
            "Use a UTF-8 text file up to 2 MiB and 50,000 lines",
        ));
    }
    Ok(())
}

fn read(path: &Path, quick: bool) -> io::Result<(File, String)> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.read(true).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Choose a regular file"));
    }
    let mut text = String::new();
    // A host may already have a long journal. Only cap files opened in the general editor.
    let limit = if quick {
        u64::MAX
    } else {
        MAX_BYTES as u64 + 1
    };
    (&file).take(limit).read_to_string(&mut text)?;
    validate(&text, quick)?;
    Ok((file, text))
}

impl Document {
    /// A new destination is always created without overwriting an existing file.
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            saved: None,
            crlf: false,
            quick: false,
        }
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        Self::load(path, false)
    }

    fn load(path: &Path, quick: bool) -> io::Result<Self> {
        let path = path.canonicalize()?;
        let (_, text) = read(&path, quick)?;
        let crlf = text.contains("\r\n") && !text.replace("\r\n", "").contains(['\r', '\n']);
        if !quick && !crlf && text.contains('\r') {
            return Err(io::Error::other(
                "Cannot safely edit mixed or legacy line endings",
            ));
        }
        let text = if crlf {
            text.replace("\r\n", "\n")
        } else {
            text
        };
        Ok(Self {
            path,
            saved: Some(text.into()),
            crlf,
            quick,
        })
    }

    /// The caller chooses its own data directory, including for embedded use.
    pub fn quick_note(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(NOTES_FILE);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_symlink() => {
                Err(io::Error::other("Quick notes cannot be a symbolic link"))
            }
            Ok(_) => Self::load(&path, true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self {
                quick: true,
                ..Self::new(path)
            }),
            Err(e) => Err(e),
        }
    }

    /// Saves over whatever the file holds now, which goes to the trash.
    #[cfg(target_os = "linux")]
    pub fn replace(&mut self, text: &str, bin: &trash::Bin) -> io::Result<()> {
        // Follow a link to the file, as opening it does.
        let path = self.path.canonicalize()?;
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || meta.permissions().readonly() {
            return Err(io::Error::other("This file is read-only. Save a copy"));
        }
        let bytes = self.encoded(text);
        validate(&bytes, self.quick)?;
        let mut tmp = NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        tmp.write_all(bytes.as_bytes())?;
        tmp.as_file().set_permissions(meta.permissions())?;
        tmp.as_file().sync_all()?;
        let old = bin.put(&path)?;
        if let Err(error) = tmp.persist_noclobber(&path) {
            bin.restore(&old)?;
            return Err(error.error);
        }
        self.path = path;
        self.saved = Some(text.into());
        Ok(())
    }

    /// Another program has written the file, or removed it, since it was read or saved here.
    pub fn changed(&self) -> bool {
        match &self.saved {
            Some(saved) => read(&self.path, self.quick).map_or(true, |(_, now)| now != self.encoded(saved)),
            None => false,
        }
    }

    /// For a text found again after a crash: what the file held when that text was begun. If it holds
    /// something else by now, saving fails as for any change of another program's. `None`: not known.
    pub fn since(&mut self, base: Option<&str>) {
        self.saved = Some(base.unwrap_or_default().into());
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn text(&self) -> &str {
        self.saved.as_deref().unwrap_or_default()
    }

    fn encoded<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        if self.crlf {
            text.replace('\n', "\r\n").into()
        } else {
            text.into()
        }
    }

    pub fn save(&mut self, text: &str) -> io::Result<()> {
        let bytes = self.encoded(text);
        validate(&bytes, self.quick)?;
        let dir = self.path.parent().unwrap_or(Path::new("."));
        let mut tmp = NamedTempFile::new_in(dir)?;
        tmp.write_all(bytes.as_bytes())?;
        if let Some(saved) = &self.saved {
            let (file, current) = read(&self.path, self.quick)?;
            // Serialise competing Varco writers, then check we still hold the
            // original inode. Other editors may have replaced it in the meantime.
            file.try_lock().map_err(io::Error::other)?;
            let meta = file.metadata()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let now = self.path.symlink_metadata()?;
                if meta.nlink() != 1 || now.ino() != meta.ino() || now.dev() != meta.dev() {
                    return Err(io::Error::other(
                        "File replaced or hard-linked. Save a copy.",
                    ));
                }
            }
            if current != self.encoded(saved) || meta.permissions().readonly() {
                return Err(io::Error::other("File changed or read-only. Save a copy."));
            }
            tmp.as_file().set_permissions(meta.permissions())?;
            tmp.as_file().sync_all()?;
            tmp.persist(&self.path)?;
        } else {
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&self.path)?;
        }
        self.saved = Some(text.into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_journal_remains_editable() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(NOTES_FILE);
        let text = "notes\r\nmore\n".repeat(26_000);
        fs::write(&path, &text).unwrap();
        assert!(Document::open(&path).is_err());
        let mut note = Document::quick_note(tmp.path()).unwrap();
        assert_eq!(note.text(), text);
        note.save(&format!("{text}last")).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), format!("{text}last"));
    }

    #[test]
    fn quick_notes_round_trip_and_refuse_stale_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("notes");
        let mut first = Document::quick_note(&dir).unwrap();
        let mut second = first.clone();
        first.save("# Caffè\n☀️").unwrap();
        assert!(second.save("oops").is_err());
        let mut reopened = Document::quick_note(&dir).unwrap();
        assert_eq!(reopened.text(), "# Caffè\n☀️");
        reopened.save("new").unwrap();
        assert!(first.save("stale").is_err());
        assert_eq!(fs::read_to_string(first.path()).unwrap(), "new");
        fs::remove_file(first.path()).unwrap();
        assert!(reopened.save("stale").is_err());
    }

    #[test]
    fn preserves_windows_endings_and_rejects_lossy_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sample");
        fs::write(&p, "one\r\ntwo").unwrap();
        let mut doc = Document::open(&p).unwrap();
        assert_eq!(doc.text(), "one\ntwo");
        doc.save("a\nb").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"a\r\nb");
        for data in [
            vec![0],
            vec![255],
            vec![b'a'; MAX_BYTES + 1],
            b"a\r\nb\n".to_vec(),
        ] {
            fs::write(&p, &data).unwrap();
            assert!(Document::open(&p).is_err());
            assert_eq!(fs::read(&p).unwrap(), data);
        }
    }
}

#[cfg(feature = "pdf")]
pub mod pdf;
