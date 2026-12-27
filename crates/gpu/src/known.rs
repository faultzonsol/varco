//! What the graphics card decodes, as `varco-video` found when the engine began to draw.
//! Nothing until then, and nothing on a system or a card without a decoder: who asks goes to
//! FFmpeg at once.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, PoisonError, RwLock};

#[derive(Debug, PartialEq)]
struct Decodes {
    codec: String,
    bits: u32,
    width: u32,
    height: u32,
}

static ALL: RwLock<Vec<Decodes>> = RwLock::new(Vec::new());
/// The card's pictures could not be drawn, or its driver hung: no more of them.
static GAVE_UP: AtomicBool = AtomicBool::new(false);
static TELL: OnceLock<fn(String)> = OnceLock::new();

/// `tell` hears what the card decodes each time it is known better, for the pages' processes,
/// which can't ask it: there it goes to [`learn`].
pub fn listen(tell: fn(String)) {
    let _ = TELL.set(tell);
}

/// `h264 8 4096 4096`, a line each: the codec, its bits, the widest and the highest.
pub fn learn(text: &str) {
    *ALL.write().unwrap_or_else(PoisonError::into_inner) = read(text);
}

/// Whether the card decodes pictures of this codec (`h264`, `hevc`, `vp8`, `vp9`, `av1`), of as
/// many bits and this size, and they can be drawn.
pub fn decodes(codec: &str, bits: u32, (width, height): (u32, u32)) -> bool {
    !gave_up()
        && ALL
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|one| one.codec == codec && one.bits == bits && width <= one.width && height <= one.height)
}

/// The card is no use after all: every video goes to FFmpeg. For a driver that hangs too, or each
/// video to come would wait for it again.
pub fn give_up(why: &str) {
    if !GAVE_UP.swap(true, Ordering::Relaxed) {
        tracing::warn!(target: "browser", "videos leave the graphics card: {why}");
        if let Some(tell) = TELL.get() {
            tell(String::new());
        }
    }
}

pub fn gave_up() -> bool {
    GAVE_UP.load(Ordering::Relaxed)
}

fn read(text: &str) -> Vec<Decodes> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            let codec = words.next()?.to_string();
            let mut number = || words.next()?.parse().ok();
            Some(Decodes { codec, bits: number()?, width: number()?, height: number()? })
        })
        .collect()
}

/// Asks `varco-video`, on a thread of its own: a driver may take its time, or never answer.
#[cfg(target_os = "linux")]
pub(crate) fn ask(program: std::path::PathBuf, node: std::path::PathBuf) {
    use std::io::Read as _;
    use std::time::{Duration, Instant};
    const LONGEST: Duration = Duration::from_secs(10);
    let asking = move || {
        let mut child = crate::decoder::command(&program).arg(&node).stdout(std::process::Stdio::piped()).spawn().ok()?;
        let since = Instant::now();
        while child.try_wait().ok()?.is_none() {
            if since.elapsed() > LONGEST {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut text = String::new();
        child.stdout.take()?.read_to_string(&mut text).ok()?;
        Some(text)
    };
    let _ = std::thread::Builder::new().name("page-card".into()).spawn(move || {
        let all = asking().unwrap_or_default();
        tracing::info!(target: "browser", "the graphics card decodes {:?}", read(&all));
        learn(&all);
        if let Some(tell) = TELL.get()
            && !gave_up()
        {
            tell(all);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_decodes_what_it_says() {
        assert!(!decodes("h264", 8, (1920, 1080)));
        learn("h264 8 4096 4096\nhevc 10 4096 2304\nnonsense\nvp9 8\n");
        assert!(decodes("h264", 8, (1920, 1080)));
        assert!(!decodes("h264", 10, (1920, 1080)));
        assert!(!decodes("h264", 8, (4100, 1080)));
        assert!(!decodes("vp9", 8, (1920, 1080)));
        give_up("a test");
        assert!(!decodes("h264", 8, (1920, 1080)));
    }
}
