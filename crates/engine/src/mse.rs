//! Playing what a page's `MediaSource` holds. The frames come out of
//! [`media_source::Source`] coded, go through FFmpeg (one for the pictures, one
//! for the sound, fed over a pipe as they are needed) and are shown by the
//! sound's own clock: what the speakers are playing at this moment.
//!
//! Each track has a feeder and a reader. When the page changes the quality,
//! or puts other frames where some were, the feeder ends that FFmpeg and
//! starts another from that time on: a [`Run`]. The reader reads one after
//! the other, so the pictures and the sound go on without a break.
//!
//! On Linux the graphics card decodes the pictures when it can ([`crate::card`]). When it
//! gives up, the reader says after which picture, and the feeder starts FFmpeg from there.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use media_source::source::TrackRef;
use media_source::track::Next;
use media_source::{Codec, Config, Micros, SECOND, Source, micros, mkv, seconds};
use servo_media::player::{PlaybackState, PlayerEvent};
use servo_media::player::video::VideoFrame;

#[cfg(target_os = "linux")]
use crate::card;
use crate::decode;
use crate::media::{Ask, Events, Picture as Image, Pictures, Renderer, Shared, lock};
use crate::sound::Volume;

/// The widest picture decoded.
const WIDEST: u32 = 1920;
/// Pictures decoded ahead.
const AHEAD: usize = 6;
/// Sound decoded ahead, in seconds; and how much there must be to start.
const SOUND_AHEAD: f64 = 0.4;
const SOUND_LEAST: f64 = 0.1;
/// What a picture takes from here to the screen: it leaves this much earlier.
const TO_SCREEN: f64 = 0.04;
/// How often the page hears the position.
const POSITION_EVERY: Duration = Duration::from_millis(40);
/// Paused this long, the decoders go; playing again starts them anew.
const PAUSED_LONG: Duration = Duration::from_secs(20);

/// One decoder at work on a track from `from` on, and what comes out of it.
struct Run<O> {
    pid: u32,
    out: O,
    from: Micros,
    size: (u32, u32),
    hd: bool,
}

/// FFmpeg's output, and what it says.
type Pipes = (ChildStdout, ChildStderr);

/// Where the pictures come from.
enum Decoded {
    Memory(Pipes),
    #[cfg(target_os = "linux")]
    Card { pictures: varco_gpu::decoder::Pictures, jumped: bool },
}

/// How a decoder on the card ended.
#[derive(Clone, Copy)]
#[cfg_attr(not(target_os = "linux"), expect(dead_code))]
enum End {
    Over,
    /// After the picture of this time, or before any.
    GaveUp(Option<Micros>),
}

/// The decoders of a track, to stop them from outside.
#[derive(Default)]
struct Children {
    stop: AtomicBool,
    running: Mutex<Vec<Child>>,
    /// The decoder has work: the feeder waits for it to take what it gives, or gave it all.
    giving: AtomicBool,
    /// The card's decoder that ended last.
    ended: Mutex<Option<(u32, End)>>,
}

impl Children {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn add(&self, mut child: Child) -> bool {
        let mut running = lock(&self.running);
        if self.stopped() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        running.push(child);
        true
    }

    fn take(&self, pid: u32) -> Option<Child> {
        let mut running = lock(&self.running);
        running.iter().position(|c| c.id() == pid).map(|at| running.swap_remove(at))
    }

    /// Its output is at its end.
    fn over(&self, pid: u32) {
        if let Some(mut child) = self.take(pid) {
            let _ = child.wait();
        }
    }

    /// How the card's decoder ended, once the reader has all of its pictures.
    fn end(&self, pid: u32) -> Option<End> {
        lock(&self.ended).and_then(|(whose, end)| (whose == pid).then_some(end))
    }

