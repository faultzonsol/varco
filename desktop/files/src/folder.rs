//! All file operations run as the session user, off the window thread.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const PREVIEW_LIMIT: usize = 64 * 1024;

pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
    pub link: bool,
    pub bytes: Option<u64>,
    pub modified: Option<SystemTime>,
}

pub struct Preview {
    pub path: PathBuf,
    pub name: String,
    pub text: String,
    pub truncated: bool,
}

impl Preview {
    fn read(path: &Path) -> io::Result<Self> {
        let unsupported = || io::Error::other("Only regular UTF-8 text files can be previewed");
        if !fs::metadata(path)?.is_file() {
            return Err(unsupported());
        }
        let mut options = OpenOptions::new();
        // A FIFO substituted after checking the type must not stall the worker.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = options.read(true).open(path)?;
        if !file.metadata()?.is_file() {
            return Err(unsupported());
        }

        let mut bytes = Vec::new();
        file.take(PREVIEW_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        let truncated = bytes.len() > PREVIEW_LIMIT;
        bytes.truncate(PREVIEW_LIMIT);
        if bytes.contains(&0) {
            return Err(unsupported());
        }
        if let Err(error) = std::str::from_utf8(&bytes) {
            if truncated && error.error_len().is_none() {
                bytes.truncate(error.valid_up_to());
            } else {
                return Err(unsupported());
            }
        }
        let text = String::from_utf8(bytes).map_err(|_| unsupported())?;
        Ok(Self { path: path.to_owned(), name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(), text, truncated })
    }
}

#[derive(Default)]
pub struct Folder {
    pub path: PathBuf,
    pub items: Vec<Item>,
    pub show_hidden: bool,
    pub hidden: usize,
    pub selected: usize,
    pub preview: Option<Preview>,
}

impl Folder {
    pub fn selection(&self) -> Option<&Path> {
        self.items.get(self.selected).map(|item| item.path.as_path())
    }

    /// Keep a file's parent open underneath its preview, including for a command-line file.
    pub fn load(path: PathBuf, hidden: bool, selection: Option<PathBuf>) -> io::Result<Self> {
        let path = if path.components().any(|part| matches!(part, std::path::Component::CurDir | std::path::Component::ParentDir)) {
            path.canonicalize()?
        } else {
            path
        };
        let (path, preview, selection) = if fs::metadata(&path)?.is_dir() {
            (path, None, selection)
        } else {
            let preview = Preview::read(&path)?;
            (path.parent().unwrap_or(Path::new("/")).to_owned(), Some(preview), Some(path))
        };

        let mut items = Vec::new();
        let mut skipped = 0;
        for result in fs::read_dir(&path)? {
            let entry = result?;
            let name = entry.file_name();
            if !hidden && name.as_encoded_bytes().starts_with(b".") {
                skipped += 1;
                continue;
            }

            // Keep broken links and raw filenames navigable. Never reopen the display string.
            let link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
            let metadata = fs::metadata(entry.path()).ok();
            let folder = metadata.as_ref().is_some_and(|meta| meta.is_dir());
            let bytes = metadata.as_ref().filter(|meta| meta.is_file()).map(|meta| meta.len());
            let modified = metadata.and_then(|meta| meta.modified().ok());
            let name = name.to_string_lossy().replace(['\n', '\r', '\t'], "�");
            items.push(Item { path: entry.path(), name, folder, link, bytes, modified });
        }
        items.sort_by_cached_key(|item| (!item.folder, item.name.to_lowercase(), item.name.clone()));
        let selected = items.iter().position(|item| Some(&item.path) == selection.as_ref()).unwrap_or_default();
        Ok(Self { path, items, selected, show_hidden: hidden, hidden: skipped, preview })
    }

