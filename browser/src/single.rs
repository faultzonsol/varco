//! One browser for each folder of its files: started again, it asks the one that runs to open
//! what it was given, and ends.
//!
//! The first holds a lock on a file, which goes with it however it ends. The others leave a
//! request in the `asks` folder, which it watches: nothing listens on the network, and only who
//! can write in the person's own folder can ask.

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};

use notify::Watcher as _;
use serde::{Deserialize, Serialize};

/// What a second start was given.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub urls: Vec<String>,
    pub private: bool,
}

pub enum Start {
    /// The only one, as long as this file is open.
    First(Option<File>),
    /// The one that runs has been asked.
    Asked,
}

fn asks(dir: &Path) -> PathBuf {
    dir.join("asks")
}

pub fn start(dir: &Path, request: &Request) -> Start {
    let _ = fs::create_dir_all(asks(dir));
    let lock = match File::create(dir.join("lock")) {
        Ok(lock) => lock,
        Err(why) => {
            eprintln!("{} can't be written: {why}", dir.display());
            return Start::First(None);
        }
    };
    match lock.try_lock() {
        Err(TryLockError::WouldBlock) => {
            let name = asks(dir).join(std::process::id().to_string());
            let written = serde_json::to_vec(request)
                .map_err(std::io::Error::other)
                .and_then(|text| fs::write(name.with_extension("new"), text))
                .and_then(|()| fs::rename(name.with_extension("new"), name.with_extension("json")));
            if let Err(why) = written {
                eprintln!("the browser that runs could not be asked: {why}");
            }
            Start::Asked
        }
        // (Some network folders have no locks.)
        _ => {
            // Left for one that has ended since.
            take(dir);
            Start::First(Some(lock))
        }
    }
}

/// The requests there are, each only once.
pub fn take(dir: &Path) -> Vec<Request> {
    let files = fs::read_dir(asks(dir)).into_iter().flatten().flatten().map(|file| file.path());
    files
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| {
            let text = fs::read(&path).ok()?;
            fs::remove_file(&path).ok()?;
            serde_json::from_slice(&text).ok()
        })
        .collect()
}

/// Calls `heard` when there may be requests, as long as what it gives back is kept.
pub fn watch(dir: &Path, heard: impl Fn() + Send + 'static) -> Option<notify::RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|event| !event.kind.is_access()) {
            heard();
        }
    })
    .ok()?;
    watcher.watch(&asks(dir), notify::RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_second_asks_the_first() {
        let dir = std::env::temp_dir().join(format!("varco-single-{}", std::process::id()));
        let request = Request { urls: vec!["https://example.com/".into()], private: true };
        let Start::First(Some(lock)) = start(&dir, &Request::default()) else { panic!("not the first") };
        let (tell, told) = std::sync::mpsc::channel();
        let watcher = watch(&dir, move || {
            let _ = tell.send(());
        }).expect("watches");
        assert!(matches!(start(&dir, &request), Start::Asked));
        told.recv_timeout(std::time::Duration::from_secs(10)).expect("hears of it");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(take(&dir), [request]);
        assert_eq!(take(&dir), []);
        drop((lock, watcher));
        assert!(matches!(start(&dir, &Request::default()), Start::First(Some(_))));
        let _ = fs::remove_dir_all(&dir);
    }
}