    /// The same, waiting for it. `None`: stopped.
    fn wait_end(&self, pid: u32) -> Option<End> {
        while !self.stopped() {
            if let Some(end) = self.end(pid) {
                return Some(end);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}

/// Dropped, the decoders and the threads of the track end.
struct Decoding(Arc<Children>);

impl Drop for Decoding {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
        for mut child in lock(&self.0.running).drain(..) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn picture_size(config: &Config) -> (u32, u32) {
    decode::Info { duration: 0.0, width: config.width, height: config.height, alpha: false, alpha_decoder: None, no_matrix: false, no_range: false, audio: false, coded: None }.decoded(WIDEST)
}

fn command(ffmpeg: &Path) -> Command {
    let mut cmd = decode::command(ffmpeg);
    cmd.args(["-loglevel", "error", "-probesize", "32", "-analyzeduration", "0", "-copyts"]);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd
}

/// FFmpeg's times are from [`mkv::LEAD`] on. `first`: of the first picture
/// wanted. Every picture comes out with a line that says its time.
fn video_command(ffmpeg: &Path, config: &Config, first: Micros) -> Command {
    let (w, h) = picture_size(config);
    // H.264's decoder starts from what the header says; these two forget it.
    let from = if config.is_hd() && matches!(config.codec, Codec::Vp9 | Codec::Av1) {
        ":in_color_matrix=bt709"
    } else {
        ""
    };
    let to = if config.is_hd() { "bt709" } else { "bt601" };
    let mut cmd = command(ffmpeg);
    cmd.args(["-threads", "4", "-protocol_whitelist", "pipe", "-format_whitelist", "matroska,webm", "-f", "matroska", "-i", "pipe:0", "-an"])
        .args(["-vf", &format!("trim=start={:.4},scale={w}:{h}{from}:out_color_matrix={to}:out_range=tv", seconds(mkv::LEAD + first) - 0.002)])
        .args(["-fps_mode", "passthrough", "-stats_enc_pre", "pipe:2", "-stats_enc_pre_fmt", "T{pts} {tb}"])
        .args(["-pix_fmt", "yuv420p", "-c:v", "rawvideo", "-f", "rawvideo", "pipe:1"]);
    cmd
}

/// Exactly from the run's start on: silence where there is nothing.
fn audio_command(ffmpeg: &Path, format: Format, rate: f64) -> Command {
    let Format { rate: hz, channels } = format;
    // `first_pts` counts at the rate that comes in, whatever its manual says:
    // so first to the speakers' rate, then to the time.
    let mut filter = format!("aresample={hz},aresample={hz}:async=1:first_pts={}", mkv::LEAD / SECOND * hz as i64);
    // One atempo goes down to half.
    let mut left = rate;
    while left < 0.5 {
        filter += ",atempo=0.5";
        left *= 2.0;
    }
    if (left - 1.0).abs() > 1e-6 {
        filter += &format!(",atempo={left:.5}");
    }
    let mut cmd = command(ffmpeg);
    cmd.args(["-protocol_whitelist", "pipe", "-format_whitelist", "matroska,webm", "-f", "matroska", "-i", "pipe:0", "-vn", "-af", &filter])
        .args(["-ac", &channels.to_string(), "-ar", &hz.to_string(), "-f", "f32le", "pipe:1"]);
    cmd
}

/// The time of the picture shown at `at`: the one a decoder starts with.
fn shown_at(source: &Source, track: TrackRef, at: Micros) -> Micros {
    let Some(mut cursor) = source.seek(track, at) else {
        return at;
    };
    let (mut first, mut best) = (None, None);
    while let Next::Frame(frame) = source.next(track, &mut cursor) {
        first = Some(first.map_or(frame.pts, |f: Micros| f.min(frame.pts)));
        if frame.pts <= at {
            best = Some(best.map_or(frame.pts, |b: Micros| b.max(frame.pts)));
        }
        // Frames may be out of order, but not by this much.
        if frame.pts > at + SECOND {
            break;
        }
    }
    best.or(first).unwrap_or(at)
}

/// Gives a decoder the track's frames from `at` on, as they are there.
fn feed<O>(
    source: &Source,
    track: TrackRef,
    mut at: Micros,
    children: &Children,
    runs: Sender<Run<O>>,
    make: impl Fn(&Config, Micros) -> Result<Started<O>, String>,
) -> Result<(), String> {
    let mut failed = 0;
    'run: loop {
        let mut cursor = loop {
            if children.stopped() {
                return Ok(());
            }
            let version = source.version();
            if let Some(cursor) = source.seek(track, at) {
                break cursor;
            }
            if source.is_closed() || source.is_over(track, at) {
                return Ok(());
            }
            source.wait(version, Duration::from_millis(100));
        };
        let Next::Frame(first) = source.next(track, &mut cursor) else {
            continue;
        };
        let config = first.config.clone();
        let Started { mut child, out, size, on_card } = make(&config, at)?;
        let Some(mut input) = child.stdin.take() else {
            return Err("The decoder takes no input".into());
        };
        let (pid, from) = (child.id(), at);
        let run = Run { pid, out, from, size, hd: config.is_hd() };
        if !children.add(child) || runs.send(run).is_err() {
            return Ok(());
        }
        // Where FFmpeg goes on, when the card gave up.
        let left = |last: Option<Micros>| last.unwrap_or(from);
        let mut bytes = mkv::header(&config);
        mkv::frame(&first, at, &mut bytes);
        let mut fed = 0;
        loop {
            children.giving.store(true, Ordering::Relaxed);
            let given = input.write_all(&bytes);
            children.giving.store(false, Ordering::Relaxed);
            if given.is_err() {
                if children.stopped() {
                    return Ok(());
                }
                if on_card {
                    match children.wait_end(pid) {
                        Some(End::GaveUp(last)) => {
                            at = left(last);
                            continue 'run;
                        }
                        Some(End::Over) => {}
                        None => return Ok(()),
                    }
                }
                // It gave up on what it was given: on after that.
                failed = if fed > 30 { 0 } else { failed + 1 };
                if failed > 3 {
                    return Err("It cannot be decoded".into());
                }
                at = cursor.end;
                continue 'run;
            }
            fed += 1;
            bytes.clear();
            loop {
                if children.stopped() {
                    return Ok(());
                }
                let version = source.version();
                match source.next(track, &mut cursor) {
                    Next::Frame(frame) if *frame.config == *config => {
                        mkv::frame(&frame, at, &mut bytes);
                        break;
                    }
                    // Another quality: another decoder.
                    Next::Frame(frame) => {
                        at = frame.pts;
                        continue 'run;
                    }
                    Next::Moved => {
                        at = cursor.end;
                        continue 'run;
                    }
                    Next::Nothing => {
                        let over = source.is_closed() || source.is_over(track, cursor.end);
                        if !on_card {
                            if over {
                                return Ok(());
                            }
                        } else if over {
                            // Its input ends, and it may still give up on what it has.
                            drop(input);
                            children.giving.store(true, Ordering::Relaxed);
                            if let Some(End::GaveUp(last)) = children.wait_end(pid) {
                                at = left(last);
                                continue 'run;
                            }
                            return Ok(());
                        } else if let Some(End::GaveUp(last)) = children.end(pid) {
                            at = left(last);
                            continue 'run;
                        }
                        source.wait(version, Duration::from_millis(100));
                    }
                }
            }
        }
    }
}

/// A decoder that was started, and how large its pictures are.
struct Started<O> {
    child: Child,
    out: O,
    size: (u32, u32),
    on_card: bool,
}

fn started(mut cmd: Command, size: (u32, u32)) -> Result<Started<Pipes>, String> {
    let mut child = cmd.spawn().map_err(|e| format!("FFmpeg did not start: {e}"))?;
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        return Err("FFmpeg gave no output".into());
    };
    Ok(Started { child, out: (out, err), size, on_card: false })
}

/// The card's decoder for a track's pictures.
#[cfg(target_os = "linux")]
fn started_on_card((program, node): (&Path, &Path), config: &Config, first: Micros) -> std::io::Result<Started<Decoded>> {
    use varco_gpu::decoder::{Decoder, Input};
    let (child, pictures) = Decoder::start(program, node, seconds(mkv::LEAD + first), Input::Pipe("matroska"))?.split();
    Ok(Started { child, out: Decoded::Card { pictures, jumped: first > 0 }, size: (config.width, config.height), on_card: true })
}

struct Picture {
    at: f64,
    size: (u32, u32),
    image: Image,
}

/// `T3600033333 1/1000000` → seconds.
fn stamp(line: &str) -> Option<f64> {
    let (pts, base) = line.strip_prefix('T')?.split_once(' ')?;
    let (num, den) = base.trim().split_once('/')?;
    let (pts, num, den): (f64, f64, f64) = (pts.parse().ok()?, num.parse().ok()?, den.parse().ok()?);
    (den > 0.0).then_some(pts * num / den)
}

/// Reads one of the card's decoders to its end. `None`: nobody wants its pictures any more.
#[cfg(target_os = "linux")]
fn read_card(
    pid: u32,
    out: &varco_gpu::decoder::Pictures,
    jumped: bool,
    shift: f64,
    children: &Children,
    tx: &SyncSender<Picture>,
) -> Option<End> {
    let (mut last, mut since) = (None, Instant::now());
    let why = loop {
        if children.stopped() {
            return None;
        }
        match out.next() {
            Ok(Some(_)) if varco_gpu::known::gave_up() => break Some("it was given up".to_string()),
            Ok(Some(picture)) => {
                let (at, size) = (picture.at() + shift, picture.size());
                tx.send(Picture { at, size, image: Image::Card(Arc::new(picture)) }).ok()?;
                (last, since) = (Some(micros(at)), Instant::now());
            }
            Ok(None) => break None,
            Err(why) if why.kind() == std::io::ErrorKind::WouldBlock => {
                // It may only wait for the page to have more of the video, or to be done with some.
                if !children.giving.load(Ordering::Relaxed) || out.all_out() {
                    since = Instant::now();
                } else if since.elapsed() > card::hung_after(jumped && last.is_none()) {
                    varco_gpu::known::give_up("it hangs");
                    break Some("it hangs".to_string());
                }
            }
            Err(why) => break Some(why.to_string()),
        }
    };
    // Then it was killed, and did not give up.
    if children.stopped() {
        return None;
    }
    let words = children.take(pid).map(|mut child| card::last_words(&mut child)).unwrap_or_default();
    let Some(why) = why else {
        return Some(End::Over);
    };
    tracing::info!(target: "browser", "media not on the card: {why}, {words}");
    Some(End::GaveUp(last))
}

fn read_pictures(
    runs: Receiver<Run<Decoded>>,
    children: &Children,
    pictures: &Pictures,
    #[cfg_attr(not(target_os = "linux"), expect(unused_variables))] not_card: &AtomicBool,
    tx: SyncSender<Picture>,
) {
    for run in runs {
        let shift = seconds(run.from - mkv::LEAD);
        let (mut out, err) = match run.out {
            Decoded::Memory(pipes) => pipes,
            #[cfg(target_os = "linux")]
            Decoded::Card { pictures, jumped } => {
                let Some(end) = read_card(run.pid, &pictures, jumped, shift, children, &tx) else {
                    return;
                };
                if matches!(end, End::GaveUp(_)) {
                    not_card.store(true, Ordering::Relaxed);
                }
                *lock(&children.ended) = Some((run.pid, end));
                continue;
            }
        };
        let mut lines = BufReader::new(err).lines();
        let mut planes = vec![0; decode::Pixels::Planes { hd: run.hd, no_matrix: false, no_range: false }.len(run.size)];
        'pictures: loop {
            let at = loop {
                match lines.next() {
                    Some(Ok(line)) => match stamp(&line) {
                        Some(at) => break at,
                        None => tracing::debug!(target: "browser", "media: {line}"),
                    },
                    _ => break 'pictures,
                }
            };
            if out.read_exact(&mut planes).is_err() {
                break;
            }
            let image = match pictures.bgra(&planes, run.size, run.hd) {
                Ok(image) => image,
                Err(why) => {
                    tracing::warn!(target: "browser", "media: {why}");
                    break;
                }
            };
            if tx.send(Picture { at: at + shift, size: run.size, image: Image::Memory(image) }).is_err() {
                return;
            }
        }
        children.over(run.pid);
    }
}

/// How the speakers take the sound.
#[derive(Clone, Copy, PartialEq)]
struct Format {
    rate: u32,
    channels: u32,
}

/// The sound between the decoder and the speakers, and what they are at.
#[derive(Default)]
struct Ring {
    samples: VecDeque<f32>,
    /// Counted in moments, one sample for each channel.
    read: u64,
    written: u64,
    /// From this moment on: the media's time, and how much of it a moment is.
    marks: VecDeque<(u64, f64, f64)>,
    ended: bool,
    /// Nothing is to be heard.
    hold: bool,
    /// The media's time that is heard at an instant, how fast it goes on, and
    /// up to where there is sound.
    heard: Option<(Instant, f64, f64, f64)>,
}

impl Ring {
    fn time(&self, moment: u64) -> Option<(f64, f64)> {
        let (from, at, speed) = self.marks.iter().rev().find(|(from, ..)| *from <= moment)?;
        Some((at + (moment - from) as f64 * speed, *speed))
    }

