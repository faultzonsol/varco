//! FFmpeg, as a separate program, decoding a video or a sound from a point
//! on: pictures over a pipe, sound to the speakers. An app's own video player
//! and the pages' (`media`) are both made of it.

use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Pictures per second drawn (FFmpeg resamples to it).
pub const FPS: f64 = 30.0;

pub fn command(ffmpeg: &Path) -> Command {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// What FFmpeg says of the file. `width` 0: sound only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Info {
    /// Seconds; 0 when unknown (a live stream).
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    /// The pictures are transparent in places.
    pub alpha: bool,
    /// The decoder that reads the transparency of a WebM, which is beside its
    /// pictures: FFmpeg's own decoders leave it out.
    pub alpha_decoder: Option<&'static str>,
    /// What it does not say of how its colours were made: the matrix, the
    /// range.
    pub no_matrix: bool,
    pub no_range: bool,
    pub audio: bool,
    /// What the graphics card could decode, if it knows it: the codec, and its bits.
    pub coded: Option<(&'static str, u32)>,
}

impl Info {
    /// Colours that do not say how they were made are taken for BT.709's from
    /// this size on, as Firefox does, and for BT.601's under it.
    pub fn is_hd(&self) -> bool {
        self.height >= 720
    }

    /// The decoded picture's size: at most `widest` wide, even sides.
    pub fn decoded(&self, widest: u32) -> (u32, u32) {
        let w = self.width.min(widest).max(2) & !1;
        let h = ((self.height as f64 * w as f64 / self.width.max(1) as f64).round() as u32).max(2) & !1;
        (w, h)
    }
}

/// `…: Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709), 1920x1080…`; `None` for
/// colours at full size (4:2:2, 4:4:4), which cards mostly do not decode.
fn coded(line: &str) -> Option<(&'static str, u32)> {
    let about = line.split_once(": Video: ")?.1;
    let codec = ["h264", "hevc", "vp8", "vp9", "av1"].into_iter().find(|name| about.split([' ', ',']).next() == Some(*name))?;
    let format = about.split([' ', ',', '(']).find(|word| word.starts_with("yuv"))?;
    match format {
        "yuv420p" | "yuvj420p" => Some((codec, 8)),
        "yuv420p10le" => Some((codec, 10)),
        _ => None,
    }
}

/// Reads `ffmpeg -i`'s description of the input.
pub fn parse_info(text: &str) -> Option<Info> {
    let mut info = Info { duration: 0.0, width: 0, height: 0, alpha: false, alpha_decoder: None, no_matrix: false, no_range: false, audio: false, coded: None };
    let mut webm = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Duration: ") {
            let stamp = rest.split(',').next().unwrap_or("");
            let parts: Vec<f64> = stamp.split(':').filter_map(|p| p.trim().parse().ok()).collect();
            if parts.len() == 3 {
                info.duration = parts[0] * 3600.0 + parts[1] * 60.0 + parts[2];
            }
        } else if line.starts_with("Stream #") && line.contains(": Video: ") && info.width == 0 {
            for token in line.split([' ', ',', '[', ']']) {
                if let Some((w, h)) = token.split_once('x')
                    && let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>())
                    && (16..20_000).contains(&w)
                    && (16..20_000).contains(&h)
                {
                    info.width = w;
                    info.height = h;
                    break;
                }
            }
            info.alpha = ["yuva", "gbra", "rgba", "bgra", "argb", "abgr"].iter().any(|format| line.contains(format));
            let says = |names: &[&str]| names.iter().any(|name| line.contains(name));
            info.no_matrix = !says(&["bt709", "bt470", "smpte170m", "smpte240m", "bt2020", "fcc"]);
            info.no_range = says(&["yuv4"]) && !says(&["(tv", "(pc"]);
            info.coded = coded(line);
            webm = [(": Video: vp8", "libvpx"), (": Video: vp9", "libvpx-vp9")]
                .iter()
                .find_map(|(codec, decoder)| line.contains(codec).then_some(*decoder));
        } else if line.starts_with("Stream #") && line.contains(": Video: ") {
            webm = None;
        } else if line.split_once(':').is_some_and(|(key, value)| key.trim().eq_ignore_ascii_case("alpha_mode") && value.trim() == "1") {
            info.alpha |= webm.is_some();
            info.alpha_decoder = info.alpha_decoder.or(webm);
        } else if line.starts_with("Display Matrix:") || line.starts_with("displaymatrix:") {
            // Turned as the file asks, as a phone's: FFmpeg does it, the card does not.
            info.coded = None;
        } else if line.starts_with("Stream #") && line.contains(": Audio: ") {
            info.audio = true;
        }
    }
    (info.width > 0 || info.audio).then_some(info)
}

