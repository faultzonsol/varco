//! The sound of each tab: whether there is any, and silence for the tab the person mutes. Every player has a
//! [`Volume`], which the threads that feed the speakers read and tell what they played.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use servo_base::id::WebViewId;

use crate::media::lock;

/// How often it is looked at who plays.
const EVERY: Duration = Duration::from_millis(250);
/// Looks without a sound until a tab is quiet: a pause between two words is not the end.
const QUIET_AFTER: u32 = 6;

type Tell = Box<dyn Fn(WebViewId, bool) + Send>;

static TELL: Mutex<Option<Tell>> = Mutex::new(None);
static PLAYERS: Mutex<Vec<Weak<Volume>>> = Mutex::new(Vec::new());
static MUTED: Mutex<Option<HashSet<WebViewId>>> = Mutex::new(None);

pub(crate) struct Volume {
    page: Option<WebViewId>,
    /// The page's own: its element's volume, 0 while that is muted.
    level: AtomicU32,
    /// The person has muted the tab.
    muted: AtomicBool,
    heard: AtomicBool,
}

impl Volume {
    /// That of a new player of `page`.
    pub(crate) fn new(page: Option<WebViewId>) -> Arc<Volume> {
        let mut players = lock(&PLAYERS);
        // (Under the lock of the players: a tab muted now is so for this one too.)
        let muted = page.is_some_and(|page| lock(&MUTED).as_ref().is_some_and(|muted| muted.contains(&page)));
        let volume = Arc::new(Volume {
            page,
            level: AtomicU32::new(1.0f32.to_bits()),
            muted: AtomicBool::new(muted),
            heard: AtomicBool::new(false),
        });
        players.retain(|player| player.strong_count() > 0);
        // One thread looks while there are players.
        if players.is_empty() {
            let _ = std::thread::Builder::new().name("page-sound".into()).spawn(watch);
        }
        players.push(Arc::downgrade(&volume));
        volume
    }

    pub(crate) fn set(&self, level: f32) {
        self.level.store(level.to_bits(), Ordering::Relaxed);
    }

    /// `samples` are for the speakers: at this volume.
    pub(crate) fn apply(&self, samples: &mut [f32]) {
        let level = f32::from_bits(self.level.load(Ordering::Relaxed));
        // A muted tab still plays, and a browser shows it.
        if level > 0.0 && samples.iter().any(|s| s.abs() > 1e-4) {
            self.heard.store(true, Ordering::Relaxed);
        }
        let gain = if self.muted.load(Ordering::Relaxed) { 0.0 } else { level };
        samples.iter_mut().for_each(|s| *s *= gain);
    }
}

pub(crate) fn listen(tell: impl Fn(WebViewId, bool) + Send + 'static) {
    *lock(&TELL) = Some(Box::new(tell));
}

pub(crate) fn mute(page: WebViewId, on: bool) {
    let players = lock(&PLAYERS);
    let mut muted = lock(&MUTED);
    let muted = muted.get_or_insert_default();
    if on { muted.insert(page) } else { muted.remove(&page) };
    for player in players.iter().filter_map(Weak::upgrade).filter(|player| player.page == Some(page)) {
        player.muted.store(on, Ordering::Relaxed);
    }
}

fn watch() {
    // Who plays, and since how many looks it has not been heard.
    let mut playing: HashMap<WebViewId, u32> = HashMap::new();
    loop {
        std::thread::sleep(EVERY);
        let (heard, none) = {
            let mut players = lock(&PLAYERS);
            players.retain(|player| player.strong_count() > 0);
            let heard: HashSet<WebViewId> = players
                .iter()
                .filter_map(Weak::upgrade)
                .filter(|player| player.heard.swap(false, Ordering::Relaxed))
                .filter_map(|player| player.page)
                .collect();
            (heard, players.is_empty())
        };
        let tell = |page, on| {
            if let Some(tell) = &*lock(&TELL) {
                tell(page, on);
            }
        };
        for page in &heard {
            if playing.insert(*page, 0).is_none() {
                tell(*page, true);
            }
        }
        playing.retain(|page, quiet| {
            if !heard.contains(page) {
                *quiet += 1;
            }
            let on = *quiet < QUIET_AFTER && !none;
            if !on {
                tell(*page, false);
            }
            on
        });
        if none {
            return;
        }
    }
}
