//! The session file of earlier versions, which was not encrypted. It is read once and goes away as soon as the system's
//! secret storage has what it held.
use std::{fs, io, path::{Path, PathBuf}};

use grammers_session::storages::SqliteSession;

use crate::vault::Session;

pub fn file() -> Option<PathBuf> {
    let file = dirs::data_dir()?.join("varco-chat/session.sqlite");
    // A link would make this read, and then delete, something else.
    file.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() > 0).then_some(file)
}

pub async fn read(file: &Path) -> Option<Session> {
    Session::of(&SqliteSession::open(file).await.ok()?)
}

pub fn remove(file: &Path) -> io::Result<()> {
    for suffix in ["-wal", "-shm", "-journal", ""] {
        match fs::remove_file(file.with_file_name(format!("session.sqlite{suffix}"))) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    // Only when nothing else is in it.
    let _ = file.parent().map(fs::remove_dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use grammers_session::Session as _;

    #[test]
    fn an_earlier_session_is_read_and_its_file_goes() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("varco-chat/session.sqlite");
        fs::create_dir(file.parent().unwrap()).unwrap();
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let old = SqliteSession::open(&file).await.unwrap();
            let mut dc = old.dc_option(3).unwrap().unwrap();
            dc.auth_key = Some([9; 256]);
            old.set_dc_option(&dc).await.unwrap();
            old.set_home_dc_id(3).await.unwrap();
            drop(old);
            let session = read(&file).await.unwrap();
            assert_eq!((session.home, session.keys.len(), session.keys[0].0), (3, 1, 3));
        });
        remove(&file).unwrap();
        assert!(!file.parent().unwrap().exists());
    }
}
