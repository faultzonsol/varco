//! Sound and video: FFmpeg decodes from a point on, and seeking starts it again from there.

use crate::Image;
use gpui_kit::RenderImage;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::time::Instant;
use varco_player::{self as player, Info, Session};

/// A file may name others inside it: only files of this computer are read.
const LOCAL: &[&str] = &["-protocol_whitelist", "file,pipe"];

fn picture(width: u32, height: u32, bytes: Vec<u8>) -> Option<Image> {
    let pixels = image::RgbaImage::from_raw(width, height, bytes)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

pub fn probe(file: &Path) -> Result<Info, String> {
    player::probe_with(Path::new("ffmpeg"), LOCAL, file.to_str().ok_or("Its name is not text")?)
}

pub struct Media {
    file: PathBuf,
    pub info: Info,
    session: Option<Session<Image>>,
    pub at: f64,
    /// Only the picture of the point reached is wanted.
    still: bool,
    pub ended: bool,
    pub volume: Arc<AtomicU32>,
    pub muted: bool,
}

pub enum Step {
    /// Nothing is moving: no need to ask again.
    Quiet,
    Going(Option<Image>),
    Ended(Option<Image>),
}

impl Media {
    pub fn new(file: PathBuf, info: Info, volume: Arc<AtomicU32>) -> Self {
        Self { file, info, session: None, at: 0., still: false, ended: false, volume, muted: false }
    }

    pub fn playing(&self) -> bool {
        self.session.is_some() && !self.still
    }

    pub fn pause(&mut self) {
        self.session = None;
    }

    pub fn start(&mut self, from: f64, still: bool) -> Result<(), String> {
        self.session = None;
        self.ended = false;
        self.still = still;
        self.at = from.max(0.);
        if self.info.duration > 0. { self.at = self.at.min(self.info.duration - 0.05).max(0.) }
        if still && self.info.width == 0 { return Ok(()) }
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, frames) = mpsc::sync_channel(5);
        let file = self.file.to_string_lossy();
        let ffmpeg = Path::new("ffmpeg");
        if self.info.width > 0 {
            let size = self.info.decoded(1920);
            if size.1 > 4096 { return Err("This video has a size that cannot be shown".into()) }
            player::spawn_video_with(ffmpeg, LOCAL, &file, self.at, size, player::Pixels::Bgra, stop.clone(), tx, move |bytes| picture(size.0, size.1, std::mem::take(bytes)))?;
        }
        let mut played = None;
        let mut trouble = None;
        if self.info.audio && !still {
            let gain = self.volume.clone();
            match player::spawn_audio_with(ffmpeg, LOCAL, &file, self.at, stop.clone(), move |samples| {
                let level = f32::from_bits(gain.load(Relaxed));
                samples.iter_mut().for_each(|sample| *sample *= level);
            }) {
                Ok(sound) => played = Some(sound),
                Err(why) if self.info.width == 0 => return Err(why),
                // The pictures go on without it.
                Err(why) => trouble = Some(why),
            }
        }
        self.session = Some(Session { stop, frames, next: None, from: self.at, started: Instant::now(), played, ended: false });
        trouble.map_or(Ok(()), Err)
    }

    pub fn step(&mut self) -> Step {
        let Some(session) = self.session.as_mut() else { return Step::Quiet };
        if !self.still { self.at = session.now() }
        let mut picture = None;
        loop {
            if session.next.is_none() {
                match session.frames.try_recv() {
                    Ok(frame) => session.next = Some(frame),
                    Err(mpsc::TryRecvError::Disconnected) => session.ended = true,
                    Err(_) => {}
                }
            }
            if session.next.as_ref().is_none_or(|frame| !self.still && frame.at > self.at) { break }
            picture = session.next.take().map(|frame| frame.image);
            if self.still {
                self.session = None;
                return Step::Going(picture);
            }
        }
        if session.ended && session.next.is_none() && session.played.as_ref().is_none_or(|sound| sound.drained.load(Relaxed)) {
            self.session = None;
            if self.still { return Step::Quiet }
            // The last picture stays, with the way to begin again.
            self.ended = true;
            if self.info.duration > 0. { self.at = self.info.duration }
            return Step::Ended(picture);
        }
        Step::Going(picture)
    }
}

pub fn clock(seconds: f64) -> String {
    let all = seconds.max(0.) as u64;
    let (h, m, s) = (all / 3600, all / 60 % 60, all % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn time_is_read_as_on_a_clock() {
        assert_eq!([0., 65.9, 3600., 36_061.].map(super::clock), ["0:00", "1:05", "1:00:00", "10:01:01"]);
    }
}