pub fn probe(ffmpeg: &Path, source: &str) -> Result<Info, String> {
    probe_with(ffmpeg, &[], source)
}

/// The same, with `limits`, FFmpeg's options on what it may read.
pub(crate) fn probe_with(ffmpeg: &Path, limits: &[&str], source: &str) -> Result<Info, String> {
    let out = command(ffmpeg)
        .args(limits)
        .args(["-i", source])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("FFmpeg did not start: {e}"))?;
    let text = String::from_utf8_lossy(&out.stderr);
    let mut info = parse_info(&text).ok_or_else(|| {
        let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("nothing to play in it");
        format!("It cannot be played: {}", last.trim())
    })?;
    // Without that decoder in FFmpeg the pictures are shown whole.
    if info.alpha_decoder.is_some_and(|decoder| !decodes(ffmpeg, decoder)) {
        (info.alpha, info.alpha_decoder) = (false, None);
    }
    Ok(info)
}

fn decodes(ffmpeg: &Path, decoder: &str) -> bool {
    let known = command(ffmpeg).arg("-decoders").stdin(Stdio::null()).stderr(Stdio::null()).output();
    known.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).split_whitespace().any(|word| word == decoder))
}

/// A picture and when it is shown, in seconds.
pub struct Frame<T> {
    pub at: f64,
    pub image: T,
}

/// FFmpeg decoding from one point: its pictures, and its sound when there is
/// some. Dropped, both stop.
pub struct Session<T> {
    pub stop: Arc<AtomicBool>,
    pub frames: Receiver<Frame<T>>,
    pub next: Option<Frame<T>>,
    /// Where it started, and the samples the speakers have played since
    /// (with the sound: the clock); without sound, the wall clock.
    pub from: f64,
    pub started: Instant,
    pub played: Option<Sound>,
    pub ended: bool,
}

impl<T> Drop for Session<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl<T> Session<T> {
    /// The sound's clock, never ahead of the wall clock (a device that does
    /// not keep time); the wall clock once the sound is over (a sound track
    /// shorter than the pictures).
    pub fn now(&self) -> f64 {
        let wall = self.from + self.started.elapsed().as_secs_f64();
        match &self.played {
            Some(s) if !s.drained.load(Ordering::Relaxed) => {
                (self.from + s.played.load(Ordering::Relaxed) as f64 / s.per_second).min(wall)
            }
            _ => wall,
        }
    }
}

fn kill_on_stop(mut child: Child, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    });
}

/// How a picture's pixels come out of FFmpeg.
#[derive(Clone, Copy, PartialEq)]
pub enum Pixels {
    Bgra,
    /// BGRA with its transparency, the colours multiplied by it, as the page
    /// draws them; by this decoder, or FFmpeg's choice.
    Transparent(Option<&'static str>),
    /// YUV 4:2:0, studio range, BT.709 when `hd`: under half the bytes. What
    /// the file does not say is taken to be so already ([`Info::no_matrix`]):
    /// FFmpeg would guess, and convert every picture.
    Planes { hd: bool, no_matrix: bool, no_range: bool },
}

impl Pixels {
    pub fn len(self, (width, height): (u32, u32)) -> usize {
        (match self {
            Pixels::Bgra | Pixels::Transparent(_) => width * height * 4,
            Pixels::Planes { .. } => width * height + 2 * width.div_ceil(2) * height.div_ceil(2),
        }) as usize
    }
}

/// The pictures from `from` on, `size` big, whose bytes `make` turns into what
/// `tx` takes; it may keep the buffer.
pub fn spawn_video<T: Send + 'static>(
    ffmpeg: &Path,
    source: &str,
    from: f64,
    size: (u32, u32),
    pixels: Pixels,
    stop: Arc<AtomicBool>,
    tx: SyncSender<Frame<T>>,
    make: impl FnMut(&mut Vec<u8>) -> Option<T> + Send + 'static,
) -> Result<(), String> {
    spawn_video_with(ffmpeg, &[], source, from, size, pixels, stop, tx, make)
}

