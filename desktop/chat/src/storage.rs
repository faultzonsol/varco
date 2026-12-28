//! Single-user, single-process profile. Telegram sessions are credentials.
use std::{
    fs::{self, File},
    io,
    path::PathBuf,
};

pub struct Profile {
    pub database: PathBuf,
    _lock: File,
}

impl Profile {
    pub fn open() -> io::Result<Self> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::home_dir().map(|p| p.join(".local/share")))
            .ok_or_else(|| io::Error::other("Missing home directory"))?;
        Self::at(data.join("varco-chat"))
    }

    #[cfg(unix)]
    fn at(dir: PathBuf) -> io::Result<Self> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.mode() & 0o077 != 0 {
            return Err(io::Error::other("Private profile required"));
        }
        let lock = File::open(&dir)?;
        lock.try_lock()?;
        let database = dir.join("session.sqlite");
        if !database.try_exists()? {
            File::options()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&database)?;
        }
        let db = database.symlink_metadata()?;
        if !db.is_file() || db.nlink() != 1 || db.mode() & 0o077 != 0 || db.uid() != meta.uid() {
            return Err(io::Error::other("Private database required"));
        }
        Ok(Self { database, _lock: lock })
    }

    #[cfg(not(unix))]
    fn at(_: PathBuf) -> io::Result<Self> {
        Err(io::Error::other("Private profile requires Unix"))
    }

    // Only after Telegram has confirmed sign-out and the SQLite connection is gone.
    pub fn remove(self) -> io::Result<()> {
        for suffix in ["-wal", "-shm", "-journal", ""] {
            let path = self.database.with_file_name(format!("session.sqlite{suffix}"));
            if let Err(e) = fs::remove_file(path)
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(e);
            }
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn exclusive_private_profile_and_logout() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("chat");
        let p = Profile::at(dir.clone()).unwrap();
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(p.database.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(Profile::at(dir.clone()).is_err());
        fs::write(dir.join("unrelated"), "keep").unwrap();
        p.remove().unwrap();
        assert!(!dir.join("session.sqlite").exists());
        assert!(dir.join("unrelated").exists());
        assert!(Profile::at(dir).is_ok());
    }

    #[test]
    fn sqlite_session_reopens_offline() {
        use grammers_session::{Session, storages::SqliteSession};
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("chat");
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let profile = Profile::at(dir.clone()).unwrap();
                let session = SqliteSession::open(&profile.database).await.unwrap();
                session.set_home_dc_id(3).await.unwrap();
                drop(session);
                drop(profile);
                let reopened = Profile::at(dir).unwrap();
                let session = SqliteSession::open(&reopened.database).await.unwrap();
                assert_eq!(session.home_dc_id().unwrap(), 3);
                drop(session);
                reopened.remove().unwrap();
            });
    }

    #[test]
    fn rejects_shared_directory_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("public");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Profile::at(dir.clone()).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        symlink(&dir, tmp.path().join("link")).unwrap();
        assert!(Profile::at(tmp.path().join("link")).is_err());
        symlink(tmp.path(), dir.join("session.sqlite")).unwrap();
        assert!(Profile::at(dir).is_err());
    }
}