    pub fn create(parent: PathBuf, hidden: bool, name: &str) -> io::Result<Self> {
        // Accept exactly one component. create_dir atomically rejects an existing name.
        if name.trim().is_empty() || Path::new(name).file_name() != Some(name.as_ref()) {
            return Err(io::Error::other("Enter a folder name without a path"));
        }
        let path = parent.join(name);
        fs::create_dir(&path)?;
        Self::load(parent, hidden || name.starts_with('.'), Some(path))
    }
}

pub fn location(value: &str, current: &Path, home: &Path) -> PathBuf {
    let path = Path::new(value);
    match path.strip_prefix("~") {
        Ok(relative) => home.join(relative),
        Err(_) => current.join(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn folders_first_hidden_files_and_selection_on_refresh() {
        let tmp = tempdir().unwrap();
        let dir = tmp.path().to_owned();
        fs::write(dir.join("Bravo"), b"three").unwrap();
        fs::write(dir.join("alpha"), b"ok").unwrap();
        fs::write(dir.join(".config"), b"").unwrap();
        fs::create_dir(dir.join("Work")).unwrap();

        let view = Folder::load(dir.clone(), false, Some(dir.join("Bravo"))).unwrap();
        assert_eq!(view.items.iter().map(|item| &*item.name).collect::<Vec<_>>(), ["Work", "alpha", "Bravo"]);
        assert_eq!(view.hidden, 1);
        assert_eq!(view.selected, 2);
        assert_eq!(view.items[2].bytes, Some(5));
        let all = Folder::load(dir, true, view.selection().map(Path::to_owned)).unwrap();
        assert_eq!(all.items.len(), 4);
        assert_eq!(all.selection(), view.selection());
    }

    #[test]
    fn creating_one_child_never_overwrites_or_escapes_the_folder() {
        let tmp = tempdir().unwrap();
        let dir = tmp.path().join("parent");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("taken"), "original").unwrap();
        for bad in ["", " ", ".", "..", "../outside", "inner/child", "dir/", "taken"] {
            assert!(Folder::create(dir.clone(), false, bad).is_err());
        }
        assert!(!tmp.path().join("outside").exists());
        assert_eq!(fs::read_to_string(dir.join("taken")).unwrap(), "original");
        let view = Folder::create(dir.clone(), false, ".New folder").unwrap();
        assert!(view.show_hidden);
        assert_eq!(view.selection(), Some(dir.join(".New folder").as_path()));
        assert!(view.selection().unwrap().is_dir());
    }

    #[test]
    fn preview_handles_utf8_boundaries_and_rejects_binary() {
        let tmp = tempdir().unwrap();
        let file = tmp.path().join("text");
        let prefix = "A".repeat(PREVIEW_LIMIT - 1);
        fs::write(&file, format!("{prefix}🌙")).unwrap();
        let view = Folder::load(file.clone(), false, None).unwrap();
        assert_eq!(view.path, tmp.path());
        assert_eq!(view.selection(), Some(file.as_path()));
        let preview = view.preview.unwrap();
        assert_eq!(preview.text, prefix);
        assert!(preview.truncated);
        for binary in [[0, 1], [0xfe, 0xff], [0xe2, 0x82]] {
            fs::write(&file, binary).unwrap();
            assert!(Preview::read(&file).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_names_broken_links_and_special_files() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;
        let tmp = tempdir().unwrap();
        let file = tmp.path().join(std::ffi::OsStr::from_bytes(b"bad\xff"));
        fs::write(&file, "notes").unwrap();
        symlink("missing", tmp.path().join("broken")).unwrap();
        let view = Folder::load(tmp.path().to_owned(), false, Some(file.clone())).unwrap();
        assert!(view.items.iter().any(|entry| entry.link));
        assert_eq!(view.selection(), Some(file.as_path()));
        assert!(Preview::read(Path::new("/dev/null")).is_err());
    }

    #[test]
    fn location_uses_home_relative_and_absolute_paths_without_evaluating_input() {
        let (dir, home) = (Path::new("/tmp"), Path::new("/home/demo"));
        assert_eq!(location("~/Documents", dir, home), home.join("Documents"));
        assert_eq!(location("hello $HOME", dir, home), dir.join("hello $HOME"));
        assert_eq!(location("/etc", dir, home), Path::new("/etc"));
    }
}
