//! Small files of an app: its choices, and the drafts that survive a crash.

use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Whole or not at all.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.persist(path)?;
    Ok(())
}

/// What an app keeps in `$XDG_CONFIG_HOME/varco/<name>.json`. `Null` if there is none yet.
pub fn load(name: &str) -> Value {
    let read = || serde_json::from_slice(&fs::read(crate::config_dir()?.join("varco").join(name).with_extension("json")).ok()?).ok();
    read().unwrap_or_default()
}

pub fn save(name: &str, value: &Value) -> io::Result<()> {
    let dir = crate::config_dir().ok_or(io::ErrorKind::NotFound)?;
    write(&dir.join("varco").join(name).with_extension("json"), &serde_json::to_vec_pretty(value)?)
}

/// Changes one choice and leaves the others as they are.
pub fn set(name: &str, key: &str, value: Value) -> io::Result<()> {
    let mut all = load(name);
    if !all.is_object() { all = json!({}) }
    all[key] = value;
    save(name, &all)
}

/// Text that is in a window and not yet in a file. It is held while its program runs, so that a
/// second one can tell a draft in use from one left behind.
pub struct Draft {
    path: PathBuf,
    lock: File,
}

pub struct Left {
    /// The file it was for; `None`: it had no name yet.
    pub file: Option<PathBuf>,
    /// What that file held when the text was begun, for `Document::since`. Older drafts do not say.
    pub base: Option<String>,
    pub text: String,
    pub draft: Draft,
}

fn hold(path: &Path) -> io::Result<File> {
    let lock = OpenOptions::new().create(true).write(true).truncate(false).open(path.with_extension("lock"))?;
    lock.try_lock().map_err(io::Error::other)?;
    Ok(lock)
}

impl Draft {
    pub fn new(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let path = dir.join(format!("{since}-{}.json", std::process::id()));
        Ok(Self { lock: hold(&path)?, path })
    }

    pub fn write(&self, file: Option<&crate::Document>, text: &str) -> io::Result<()> {
        let (path, base) = (file.and_then(|file| file.path().to_str()), file.map(crate::Document::text));
        write(&self.path, &serde_json::to_vec(&json!({ "file": path, "base": base, "text": text }))?)
    }

    /// Its program is still open, or was until now, and wants it no more.
    pub fn discard(self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(self.path.with_extension("lock"));
        drop(self.lock);
    }

    /// The drafts whose program is gone.
    pub fn left(dir: &Path) -> Vec<Left> {
        let mut paths: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        paths.sort();
        paths.into_iter().filter(|path| path.extension().is_some_and(|end| end == "json")).filter_map(|path| {
            let lock = hold(&path).ok()?;
            // Read once it is held: until then its program may still have saved and removed it.
            let value: Value = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            Some(Left {
                file: value["file"].as_str().map(PathBuf::from),
                base: value["base"].as_str().map(str::to_owned),
                text: value["text"].as_str()?.to_owned(),
                draft: Self { path, lock },
            })
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_found_again_does_not_save_over_what_was_written_since() {
        let tmp = tempfile::tempdir().unwrap();
        let (file, drafts) = (tmp.path().join("a.txt"), tmp.path().join("drafts"));
        for (theirs, old) in [(false, false), (true, false), (true, true)] {
            fs::write(&file, "first").unwrap();
            let draft = Draft::new(&drafts).unwrap();
            draft.write(Some(&crate::Document::open(&file).unwrap()), "first, and mine").unwrap();
            // As the first drafts were, which did not say what the file held.
            if old { write(&draft.path, &serde_json::to_vec(&json!({ "file": file, "text": "first, and mine" })).unwrap()).unwrap() }
            drop(draft);
            if theirs { fs::write(&file, "first, and theirs").unwrap() }
            let left = Draft::left(&drafts).remove(0);
            let mut again = crate::Document::open(left.file.as_ref().unwrap()).unwrap();
            again.since(left.base.as_deref());
            assert_eq!((again.changed(), again.save(&left.text).is_err()), (theirs, theirs));
            assert_eq!(fs::read_to_string(&file).unwrap(), if theirs { "first, and theirs" } else { "first, and mine" });
            left.draft.discard();
        }
    }

    #[test]
    fn a_draft_is_found_only_when_its_program_is_gone() {
        let tmp = tempfile::tempdir().unwrap();
        let draft = Draft::new(tmp.path()).unwrap();
        assert!(Draft::left(tmp.path()).is_empty());
        draft.write(Some(&crate::Document::new("/home/me/a.txt".into())), "one").unwrap();
        draft.write(None, "caffè\n").unwrap();
        assert!(Draft::left(tmp.path()).is_empty(), "it is in use");
        drop(draft);
        let mut left = Draft::left(tmp.path());
        assert_eq!((left.len(), left[0].file.as_deref(), &*left[0].text), (1, None, "caffè\n"));
        assert!(Draft::left(tmp.path()).is_empty(), "it is held again");
        left.remove(0).draft.discard();
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }
}
