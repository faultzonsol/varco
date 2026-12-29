//! The sound of each tab: whether there is any, and silence for the tab the person mutes. Every player has a
//! [`Volume`], which the threads that feed the speakers read and tell what they played.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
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
// Shared by every current and future player in the same webview. Audio callbacks
// only read atomics and never need to look up their tab.
static TABS: LazyLock<Mutex<HashMap<WebViewId, Arc<TabSound>>>> = LazyLock::new(Mutex::default);

struct TabSound {
    muted: AtomicBool,
    percent: AtomicU32,
}

impl Default for TabSound {
    fn default() -> Self {
        Self { muted: AtomicBool::new(false), percent: AtomicU32::new(100) }
    }
}

fn controls(page: WebViewId) -> Arc<TabSound> {
    lock(&TABS).entry(page).or_default().clone()
}

pub(crate) struct Volume {
    page: Option<WebViewId>,
    /// The page's own: its element's volume, 0 while that is muted.
    level: AtomicU32,
    tab: Arc<TabSound>,
    previous: AtomicU32,
    heard: AtomicBool,
}

impl Volume {
    /// That of a new player of `page`.
    pub(crate) fn new(page: Option<WebViewId>) -> Arc<Volume> {
        let mut players = lock(&PLAYERS);
        let tab = page.map(controls).unwrap_or_default();
        let volume = Arc::new(Volume {
            page,
            level: AtomicU32::new(1.0f32.to_bits()),
            previous: AtomicU32::new(tab.percent.load(Ordering::Relaxed)),
            tab,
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
        let percent = self.tab.percent.load(Ordering::Relaxed);
        let previous = self.previous.swap(percent, Ordering::Relaxed);
        if self.tab.muted.load(Ordering::Relaxed) || percent == 0 || level == 0.0 {
            samples.fill(0.0);
        } else if previous == percent && percent <= 100 {
            let gain = level * (percent as f32 / 100.0);
            samples.iter_mut().for_each(|s| *s *= gain);
        } else {
            // Ramp changes over one output buffer to avoid clicks.
            let step = (percent as f32 - previous as f32) / samples.len().max(1) as f32;
            for (i, sample) in samples.iter_mut().enumerate() {
                let gain = (previous as f32 + step * (i + 1) as f32) / 100.0;
                let output = *sample * level * gain;
                *sample = if gain > 1.0 { limit(output) } else { output };
            }
        }
    }
}

/// A soft knee above 90% of full scale keeps amplified peaks in range.
fn limit(sample: f32) -> f32 {
    let excess = sample.abs() - 0.9;
    if excess > 0.0 {
        (1.0 - 0.01 / (0.1 + excess)).copysign(sample)
    } else {
        sample
    }
}

pub(crate) fn listen(tell: impl Fn(WebViewId, bool) + Send + 'static) {
    *lock(&TELL) = Some(Box::new(tell));
}

pub(crate) fn mute(page: WebViewId, on: bool) {
    controls(page).muted.store(on, Ordering::Relaxed);
}

pub(crate) fn set_volume(page: WebViewId, percent: u16) {
    controls(page).percent.store(u32::from(percent.min(1000)), Ordering::Relaxed);
}

pub(crate) fn forget(page: WebViewId) {
    if let Some(tab) = lock(&TABS).remove(&page) {
        tab.muted.store(true, Ordering::Relaxed);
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

#[cfg(test)]
mod tests {
    use super::*;
    use servo_base::id::TEST_WEBVIEW_ID;

    #[test]
    fn current_and_future_players_share_gain_but_keep_their_own_levels() {
        let page = TEST_WEBVIEW_ID;
        let first = Volume::new(Some(page));
        first.set(0.5);
        set_volume(page, 400);
        let mut ramp = [0.2; 4];
        first.apply(&mut ramp);
        assert!(ramp.windows(2).all(|p| p[0] < p[1]));
        assert_eq!(ramp[3], 0.4);
        let second = Volume::new(Some(page));
        let sample = |player: &Volume| {
            let mut data = [0.2];
            player.apply(&mut data);
            data[0]
        };
        assert_eq!(sample(&second), 0.8);
        assert_eq!(sample(&Volume::new(None)), 0.2);
        mute(page, true);
        set_volume(page, 200);
        assert_eq!(sample(&first), 0.0);
        assert_eq!(sample(&Volume::new(Some(page))), 0.0);
        mute(page, false);
        assert_eq!(sample(&first), 0.2);
        set_volume(page, 0);
        assert_eq!(sample(&second), 0.0);
        set_volume(page, u16::MAX);
        let mut peaks = [0.05, 0.9, -0.9];
        Volume::new(Some(page)).apply(&mut peaks);
        assert_eq!(peaks[0], 0.5);
        assert_eq!(peaks[1], -peaks[2]);
        assert!((0.9..=1.0).contains(&peaks[1]));
        forget(page);
        assert_eq!(sample(&second), 0.0);
        assert_eq!(sample(&Volume::new(Some(page))), 0.2);
        forget(page);
    }
}