    /// What is heard now, once something is.
    fn now(&self) -> Option<f64> {
        let (since, at, speed, end) = self.heard?;
        let now = Instant::now();
        let past = now.saturating_duration_since(since).as_secs_f64() - since.saturating_duration_since(now).as_secs_f64();
        Some((at + past * speed).min(end))
    }

    fn fill(&mut self, out: &mut [f32], format: Format, latency: Duration, volume: &Volume) {
        let channels = format.channels.max(1) as usize;
        let moments = if self.hold { 0 } else { (out.len() / channels).min(self.samples.len() / channels) };
        let sound = moments * channels;
        for (o, s) in out.iter_mut().zip(self.samples.drain(..sound)) {
            *o = s;
        }
        volume.apply(&mut out[..sound]);
        out[sound..].fill(0.0);
        if moments == 0 {
            return;
        }
        if let Some((at, per_moment)) = self.time(self.read) {
            let end = at + moments as f64 * per_moment;
            self.heard = Some((Instant::now() + latency, at, per_moment * format.rate as f64, end));
        }
        self.read += moments as u64;
        while self.marks.get(1).is_some_and(|(from, ..)| *from <= self.read) {
            self.marks.pop_front();
        }
    }

    fn is_over(&self) -> bool {
        self.ended && self.samples.is_empty()
    }
}

fn read_sound(runs: Receiver<Run<Pipes>>, children: &Children, ring: &Mutex<Ring>, format: Format, rate: f64) {
    let channels = format.channels.max(1) as usize;
    let most = (SOUND_AHEAD * format.rate as f64) as usize * channels;
    let mut chunk = [0u8; 16 * 1024];
    for run in runs {
        let (mut out, mut err) = run.out;
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = err.read_to_string(&mut text);
            if let Some(line) = text.lines().last() {
                tracing::debug!(target: "browser", "media: {line}");
            }
        });
        {
            let mut ring = lock(ring);
            let mark = (ring.written, seconds(run.from), rate / format.rate as f64);
            ring.marks.push_back(mark);
        }
        let mut carry: Vec<u8> = Vec::new();
        loop {
            if children.stopped() {
                return;
            }
            if lock(ring).samples.len() > most {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            let n = match out.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            carry.extend_from_slice(&chunk[..n]);
            let moment = channels * 4;
            let whole = carry.len() / moment * moment;
            let mut ring = lock(ring);
            ring.samples.extend(carry[..whole].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
            ring.written += (whole / moment) as u64;
            drop(ring);
            carry.drain(..whole);
        }
        children.over(run.pid);
    }
    lock(ring).ended = true;
}

/// The default speakers, open while a player with sound plays.
struct Speakers {
    /// Whose sound: another after each jump.
    ring: Arc<Mutex<Arc<Mutex<Ring>>>>,
    quit: Arc<AtomicBool>,
}

impl Drop for Speakers {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
    }
}