/// The same, with `limits`, FFmpeg's options on what it may read.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_video_with<T: Send + 'static>(
    ffmpeg: &Path,
    limits: &[&str],
    source: &str,
    from: f64,
    size: (u32, u32),
    pixels: Pixels,
    stop: Arc<AtomicBool>,
    tx: SyncSender<Frame<T>>,
    mut make: impl FnMut(&mut Vec<u8>) -> Option<T> + Send + 'static,
) -> Result<(), String> {
    let (w, h) = size;
    let (scale, format) = match pixels {
        Pixels::Bgra => (String::new(), "bgra"),
        Pixels::Transparent(_) => (",format=gbrap,premultiply=inplace=1".into(), "bgra"),
        Pixels::Planes { hd, no_matrix, no_range } => {
            let matrix = if hd { "bt709" } else { "bt601" };
            let from = if no_matrix { format!(":in_color_matrix={matrix}") } else { String::new() };
            let range = if no_range { ":in_range=tv" } else { "" };
            (format!("{from}{range}:out_color_matrix={matrix}:out_range=tv"), "yuv420p")
        }
    };
    let mut child = command(ffmpeg)
        .args(["-loglevel", "error", "-ss", &format!("{from:.3}")])
        .args(if let Pixels::Transparent(Some(decoder)) = pixels { vec!["-c:v", decoder] } else { Vec::new() })
        .args(limits)
        .args(["-i", source, "-an", "-sn"])
        .args(["-vf", &format!("fps={FPS},scale={w}:{h}{scale}"), "-pix_fmt", format, "-f", "rawvideo", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("FFmpeg did not start: {e}"))?;
    let mut out = child.stdout.take().ok_or("FFmpeg gave no output")?;
    kill_on_stop(child, stop.clone());
    std::thread::spawn(move || {
        let size = pixels.len((w, h));
        let mut buf = Vec::new();
        let mut k = 0u64;
        loop {
            buf.resize(size, 0);
            if stop.load(Ordering::Relaxed) || out.read_exact(&mut buf).is_err() {
                return;
            }
            let Some(image) = make(&mut buf) else {
                return;
            };
            if tx.send(Frame { at: from + k as f64 / FPS, image }).is_err() {
                return;
            }
            k += 1;
        }
    });
    Ok(())
}

/// What the speakers have played of a session's sound.
pub struct Sound {
    pub played: Arc<AtomicU64>,
    pub per_second: f64,
    /// FFmpeg's sound has ended and all of it was played.
    pub drained: Arc<AtomicBool>,
}

/// The sound from `from` on, to the default speakers, as loud as `volume` (an `f32`'s bits) says.
pub fn spawn_audio(ffmpeg: &Path, source: &str, from: f64, stop: Arc<AtomicBool>, volume: Arc<AtomicU32>) -> Result<Sound, String> {
    spawn_audio_with(ffmpeg, &[], source, from, stop, move |samples| {
        let gain = f32::from_bits(volume.load(Ordering::Relaxed));
        samples.iter_mut().for_each(|s| *s *= gain);
    })
}

/// The same, with `limits`, FFmpeg's options on what it may read, and `volume` giving the samples theirs.
pub(crate) fn spawn_audio_with(
    ffmpeg: &Path,
    limits: &[&str],
    source: &str,
    from: f64,
    stop: Arc<AtomicBool>,
    volume: impl Fn(&mut [f32]) + Send + 'static,
) -> Result<Sound, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("No speakers found.")?;
    let supported = device.default_output_config().map_err(|e| format!("Speakers: {e}"))?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.config();
    let channels = config.channels.max(1) as usize;
    let rate = config.sample_rate as usize;
    let mut child = command(ffmpeg)
        .args(["-loglevel", "error", "-ss", &format!("{from:.3}")])
        .args(limits)
        .args(["-i", source, "-vn", "-sn"])
        .args(["-ac", &channels.to_string(), "-ar", &rate.to_string(), "-f", "f32le", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("FFmpeg did not start: {e}"))?;
    let mut out = child.stdout.take().ok_or("FFmpeg gave no output")?;
    kill_on_stop(child, stop.clone());
    let buffer: Arc<Mutex<VecDeque<f32>>> = Arc::default();
    let played = Arc::new(AtomicU64::new(0));
    let (eof, drained) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (ready_tx, ready_rx) = sync_channel::<Result<(), String>>(1);
    let (buf, count, quit) = (buffer.clone(), played.clone(), stop.clone());
    let (eof_seen, drained_set) = (eof.clone(), drained.clone());
    // The stream lives on its own thread (it is not Send on every system).
    std::thread::spawn(move || {
        let fill = move |data: &mut [f32]| {
            let mut b = buf.lock().unwrap_or_else(|e| e.into_inner());
            let mut n = 0u64;
            for s in data.iter_mut() {
                *s = match b.pop_front() {
                    Some(v) => {
                        n += 1;
                        v
                    }
                    None => 0.0,
                };
            }
            volume(data);
            count.fetch_add(n / channels as u64, Ordering::Relaxed);
            if b.is_empty() && eof_seen.load(Ordering::Relaxed) {
                drained_set.store(true, Ordering::Relaxed);
            }
        };
        let on_error = |e| tracing::warn!("video sound: {e}");
        let stream = match format {
            cpal::SampleFormat::F32 => device.build_output_stream::<f32, _, _>(config, move |d, _| fill(d), on_error, None),
            cpal::SampleFormat::I16 => device.build_output_stream::<i16, _, _>(
                config,
                move |d: &mut [i16], _| {
                    let mut f = vec![0.0f32; d.len()];
                    fill(&mut f);
                    for (o, s) in d.iter_mut().zip(f) {
                        *o = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                },
                on_error,
                None,
            ),
            cpal::SampleFormat::I32 => device.build_output_stream::<i32, _, _>(
                config,
                move |d: &mut [i32], _| {
                    let mut f = vec![0.0f32; d.len()];
                    fill(&mut f);
                    for (o, s) in d.iter_mut().zip(f) {
                        *o = (s.clamp(-1.0, 1.0) as f64 * 2_147_483_647.0) as i32;
                    }
                },
                on_error,
                None,
            ),
            other => {
                let _ = ready_tx.send(Err(format!("Speakers' sample format {other:?} is not supported.")));
                return;
            }
        };
        let stream = match stream.map_err(|e| format!("Speakers: {e}")).and_then(|s| s.play().map(|()| s).map_err(|e| format!("Speakers: {e}"))) {
            Ok(s) => s,
            Err(e) => {
                let _ = ready_tx.send(Err(e));
                return;
            }
        };
        let _ = ready_tx.send(Ok(()));
        while !quit.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(stream);
    });
    ready_rx.recv().map_err(|_| "The speakers did not open.".to_string())??;
    // FFmpeg's samples into the buffer, half a second ahead at most.
    std::thread::spawn(move || {
        let ahead = rate * channels / 2;
        let mut chunk = [0u8; 16 * 1024];
        let mut carry: Vec<u8> = Vec::new();
        loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if buffer.lock().map(|b| b.len()).unwrap_or(0) > ahead {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            let n = match out.read(&mut chunk) {
                Ok(0) | Err(_) => {
                    eof.store(true, Ordering::Relaxed);
                    return;
                }
                Ok(n) => n,
            };
            carry.extend_from_slice(&chunk[..n]);
            let whole = carry.len() / 4 * 4;
            if let Ok(mut b) = buffer.lock() {
                b.extend(carry[..whole].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
            }
            carry.drain(..whole);
        }
    });
    Ok(Sound { played, per_second: rate as f64, drained })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rotated_video_is_not_for_the_card() {
        let about = "  Duration: 00:00:04.00, start: 0.000000, bitrate: 826 kb/s\n  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(progressive), 640x360 [SAR 1:1 DAR 16:9], 25 fps (default)\n";
        assert_eq!(parse_info(about).unwrap().coded, Some(("h264", 8)));
        // A phone held upright: only FFmpeg turns its pictures.
        for turned in ["Display Matrix", "displaymatrix"] {
            let about = format!("{about}    Side data:\n      {turned}: rotation of -90.00 degrees\n");
            assert_eq!(parse_info(&about).unwrap().coded, None);
        }
    }
}
