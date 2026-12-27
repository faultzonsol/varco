//! The picture each video of a page is showing, by the number WebRender knows it by. The page has
//! the number alone: the pictures are the player's and the screen's, in the app's process.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use crate::Frame;

type NewId = Box<dyn Fn() -> u64 + Send + Sync>;

static NEW_ID: OnceLock<NewId> = OnceLock::new();
static SHOWN: Mutex<Option<HashMap<u64, Picture>>> = Mutex::new(None);

/// A decoded picture.
#[derive(Clone)]
pub enum Picture {
    /// BGRA.
    Memory(Arc<Vec<u8>>),
    /// Where the graphics card left it.
    Card(Arc<Frame>),
}

impl Picture {
    pub fn bgra(&self) -> Option<Arc<Vec<u8>>> {
        match self {
            Picture::Memory(bgra) => Some(bgra.clone()),
            Picture::Card(frame) => frame.bgra(),
        }
    }
}

fn all() -> MutexGuard<'static, Option<HashMap<u64, Picture>>> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where the numbers come from: the engine's own count of external images.
pub fn ids_from(new_id: impl Fn() -> u64 + Send + Sync + 'static) {
    let _ = NEW_ID.set(Box::new(new_id));
}

/// The picture up now under a number.
pub fn shown(id: u64) -> Option<Picture> {
    all().as_ref()?.get(&id).cloned()
}

/// A video's place on the page, for pictures of one size: WebRender reads as many bytes as the
/// first had. Dropped, its picture goes.
pub struct Shown(u64);

impl Shown {
    pub fn new() -> Option<Self> {
        Some(Self(NEW_ID.get()?()))
    }

    pub fn id(&self) -> u64 {
        self.0
    }

    pub fn show(&self, picture: Picture) {
        // The one before is let go of outside of the lock.
        let _before = all().get_or_insert_default().insert(self.0, picture);
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        let _last = all().as_mut().and_then(|all| all.remove(&self.0));
    }
}