impl Speakers {
    fn format() -> Option<Format> {
        use cpal::traits::{DeviceTrait, HostTrait};
        let config = cpal::default_host().default_output_device()?.default_output_config().ok()?.config();
        Some(Format { rate: config.sample_rate, channels: config.channels.max(1) as u32 })
    }

    fn open(ring: Arc<Mutex<Ring>>, format: Format, volume: Arc<Volume>) -> Result<Speakers, String> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let ring = Arc::new(Mutex::new(ring));
        let quit = Arc::new(AtomicBool::new(false));
        let (shared, done) = (ring.clone(), quit.clone());
        let (ready, opened) = sync_channel::<Result<(), String>>(1);
        // The stream lives on its own thread (it is not Send on every system).
        std::thread::spawn(move || {
            let open = || -> Result<cpal::Stream, String> {
                let device = cpal::default_host().default_output_device().ok_or("No speakers found.")?;
                let supported = device.default_output_config().map_err(|e| format!("Speakers: {e}"))?;
                #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
                let mut config: cpal::StreamConfig = supported.config();
                // ALSA's own choice is some 20 ms, which a busy machine misses,
                // and then it is silent for a second or more.
                #[cfg(target_os = "linux")]
                if let cpal::SupportedBufferSize::Range { min, max } = supported.buffer_size() {
                    config.buffer_size = cpal::BufferSize::Fixed((format.rate / 20).clamp(*min, *max));
                }
                if (Format { rate: config.sample_rate, channels: config.channels as u32 }) != format {
                    return Err("The speakers changed.".into());
                }
                let fill = move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    let time = info.timestamp();
                    let latency = time.playback.duration_since(time.callback);
                    let ring = lock(&shared).clone();
                    lock(&ring).fill(out, format, latency, &volume);
                };
                let on_error = |e| tracing::warn!(target: "browser", "media sound: {e}");
                let stream = match supported.sample_format() {
                    cpal::SampleFormat::F32 => device.build_output_stream::<f32, _, _>(config, fill, on_error, None),
                    cpal::SampleFormat::I16 => device.build_output_stream::<i16, _, _>(
                        config,
                        move |out: &mut [i16], info: &cpal::OutputCallbackInfo| {
                            let mut f = vec![0.0f32; out.len()];
                            fill(&mut f, info);
                            for (o, s) in out.iter_mut().zip(f) {
                                *o = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                            }
                        },
                        on_error,
                        None,
                    ),
                    cpal::SampleFormat::I32 => device.build_output_stream::<i32, _, _>(
                        config,
                        move |out: &mut [i32], info: &cpal::OutputCallbackInfo| {
                            let mut f = vec![0.0f32; out.len()];
                            fill(&mut f, info);
                            for (o, s) in out.iter_mut().zip(f) {
                                *o = (s.clamp(-1.0, 1.0) as f64 * 2_147_483_647.0) as i32;
                            }
                        },
                        on_error,
                        None,
                    ),
                    other => return Err(format!("Speakers' sample format {other:?} is not supported.")),
                }
                .map_err(|e| format!("Speakers: {e}"))?;
                stream.play().map_err(|e| format!("Speakers: {e}"))?;
                Ok(stream)
            };
            match open() {
                Ok(stream) => {
                    let _ = ready.send(Ok(()));
                    while !done.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    drop(stream);
                }
                Err(why) => {
                    let _ = ready.send(Err(why));
                }
            }
        });
        opened.recv().map_err(|_| "The speakers did not open.".to_string())??;
        Ok(Speakers { ring, quit })
    }
}

