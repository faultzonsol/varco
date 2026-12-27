//! The picture each video of a page is showing, by the number WebRender knows it by.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use crate::Frame;

type NewId = Box<dyn Fn() -> u64 + Send + Sync>;

static NEW_ID: OnceLock<NewId> = OnceLock::new();
static SHOWN: Mutex<Option<HashMap<u64, Arc<Frame>>>> = Mutex::new(None);

fn all() -> MutexGuard<'static, Option<HashMap<u64, Arc<Frame>>>> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where the numbers come from: the engine's own count of external images.
pub fn ids_from(new_id: impl Fn() -> u64 + Send + Sync + 'static) {
    let _ = NEW_ID.set(Box::new(new_id));
}

/// The picture up now under a number.
pub fn shown(id: u64) -> Option<Arc<Frame>> {
    all().as_ref()?.get(&id).cloned()
}

/// A video's place on the page. Dropped, its picture goes.
pub struct Shown(u64);

impl Shown {
    pub fn new() -> Option<Self> {
        Some(Self(NEW_ID.get()?()))
    }

    pub fn id(&self) -> u64 {
        self.0
    }

    pub fn show(&self, frame: Arc<Frame>) {
        // The one before is let go of outside of the lock.
        let _before = all().get_or_insert_default().insert(self.0, frame);
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        let _last = all().as_mut().and_then(|all| all.remove(&self.0));
    }
}
