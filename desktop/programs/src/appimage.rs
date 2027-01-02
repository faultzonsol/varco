//! User-local type 2 AppImages. Inspection and installation never run the download.
//! The digest identifies the reviewed bytes, not the publisher.
use sha2::{Digest, Sha256};
use std::fs::{self, File, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

#[derive(Clone, Debug)]
pub struct AppImage {
    pub name: String,
    pub id: String,
    pub bytes: u64,
}

pub fn matches(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("appimage"))
}

fn label(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = stem.strip_suffix("-x86_64").unwrap_or(&stem);
    name.chars()
        .filter(|c| c.is_alphanumeric() || " ._()+-".contains(*c))
        .take(80)
        .collect::<String>()
        .trim()
        .to_string()
}

fn regular(path: &Path) -> io::Result<File> {
    let f = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("Choose a regular file."));
    }
    Ok(f)
}

fn digest(path: &Path, mut out: impl Write) -> io::Result<(String, u64)> {
    let mut f = regular(path)?;
    let len = f.metadata()?.len();
    let mut head = [0; 64];
    if f.read_exact(&mut head).is_err()
        || &head[..7] != b"\x7fELF\x02\x01\x01"
        || &head[8..11] != b"AI\x02"
        || head[18..20] != [62, 0]
    {
        return Err(io::Error::other(
            "Choose a type 2 AppImage for Linux x86-64.",
        ));
    }
    // The type 2 runtime ends at the end of the ELF section table. The
    // runtime itself can contain the magic string even in a partial download.
    let table = u64::from_le_bytes(head[40..48].try_into().unwrap());
    let stride = u16::from_le_bytes([head[58], head[59]]) as u64;
    let count = u16::from_le_bytes([head[60], head[61]]) as u64;
    let incomplete = || io::Error::other("The AppImage looks incomplete. Download it again.");
    let offset = table
        .checked_add(stride * count)
        .filter(|n| *n < len)
        .ok_or_else(incomplete)?;
    let mut sb = [0; 96];
    if table < 64
        || stride != 64
        || count == 0
        || f.read_exact_at(&mut sb, offset).is_err()
        || &sb[0..4] != b"hsqs"
        || sb[28..30] != [4, 0]
        || !(96..=len - offset).contains(&u64::from_le_bytes(sb[40..48].try_into().unwrap()))
    {
        return Err(incomplete());
    }
    let mut hash = Sha256::new();
    hash.update(head);
    out.write_all(&head)?;
    let mut buf = vec![0; 256 * 1024];
    let mut copied = head.len() as u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        copied += n as u64;
        if copied > len {
            return Err(io::Error::other("The file changed. Choose it again."));
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    if copied != len {
        return Err(incomplete());
    }
    Ok((format!("{:x}", hash.finalize()), len))
}

pub fn inspect(path: &Path) -> io::Result<AppImage> {
    let name = label(path);
    if !matches(path) || name.is_empty() {
        return Err(io::Error::other("Choose one .AppImage file."));
    }
    let (id, bytes) = digest(path, io::sink())?;
    Ok(AppImage { name, id, bytes })
}

fn valid(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn entry(name: &str, id: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec=varco-files --run-app {id}\nIcon=application-x-executable\nTerminal=false\nCategories=Utility;\nKeywords=AppImage;\n"
    )
}

pub struct Store(PathBuf);

impl Store {
    pub fn user() -> io::Result<Self> {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::home_dir().map(|p| p.join(".local/share")))
            .map(Self)
            .ok_or_else(|| io::Error::other("Home folder unavailable."))
    }

    fn folder(&self) -> PathBuf {
        self.0.join("varco/appimages")
    }
    fn image(&self, id: &str) -> PathBuf {
        self.folder().join(format!("{id}.AppImage"))
    }
    fn launcher(&self, id: &str) -> PathBuf {
        self.0
            .join("applications")
            .join(format!("appimage-{id}.desktop"))
    }

    fn lock(&self) -> io::Result<File> {
        fs::create_dir_all(self.folder())?;
        let lock = File::open(self.folder())?;
        lock.try_lock().map_err(|_| {
            io::Error::other("Another app is being installed or removed. Try again shortly.")
        })?;
        Ok(lock)
    }

    fn read(&self, id: &str) -> io::Result<AppImage> {
        let invalid =
            || io::Error::other("This application has changed. Check its files before continuing.");
        if !valid(id) {
            return Err(invalid());
        }
        let mut text = String::new();
        regular(&self.launcher(id))?
            .take(4096)
            .read_to_string(&mut text)?;
        let name = text
            .lines()
            .find_map(|s| s.strip_prefix("Name="))
            .ok_or_else(invalid)?;
        if entry(name, id) != text || name.is_empty() || name.chars().any(|c| c.is_control()) {
            return Err(invalid());
        }
        let bytes = regular(&self.image(id))?.metadata()?.len();
        Ok(AppImage {
            name: name.into(),
            id: id.into(),
            bytes,
        })
    }

    pub fn list(&self) -> io::Result<Vec<AppImage>> {
        let mut apps = Vec::new();
        if self.folder().try_exists()? {
            for file in fs::read_dir(self.folder())? {
                let file = file?;
                if let Some(id) = file
                    .file_name()
                    .to_str()
                    .and_then(|s| s.strip_suffix(".AppImage"))
                    && let Ok(app) = self.read(id)
                {
                    apps.push(app);
                }
            }
        }
        apps.sort_by_cached_key(|a| a.name.to_lowercase());
        Ok(apps)
    }

    pub fn install(&self, source: &Path, app: &AppImage) -> io::Result<()> {
        let _lock = self.lock()?;
        let dest = self.image(&app.id);
        let link = self.launcher(&app.id);
        if dest.symlink_metadata().is_ok() || link.symlink_metadata().is_ok() {
            return Err(io::Error::other(
                "This app or its launcher is already present. No files were replaced.",
            ));
        }
        fs::create_dir_all(self.0.join("applications"))?;
        let mut image = NamedTempFile::new_in(self.folder())?;
        if digest(source, &mut image)?.0 != app.id {
            return Err(io::Error::other(
                "The download changed. Review the file again.",
            ));
        }
        image
            .as_file()
            .set_permissions(Permissions::from_mode(0o500))?;
        image.as_file().sync_all()?;
        let mut launcher = NamedTempFile::new_in(self.0.join("applications"))?;
        launcher.write_all(entry(&app.name, &app.id).as_bytes())?;
        launcher.as_file().sync_all()?;
        image.persist_noclobber(&dest)?;
        if let Err(e) = launcher.persist_noclobber(link) {
            fs::remove_file(dest)?;
            return Err(e.error);
        }
        Ok(())
    }

    fn verified(&self, id: &str) -> io::Result<PathBuf> {
        self.read(id)?;
        let image = self.image(id);
        if digest(&image, io::sink())?.0 != id {
            return Err(io::Error::other(
                "The installed copy has changed. Check it before continuing.",
            ));
        }
        Ok(image)
    }

    /// The installed copy, if it is as it was.
    pub fn file(&self, id: &str) -> io::Result<PathBuf> {
        self.verified(id)
    }

    /// Installs `new` in the place of `id`, and gives its id. What runs from the old copy goes on.
    pub fn replace(&self, id: &str, new: &Path) -> io::Result<String> {
        let old = self.read(id)?;
        let app = inspect(new)?;
        self.install(new, &app)?;
        self.remove(&old)?;
        Ok(app.id)
    }

    pub fn remove(&self, app: &AppImage) -> io::Result<()> {
        let _lock = self.lock()?;
        let image = self.verified(&app.id)?;
        if self.read(&app.id)?.name != app.name {
            return Err(io::Error::other("The launcher changed."));
        }
        fs::remove_file(self.launcher(&app.id))?;
        fs::remove_file(image)
    }

    pub fn launch(&self, id: &str) -> io::Result<()> {
        let image = self.verified(id)?;
        crate::start(
            image.as_os_str(),
            &["--appimage-extract-and-run"],
            "The app stopped during startup. Check that it supports extract-and-run and that its libraries are installed.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(dir: &Path) -> PathBuf {
        let path = dir.join("Test app-x86_64.AppImage");
        let mut bytes = [0; 256];
        bytes[..11].copy_from_slice(b"\x7fELF\x02\x01\x01\0AI\x02");
        bytes[18] = 62;
        bytes[40] = 64;
        bytes[58] = 64;
        bytes[60] = 1;
        bytes[128..132].copy_from_slice(b"hsqs");
        bytes[156] = 4;
        bytes[168] = 128;
        fs::write(&path, bytes).unwrap();
        path
    }
    #[test]
    fn install_list_remove_keeps_original() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store(dir.path().into());
        let path = sample(dir.path());
        let app = inspect(&path).unwrap();
        assert_eq!(app.name, "Test app");
        store.install(&path, &app).unwrap();
        assert!(store.install(&path, &app).is_err());
        assert_eq!(store.list().unwrap()[0].id, app.id);
        assert!(store.verified(&app.id).is_ok());
        store.remove(&app).unwrap();
        assert!(path.exists() && store.list().unwrap().is_empty());
    }
    #[test]
    fn a_newer_copy_takes_the_place_of_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store(dir.path().into());
        let path = sample(dir.path());
        let app = inspect(&path).unwrap();
        store.install(&path, &app).unwrap();
        File::options().append(true).open(&path).unwrap().write_all(b"newer").unwrap();
        let id = store.replace(&app.id, &path).unwrap();
        let all = store.list().unwrap();
        assert!(all.len() == 1 && all[0].id == id && id != app.id);
        assert!(store.file(&app.id).is_err() && !store.launcher(&app.id).exists());
    }
    #[test]
    fn reject_invalid_sources_and_launcher_injection() {
        let dir = tempfile::tempdir().unwrap();
        let path = sample(dir.path());
        let link = dir.path().join("link.AppImage");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(inspect(&link).is_err());
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(248)
            .unwrap();
        assert!(inspect(&path).is_err());
        fs::write(&path, "text").unwrap();
        assert!(inspect(&path).is_err());
        assert!(!valid("../bad"));
        assert_eq!(label(Path::new("one\nExec=two%f.AppImage")), "oneExectwof");
    }
    #[test]
    fn changed_input_and_replaced_launcher_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store(dir.path().into());
        let path = sample(dir.path());
        let app = inspect(&path).unwrap();
        File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"changed")
            .unwrap();
        assert!(s.install(&path, &app).is_err());
        assert!(!s.image(&app.id).exists());
        s.install(&sample(dir.path()), &app).unwrap();
        fs::write(s.launcher(&app.id), "unrelated").unwrap();
        assert!(s.remove(&app).is_err());
        assert_eq!(
            fs::read_to_string(s.launcher(&app.id)).unwrap(),
            "unrelated"
        );
    }
}