/// The pictures being decoded.
struct Video {
    _decoding: Decoding,
    pictures: Receiver<Picture>,
    next: Option<Picture>,
    over: bool,
}

impl Video {
    fn poll(&mut self) {
        if self.next.is_none() && !self.over {
            match self.pictures.try_recv() {
                Ok(picture) => self.next = Some(picture),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.over = true,
            }
        }
    }
}

/// The sound being decoded.
struct Audio {
    _decoding: Decoding,
    ring: Arc<Mutex<Ring>>,
}

impl Drop for Audio {
    fn drop(&mut self) {
        lock(&self.ring).hold = true;
    }
}

enum State {
    /// The page has not appended what the tracks are.
    Waiting,
    /// Decoding, up to the first picture and some sound; a jump to tell the
    /// page of.
    Starting(Option<f64>),
    Started,
    /// Paused for long: the decoders are gone.
    Resting,
    /// The end was reached: a page that loops seeks back at once and goes on
    /// playing, else the player is paused a moment later.
    Over(Instant),
}

struct Player {
    ffmpeg: PathBuf,
    source: Arc<Source>,
    shared: Arc<Shared>,
    events: Events,
    renderer: Renderer,
    memory: Pictures,
    /// The card did not manage this video: FFmpeg does.
    not_card: Arc<AtomicBool>,
    /// What went wrong on the feeders' threads.
    errors: (Sender<String>, Receiver<String>),
    state: State,
    playing: bool,
    rate: f64,
    position: f64,
    video: Option<Video>,
    audio: Option<Audio>,
    format: Option<Format>,
    speakers: Option<Speakers>,
    /// The clock without a sound: from when, and the position then.
    wall: Option<(Instant, f64)>,
    told: Instant,
    since_pause: Instant,
}

