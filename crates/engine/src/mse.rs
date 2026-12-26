//! Playing what a page's `MediaSource` holds. The frames come out of
//! [`media_source::Source`] coded, go through FFmpeg (one for the pictures, one
//! for the sound, fed over a pipe as they are needed) and are shown by the
//! sound's own clock: what the speakers are playing at this moment.
//!
//! Each track has a feeder and a reader. When the page changes the quality,
//! or puts other frames where some were, the feeder ends that FFmpeg and
//! starts another from that time on: a [`Run`]. The reader reads one after
//! the other, so the pictures and the sound go on without a break.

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

/// One FFmpeg, decoding a track from `from` on.
struct Run {
    pid: u32,
    out: ChildStdout,
    err: ChildStderr,
    from: Micros,
    size: (u32, u32),
    hd: bool,
}

/// The FFmpegs of a track, to stop them from outside.
#[derive(Default)]
struct Children {
    stop: AtomicBool,
    running: Mutex<Vec<Child>>,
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

    /// Its output is at its end.
    fn over(&self, pid: u32) {
        let child = {
            let mut running = lock(&self.running);
            running.iter().position(|c| c.id() == pid).map(|at| running.swap_remove(at))
        };
        if let Some(mut child) = child {
            let _ = child.wait();
        }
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
    decode::Info { duration: 0.0, width: config.width, height: config.height, alpha: false, alpha_decoder: None, no_matrix: false, no_range: false, audio: false }.decoded(WIDEST)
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

/// Gives FFmpeg the track's frames from `at` on, as they are there.
fn feed(
    source: &Source,
    track: TrackRef,
    mut at: Micros,
    children: &Children,
    runs: Sender<Run>,
    make: impl Fn(&Config, Micros) -> (Command, (u32, u32)),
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
        let (mut cmd, size) = make(&config, at);
        let mut child = cmd.spawn().map_err(|e| format!("FFmpeg did not start: {e}"))?;
        let (Some(mut input), Some(out), Some(err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("FFmpeg gave no output".into());
        };
        let run = Run { pid: child.id(), out, err, from: at, size, hd: config.is_hd() };
        if !children.add(child) || runs.send(run).is_err() {
            return Ok(());
        }
        let mut bytes = mkv::header(&config);
        mkv::frame(&first, at, &mut bytes);
        let mut fed = 0;
        loop {
            if input.write_all(&bytes).is_err() {
                if children.stopped() {
                    return Ok(());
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
                        if source.is_closed() || source.is_over(track, cursor.end) {
                            return Ok(());
                        }
                        source.wait(version, Duration::from_millis(100));
                    }
                }
            }
        }
    }
}

struct Picture {
    at: f64,
    size: (u32, u32),
    image: Arc<Vec<u8>>,
}

/// `T3600033333 1/1000000` → seconds.
fn stamp(line: &str) -> Option<f64> {
    let (pts, base) = line.strip_prefix('T')?.split_once(' ')?;
    let (num, den) = base.trim().split_once('/')?;
    let (pts, num, den): (f64, f64, f64) = (pts.parse().ok()?, num.parse().ok()?, den.parse().ok()?);
    (den > 0.0).then_some(pts * num / den)
}

fn read_pictures(runs: Receiver<Run>, children: &Children, pictures: &Pictures, tx: SyncSender<Picture>) {
    for run in runs {
        let mut lines = BufReader::new(run.err).lines();
        let mut out = run.out;
        let shift = seconds(run.from - mkv::LEAD);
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
            if tx.send(Picture { at: at + shift, size: run.size, image }).is_err() {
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

fn read_sound(runs: Receiver<Run>, children: &Children, ring: &Mutex<Ring>, format: Format, rate: f64) {
    let channels = format.channels.max(1) as usize;
    let most = (SOUND_AHEAD * format.rate as f64) as usize * channels;
    let mut chunk = [0u8; 16 * 1024];
    for run in runs {
        let mut out = run.out;
        let mut err = run.err;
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
            State::Starting(_) => 4,
            State::Started if player.playing => 4,
            State::Waiting | State::Over(_) => 30,
            State::Started | State::Resting => 500,
        };
        match inbox.recv_timeout(Duration::from_millis(wait)) {
            Ok(ask) => player.asked(ask),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        player.tick();
    }
}

impl Player {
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
            self.spawn(track, at, children.clone(), move |config, from| {
                let first = shown_at(&source, track, from);
                (video_command(&ffmpeg, config, first - from), picture_size(config))
            }, move |runs, children| read_pictures(runs, children, &memory, tx));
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
            move |_, _| (audio_command(&ffmpeg, format, rate), (0, 0)),
            move |runs, children| read_sound(runs, children, &into, format, rate),
        );
        self.audio = Some(Audio { _decoding: Decoding(children), ring });
    }

    fn spawn(
        &self,
        track: TrackRef,
        at: Micros,
        children: Arc<Children>,
        make: impl Fn(&Config, Micros) -> (Command, (u32, u32)) + Send + 'static,
        read: impl FnOnce(Receiver<Run>, &Children) + Send + 'static,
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
        let image = Arc::new(Image(picture.image));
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
