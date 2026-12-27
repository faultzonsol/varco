//! A video's pictures from the graphics card ([`varco_gpu`]), in the place of
//! [`decode::spawn_video`]'s: `varco-video`, beside FFmpeg, decodes them there. Who asked goes
//! back to FFmpeg when `failed` is set: the card does not know the format, its driver gave an
//! error, or nothing came for too long.
//!
//! [`decode::spawn_video`]: crate::decode::spawn_video

use std::io::{self, Read};
use std::path::Path;
use std::process::Child;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

use varco_gpu::decoder::{Decoder, Input};
use varco_gpu::{gl, known};

use crate::decode::Frame;

/// A driver that hangs says nothing: it is given up after this long without a picture. The first
/// after a jump may take longer: all there is from the last whole picture on is decoded for it.
pub(crate) fn hung_after(jumped: bool) -> Duration {
    Duration::from_secs(if jumped { 15 } else { 4 })
}

/// The program and the card, when it decodes pictures like these.
pub(crate) fn decoder(codec: &str, bits: u32, size: (u32, u32)) -> Option<(&'static Path, &'static Path)> {
    known::decodes(codec, bits, size).then(gl::decoder)?
}

/// Why it ended, by its own words.
pub(crate) fn last_words(child: &mut Child) -> String {
    let _ = child.kill();
    let mut words = String::new();
    if let Some(mut said) = child.stderr.take() {
        let _ = said.read_to_string(&mut words);
    }
    let status = child.wait().map_or_else(|why| why.to_string(), |status| status.to_string());
    format!("{} ({status})", words.trim())
}

/// The pictures of a file from `from` on.
pub(crate) fn spawn<T: Send + 'static>(
    (program, node): (&Path, &Path),
    file: &str,
    from: f64,
    stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    tx: SyncSender<Frame<T>>,
    make: impl Fn(Arc<varco_gpu::Frame>) -> T + Send + 'static,
) -> io::Result<()> {
    let (mut child, pictures) = Decoder::start(program, node, from, Input::File(file))?.split();
    std::thread::Builder::new().name("page-video".into()).spawn(move || {
        let (mut last, mut jumped) = (Instant::now(), from > 0.0);
        let why = loop {
            if stop.load(Ordering::Relaxed) {
                break None;
            }
            match pictures.next() {
                Ok(Some(_)) if known::gave_up() => break Some("it was given up".to_string()),
                Ok(Some(picture)) => {
                    if tx.send(Frame { at: picture.at(), image: make(Arc::new(picture)) }).is_err() {
                        break None;
                    }
                    (last, jumped) = (Instant::now(), false);
                }
                Ok(None) => break None,
                Err(why) if why.kind() == io::ErrorKind::WouldBlock => {
                    if pictures.all_out() {
                        last = Instant::now();
                    } else if last.elapsed() > hung_after(jumped) {
                        known::give_up("it hangs");
                        break Some("it hangs".to_string());
                    }
                }
                Err(why) => break Some(why.to_string()),
            }
        };
        let words = last_words(&mut child);
        if let Some(why) = why {
            tracing::info!(target: "browser", "video not on the card: {why}, {words}");
            // Before `tx` goes: who sees its end looks at this.
            failed.store(true, Ordering::Relaxed);
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A jump far into a video whose pictures all need the ones before: they are all decoded first.
    /// At its beginning there is nothing to decode before, and nobody looks at black for longer.
    #[test]
    fn the_first_picture_after_a_jump_may_take_its_time() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("slow");
        // One byte: the video is over.
        std::fs::write(&program, "#!/bin/sh\nsleep 5\nprintf x\n").unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
        let hangs = |from| {
            let (tx, rx) = std::sync::mpsc::sync_channel::<Frame<()>>(1);
            let failed = Arc::new(AtomicBool::new(false));
            spawn((&program, Path::new("-")), "-", from, Arc::default(), failed.clone(), tx, |_| ()).unwrap();
            assert!(rx.recv().is_err());
            failed.load(Ordering::Relaxed)
        };
        assert!(!hangs(60.0), "taken for one that hangs");
        assert!(hangs(0.0));
    }
}