/// Plays `source` until the page's player is gone.
pub(crate) fn run(
    ffmpeg: PathBuf,
    source: Arc<Source>,
    shared: Arc<Shared>,
    events: Events,
    renderer: Renderer,
    inbox: &Receiver<Ask>,
) {
    let mut player = Player {
        ffmpeg,
        source,
        shared,
        events,
        renderer,
        memory: Pictures::default(),
        not_card: Arc::default(),
        errors: channel(),
        state: State::Waiting,
        playing: false,
        rate: 1.0,
        position: 0.0,
        video: None,
        audio: None,
        format: None,
        speakers: None,
        wall: None,
        told: Instant::now(),
        since_pause: Instant::now(),
    };
    loop {
        let wait = match player.state {
            State::Starting(_) => Duration::from_millis(4),
            State::Started if player.playing => player.until_next(),
            State::Waiting | State::Over(_) => Duration::from_millis(30),
            State::Started | State::Resting => Duration::from_millis(500),
        };
        match inbox.recv_timeout(wait) {
            Ok(ask) => player.asked(ask),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        player.tick();
    }
}

impl Player {
    /// Until the next picture is due, or something else is to be looked at.
    fn until_next(&self) -> Duration {
        let next = self.video.as_ref().and_then(|video| video.next.as_ref());
        let left = next.map_or(1.0, |next| (next.at - TO_SCREEN * self.rate - self.now()) / self.rate.max(0.1));
        Duration::from_secs_f64(left.clamp(0.001, 0.004))
    }

    fn tell(&self, event: PlayerEvent) {
        let _ = self.events.send(event);
    }

    fn asked(&mut self, ask: Ask) {
        match ask {
            Ask::Play if !self.playing => {
                self.playing = true;
                match self.state {
                    State::Resting => self.start(None),
                    State::Over(_) => self.state = State::Started,
                    State::Started => self.go(),
                    _ => {}
                }
                self.tell(PlayerEvent::StateChanged(PlaybackState::Playing));
            }
            Ask::Pause if self.playing => {
                self.position = self.now();
                self.playing = false;
                self.since_pause = Instant::now();
                self.hold();
                self.tell(PlayerEvent::StateChanged(PlaybackState::Paused));
            }
            Ask::Seek(at) => {
                self.position = at;
                self.start(Some(at));
            }
            Ask::Rate(rate) if rate != self.rate => {
                self.position = self.now();
                self.rate = rate;
                if matches!(self.state, State::Started | State::Starting(_)) {
                    let seek = if let State::Starting(seek) = self.state { seek } else { None };
                    self.hold();
                    self.start_audio();
                    self.state = State::Starting(seek);
                }
            }
            _ => {}
        }
    }

    /// Where the playing is.
    fn now(&self) -> f64 {
        if !self.playing || !matches!(self.state, State::Started) {
            return self.position;
        }
        let at = match (&self.audio, self.wall) {
            (_, Some((since, at))) => at + since.elapsed().as_secs_f64() * self.rate,
            (Some(audio), None) => lock(&audio.ring).now().unwrap_or(self.position),
            (None, None) => self.position,
        };
        at.max(self.position)
    }

    fn hold(&mut self) {
        self.wall = None;
        if let Some(audio) = &self.audio {
            lock(&audio.ring).hold = true;
        }
    }

    /// The pictures and the sound go.
    fn go(&mut self) {
        if self.rate <= 0.0 {
            return;
        }
        let format = self.format;
        if let (Some(audio), Some(format)) = (&self.audio, format) {
            match &self.speakers {
                Some(speakers) => *lock(&speakers.ring) = audio.ring.clone(),
                None => match Speakers::open(audio.ring.clone(), format, self.shared.volume.clone()) {
                    Ok(speakers) => self.speakers = Some(speakers),
                    // The pictures go on by the clock on the wall.
                    Err(why) => {
                        tracing::warn!(target: "browser", "media sound: {why}");
                        self.audio = None;
                    }
                },
            }
        }
        match &self.audio {
            Some(audio) => {
                let mut ring = lock(&audio.ring);
                ring.heard = None;
                ring.hold = false;
            }
            None => self.wall = Some((Instant::now(), self.position)),
        }
    }

    /// Decodes from the position on.
    fn start(&mut self, seek: Option<f64>) {
        self.hold();
        self.video = None;
        self.audio = None;
        self.state = State::Starting(seek);
        let playing = self.source.playing();
        if !self.source.is_ready() || (playing.video.is_none() && playing.audio.is_none()) {
            self.state = State::Waiting;
            return;
        }
        if let (Some((track, _)), true) = (playing.video, self.renderer.is_some()) {
            let children = Arc::new(Children::default());
            let (tx, pictures) = sync_channel(AHEAD);
            let at = micros(self.position);
            let (ffmpeg, source, memory) = (self.ffmpeg.clone(), self.source.clone(), self.memory.clone());
            let (not_card, gave_up) = (self.not_card.clone(), self.not_card.clone());
            self.spawn(track, at, children.clone(), move |config, from| {
                let first = shown_at(&source, track, from) - from;
                #[cfg(target_os = "linux")]
                if !not_card.load(Ordering::Relaxed)
                    && let Some(decoder) = card::decoder(config.codec.name(), config.bits(), (config.width, config.height))
                {
                    match started_on_card(decoder, config, first) {
                        Ok(started) => return Ok(started),
                        Err(why) => tracing::warn!(target: "browser", "media on the card: {why}"),
                    }
                }
                #[cfg(not(target_os = "linux"))]
                let _ = &not_card;
                let Started { child, out, size, on_card } = started(video_command(&ffmpeg, config, first), picture_size(config))?;
                Ok(Started { child, out: Decoded::Memory(out), size, on_card })
            }, move |runs, children| read_pictures(runs, children, &memory, &gave_up, tx));
            self.video = Some(Video { _decoding: Decoding(children), pictures, next: None, over: false });
        }
        self.start_audio();
    }

    fn start_audio(&mut self) {
        self.audio = None;
        let Some((track, _)) = self.source.playing().audio else {
            return;
        };
        if self.rate <= 0.0 {
            return;
        }
        if self.format.is_none() {
            self.format = Speakers::format();
        }
        let Some(format) = self.format else {
            return;
        };
        let children = Arc::new(Children::default());
        let ring = Arc::new(Mutex::new(Ring { hold: true, ..Ring::default() }));
        let (into, rate, ffmpeg) = (ring.clone(), self.rate, self.ffmpeg.clone());
        let at = micros(self.position);
        self.spawn(
            track,
            at,
            children.clone(),
            move |_, _| started(audio_command(&ffmpeg, format, rate), (0, 0)),
            move |runs, children| read_sound(runs, children, &into, format, rate),
        );
        self.audio = Some(Audio { _decoding: Decoding(children), ring });
    }

    fn spawn<O: Send + 'static>(
        &self,
        track: TrackRef,
        at: Micros,
        children: Arc<Children>,
        make: impl Fn(&Config, Micros) -> Result<Started<O>, String> + Send + 'static,
        read: impl FnOnce(Receiver<Run<O>>, &Children) + Send + 'static,
    ) {
        let (tx, runs) = channel();
        let (source, errors, own) = (self.source.clone(), self.errors.0.clone(), children.clone());
        std::thread::spawn(move || {
            if let Err(why) = feed(&source, track, at, &own, tx, make) {
                let _ = errors.send(why);
            }
        });
        std::thread::spawn(move || read(runs, &children));
    }

    fn show(&self, picture: Picture) {
        let (width, height) = picture.size;
        let image = Arc::new(picture.image);
        if let (Some(video), Some(frame)) = (&self.renderer, VideoFrame::new(width as i32, height as i32, image)) {
            lock(video).render(frame);
            self.tell(PlayerEvent::VideoFrameUpdated);
        }
    }

    fn tick(&mut self) {
        while let Ok(why) = self.errors.1.try_recv() {
            self.tell(PlayerEvent::Error(why));
        }
        match self.state {
            State::Waiting => {
                if self.source.is_ready() {
                    self.start(None);
                }
            }
            State::Resting => {}
            State::Starting(seek) => self.starting(seek),
            State::Started if self.playing => self.going(),
            State::Started => {
                if self.since_pause.elapsed() > PAUSED_LONG {
                    self.video = None;
                    self.audio = None;
                    self.speakers = None;
                    self.state = State::Resting;
                }
            }
            State::Over(since) => {
                if self.playing && since.elapsed() > Duration::from_millis(300) {
                    self.playing = false;
                    self.shared.paused.store(true, Ordering::Relaxed);
                }
            }
        }
    }

    fn starting(&mut self, seek: Option<f64>) {
        if let Some(video) = &mut self.video {
            video.poll();
            if video.next.is_none() && !video.over {
                return;
            }
        }
        if let (Some(audio), Some(format)) = (&self.audio, self.format) {
            let ring = lock(&audio.ring);
            if !ring.ended && (ring.written as f64) < SOUND_LEAST * format.rate as f64 {
                return;
            }
        }
        // The first picture is the one at the position; after a change of
        // speed they go on from where they were.
        let position = self.position;
        let due = self.video.as_mut().and_then(|v| v.next.take_if(|p| p.at <= position + 0.001 || seek.is_some()));
        if let Some(picture) = due {
            self.show(picture);
        }
        self.state = State::Started;
        if let Some(at) = seek {
            self.tell(PlayerEvent::SeekDone(at));
        }
        self.since_pause = Instant::now();
        if self.playing {
            self.go();
        }
    }

    fn going(&mut self) {
        let now = self.now();
        self.position = now;
        let mut due = None;
        if let Some(video) = &mut self.video {
            loop {
                video.poll();
                match video.next.take_if(|p| p.at <= now + TO_SCREEN * self.rate) {
                    Some(picture) => due = Some(picture),
                    None => break,
                }
            }
            // As for a file (media.rs): a page that is behind gets the next one.
            if !video.over && self.memory.crowded() && due.is_some() {
                let late = due.take();
                video.next = video.next.take().or(late);
            }
        }
        if let Some(picture) = due {
            self.show(picture);
        }
        let silent = self.audio.as_ref().is_none_or(|a| lock(&a.ring).is_over());
        if silent && self.wall.is_none() && self.rate > 0.0 {
            // The sound is over before the pictures.
            self.wall = Some((Instant::now(), now));
        }
        let duration = self.source.duration();
        let shown = self.video.as_ref().is_none_or(|v| v.over && v.next.is_none());
        let over = silent && shown && self.source.is_ended() && duration.is_none_or(|d| now >= d - 0.05);
        if over {
            self.position = duration.unwrap_or(now);
            self.hold();
            self.state = State::Over(Instant::now());
            self.tell(PlayerEvent::PositionChanged(self.position));
            self.tell(PlayerEvent::EndOfStream);
        } else if self.told.elapsed() >= POSITION_EVERY {
            self.told = Instant::now();
            self.tell(PlayerEvent::PositionChanged(now));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_says_its_time() {
        assert_eq!(stamp("T3600033333 1/1000000"), Some(3600.033333));
        assert_eq!(stamp("[h264] error while decoding"), None);
    }

    /// What is heard is what the speakers were given, less what they have
    /// not played yet.
    #[test]
    fn the_sound_is_the_clock() {
        let format = Format { rate: 1000, channels: 2 };
        let mut ring = Ring { samples: vec![0.5; 400].into(), written: 200, ..Ring::default() };
        ring.marks.push_back((0, 10.0, 0.001));
        ring.marks.push_back((150, 20.0, 0.002));
        let mut out = [1.0; 200];
        let volume = Volume::new(None);
        volume.set(0.5);
        ring.fill(&mut out, format, Duration::from_millis(500), &volume);
        assert_eq!(out[199], 0.25);
        let now = ring.now().unwrap();
        assert!((9.49..9.6).contains(&now), "{now}");
        assert_eq!(ring.time(160).map(|t| (t.0 * 1000.0).round()), Some(20020.0));
        ring.hold = true;
        ring.fill(&mut out, format, Duration::ZERO, &volume);
        assert_eq!((out[0], ring.read), (0.0, 100));
    }
}
