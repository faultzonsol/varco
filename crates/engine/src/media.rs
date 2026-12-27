//! What a page's `<video>` and `<audio>` play, on the app's side: the pages ask for it from their
//! own processes ([`crate::distant`]). It is made of FFmpeg ([`decode`]): Servo is built without
//! GStreamer, whose libraries an app can hardly carry on every system; FFmpeg is one program beside
//! the app.
//!
//! What the page downloads goes to a temporary file, and FFmpeg reads that:
//! its description as soon as enough of it is there, then pictures and sound
//! from the position on. A part that is not there yet is waited for. What a
//! page puts together itself, with a `MediaSource`, is played by [`mse`].
//!
//! [`mse`]: crate::mse

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use media_source::Source;
use servo_base::generic_channel::{GenericCallback, GenericSharedMemory};
use servo_base::id::WebViewId;
use servo_media::player::apart::{self, NewPlayer, News, Order};
use servo_media::player::metadata::Metadata;
use servo_media::player::{PlaybackState, PlayerEvent};
use varco_gpu::{Picture, Shown};

#[cfg(target_os = "linux")]
use crate::card;
use crate::decode::{self, FPS, Frame, Info, Pixels, Session};
use crate::sound::Volume;

/// The widest picture decoded.
const WIDEST: u32 = 1920;
/// The least to have before asking FFmpeg what it is.
const ENOUGH: u64 = 256 * 1024;
/// What more must come before going on from where the file ended.
const MORE: u64 = 1024 * 1024;
/// What FFmpeg may read of a page's file: that file alone, and only when it is a video or a sound, never a
/// playlist, which names other files.
const LIMITS: [&str; 4] = [
    "-protocol_whitelist",
    "file",
    "-format_whitelist",
    "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,mp3,aac,wav,flac",
];
/// How often the page hears the position.
const POSITION_EVERY: Duration = Duration::from_millis(200);

/// Told of a page that has something to play when nothing here plays it.
static NO_PLAYER: Mutex<Option<Box<dyn Fn(WebViewId) + Send>>> = Mutex::new(None);
static FFMPEG: OnceLock<Option<PathBuf>> = OnceLock::new();

pub(crate) fn listen(tell: impl Fn(WebViewId) + Send + 'static) {
    *lock(&NO_PLAYER) = Some(Box::new(tell));
}

/// The pages' players, with `ffmpeg` playing. Without it pages are told the same of what is
/// played: the app hears that one needs it.
pub(crate) fn install(ffmpeg: Option<PathBuf>) {
    #[cfg(target_os = "linux")]
    if let Some(ffmpeg) = &ffmpeg {
        varco_gpu::gl::decode_with(ffmpeg.with_file_name("varco-video"));
    }
    varco_gpu::known::listen(script::set_card_decodes);
    let _ = FFMPEG.set(ffmpeg);
    // On a thread of its own: this one hears all the pages.
    apart::play_with(|new| {
        if let Err(e) = std::thread::Builder::new().name("page-player".into()).spawn(move || serve(new)) {
            tracing::warn!(target: "browser", "a player's thread: {e}");
        }
    });
}

/// FFmpeg, when it is there and runs.
fn running() -> Option<PathBuf> {
    static RUNS: AtomicBool = AtomicBool::new(false);
    let ffmpeg = FFMPEG.get()?.as_ref()?;
    if !RUNS.load(Ordering::Relaxed) {
        let tried = decode::command(ffmpeg).arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).status();
        tried.inspect_err(|e| tracing::warn!(target: "browser", "FFmpeg did not start: {e}")).ok()?;
        RUNS.store(true, Ordering::Relaxed);
    }
    Some(ffmpeg.clone())
}

/// A page's player, until the page has let go of it.
fn serve(new: NewPlayer) {
    let page = Arc::new(Page {
        news: new.news,
        pictures: new.pictures,
        plays: AtomicU64::new(0),
        screen: Mutex::default(),
    });
    let mut player = running().map(|ffmpeg| Player::new(ffmpeg, new.webview, page.clone()));
    if player.is_none() {
        if let (Some(webview), Some(tell)) = (new.webview, &*lock(&NO_PLAYER)) {
            tell(webview);
        }
        page.tell(PlayerEvent::Error("there is no FFmpeg to play it".into()));
    }
    while let Ok(order) = new.orders.recv() {
        match order {
            Order::Pixels(id, to) => drop(to.send(page.pixels(id))),
            Order::Stop => player = None,
            order => {
                if let Some(player) = &mut player {
                    player.hear(order);
                }
            }
        }
    }
}

/// The page a player plays for.
pub(crate) struct Page {
    news: GenericCallback<News>,
    pictures: bool,
    /// How many times the page had asked to play when the player last heard it.
    plays: AtomicU64,
    screen: Mutex<Screen>,
}

/// Where the pictures are up.
#[derive(Default)]
struct Screen {
    now: Option<Place>,
    /// The one before, which the page shows until it knows of this one.
    before: Option<Place>,
}

struct Place {
    shown: Shown,
    /// All its pictures are of this size, and on the card or not.
    of: ((u32, u32), bool),
}

impl Page {
    pub(crate) fn tell(&self, event: PlayerEvent) {
        let _ = self.news.send(News::Event(event));
    }

    /// The player begins, for the time the page says.
    pub(crate) fn plays(&self, times: u64) {
        self.plays.store(times, Ordering::Relaxed);
    }

    /// The player has paused by itself.
    pub(crate) fn paused(&self) {
        let _ = self.news.send(News::Paused(self.plays.load(Ordering::Relaxed)));
    }

    pub(crate) fn has_pictures(&self) -> bool {
        self.pictures
    }

    pub(crate) fn show(&self, picture: Picture, size: (u32, u32)) {
        if !self.pictures {
            return;
        }
        let of = (size, matches!(picture, Picture::Card(_)));
        let id = {
            let mut screen = lock(&self.screen);
            if screen.now.as_ref().is_none_or(|now| now.of != of) {
                let Some(shown) = Shown::new() else { return };
                screen.before = screen.now.replace(Place { shown, of });
            }
            let Some(now) = &screen.now else { return };
            now.shown.show(picture);
            now.shown.id()
        };
        let picture = apart::Picture { id, width: size.0 as i32, height: size.1 as i32, on_card: of.1 };
        let _ = self.news.send(News::Picture(picture));
    }

    fn pixels(&self, id: u64) -> Option<GenericSharedMemory> {
        let screen = lock(&self.screen);
        // Only its own.
        [&screen.now, &screen.before].into_iter().flatten().find(|place| place.shown.id() == id)?;
        drop(screen);
        varco_gpu::shown(id)?.bgra().map(GenericSharedMemory::from_arc_vec)
    }
}

pub(crate) enum Ask {
    /// The download began.
    Begin,
    /// More of the file is there.
    More,
    /// The how manieth time.
    Play(u64),
    Pause,
    Seek(f64),
    Rate(f64),
    /// What to play is in the page's `MediaSource`, not in a file.
    Source(Arc<Source>),
}

/// What the thread that hears the page and the player's share.
pub(crate) struct Shared {
    have: Mutex<u64>,
    whole: AtomicBool,
    /// What the speakers get.
    pub(crate) volume: Arc<Volume>,
}

struct Player {
    shared: Arc<Shared>,
    file: Option<File>,
    asks: Sender<Ask>,
    muted: bool,
    level: f64,
    /// The page's `MediaSource`, as it is told.
    source: Option<Arc<Source>>,
}

impl Player {
    fn new(ffmpeg: PathBuf, webview: Option<WebViewId>, page: Arc<Page>) -> Self {
        let shared = Arc::new(Shared {
            have: Mutex::new(0),
            whole: AtomicBool::new(false),
            volume: Volume::new(webview),
        });
        // A new file, that nobody else on this computer reads.
        let made = tempfile::Builder::new()
            .prefix(&format!("browser-media-{}-", std::process::id()))
            .tempfile()
            .and_then(|file| Ok(file.keep()?));
        let (file, path) = match made {
            Ok((file, path)) => (Some(file), path),
            Err(e) => {
                tracing::warn!(target: "browser", "media file: {e}");
                (None, PathBuf::new())
            }
        };
        let (asks, inbox) = mpsc::channel();
        let worker = Worker {
            ffmpeg,
            path,
            shared: shared.clone(),
            page,
            pictures: Pictures::default(),
            info: None,
            tried: 0,
            session: None,
            #[cfg(target_os = "linux")]
            on_card: None,
            #[cfg(target_os = "linux")]
            not_card: false,
            playing: false,
            position: 0.0,
            measured: false,
            had: 0,
            waiting: None,
            over: false,
        };
        if let Err(e) = std::thread::Builder::new().name("page-media".into()).spawn(move || worker.run(inbox)) {
            tracing::warn!(target: "browser", "media thread: {e}");
        }
        Player { shared, file, asks, muted: false, level: 1.0, source: None }
    }

    fn ask(&self, ask: Ask) {
        let _ = self.asks.send(ask);
    }

    fn hear(&mut self, order: Order) {
        match order {
            Order::Play(times) => self.ask(Ask::Play(times)),
            Order::Pause => self.ask(Ask::Pause),
            Order::Seek(at) => self.ask(Ask::Seek(if at.is_finite() { at.max(0.0) } else { 0.0 })),
            Order::SetMute(muted) => {
                self.muted = muted;
                self.set_gain();
            }
            Order::SetVolume(level) => {
                self.level = if level.is_finite() { level.clamp(0.0, 1.0) } else { 0.0 };
                self.set_gain();
            }
            Order::SetPlaybackRate(rate) if rate.is_finite() => self.ask(Ask::Rate(rate.clamp(0.0, 16.0))),
            Order::SetSeekable => self.ask(Ask::Begin),
            Order::PushData(data) => {
                let Some(file) = &mut self.file else { return };
                if let Err(e) = file.write_all(&data) {
                    tracing::warn!(target: "browser", "media file: {e}");
                    self.file = None;
                    return;
                }
                *lock(&self.shared.have) += data.len() as u64;
                self.ask(Ask::More);
            }
            Order::EndOfStream => {
                self.shared.whole.store(true, Ordering::Relaxed);
                self.ask(Ask::More);
            }
            Order::SetMediaSource if self.source.is_none() => {
                let source = Arc::new(Source::default());
                self.source = Some(source.clone());
                self.ask(Ask::Source(source));
            }
            Order::Change(change) => {
                if let Some(source) = &self.source {
                    source.apply(change);
                }
            }
            Order::SetPlaybackRate(_) | Order::SetMediaSource | Order::Pixels(..) | Order::Stop => {}
        }
    }

    fn set_gain(&self) {
        self.shared.volume.set(if self.muted { 0.0 } else { self.level as f32 });
    }
}

pub(crate) fn lock<T: ?Sized>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The memory of a video's pictures, BGRA, taken again once the page has let
/// go of one: at 1080p a new block each time costs the system more than the
/// whole conversion. One for all the decoders of a player.
#[derive(Clone, Default)]
pub(crate) struct Pictures(Arc<Mutex<Vec<Arc<Vec<u8>>>>>);

impl Pictures {
    /// The picture of `planes` ([`decode::Pixels::Planes`]). FFmpeg makes it
    /// too, but in ten times the time.
    pub(crate) fn bgra(
        &self,
        planes: &[u8],
        (width, height): (u32, u32),
        hd: bool,
    ) -> Result<Arc<Vec<u8>>, yuv::YuvError> {
        let (half, rows) = (width.div_ceil(2), height.div_ceil(2));
        let (y, colour) = planes.split_at((width * height) as usize);
        let (u, v) = colour.split_at((half * rows) as usize);
        let image = yuv::YuvPlanarImage {
            y_plane: y,
            y_stride: width,
            u_plane: u,
            u_stride: half,
            v_plane: v,
            v_stride: half,
            width,
            height,
        };
        let matrix = if hd { yuv::YuvStandardMatrix::Bt709 } else { yuv::YuvStandardMatrix::Bt601 };
        self.picture((width * height * 4) as usize, |bgra| {
            yuv::yuv420_to_bgra(&image, bgra, width * 4, yuv::YuvRange::Limited, matrix)
        })
    }

    /// A picture that is BGRA already.
    fn copy(&self, bgra: &[u8]) -> Option<Arc<Vec<u8>>> {
        self.picture(bgra.len(), |copy| Ok::<_, ()>(copy.copy_from_slice(bgra))).ok()
    }

    fn picture<E>(&self, size: usize, make: impl FnOnce(&mut [u8]) -> Result<(), E>) -> Result<Arc<Vec<u8>>, E> {
        let free = {
            let mut all = lock(&self.0);
            // Two free ones are enough: more were for a moment gone by.
            let mut free = 0;
            all.retain(|kept| {
                free += usize::from(Arc::strong_count(kept) == 1);
                kept.len() == size && (Arc::strong_count(kept) > 1 || free <= 2)
            });
            let at = all.iter_mut().position(|kept| Arc::get_mut(kept).is_some());
            at.map(|at| all.swap_remove(at))
        };
        let mut picture = free.unwrap_or_else(|| Arc::new(vec![0; size]));
        // Nobody else has it: it was free, or is new.
        if let Some(bgra) = Arc::get_mut(&mut picture) {
            make(bgra)?;
        }
        lock(&self.0).push(picture.clone());
        Ok(picture)
    }
}

#[cfg(target_os = "linux")]
struct OnCard {
    /// Set when it gives up.
    failed: Arc<AtomicBool>,
    /// The page has had one of its pictures.
    shown: bool,
}

/// The player's thread: it ends, and the file goes, with the player.
struct Worker {
    ffmpeg: PathBuf,
    path: PathBuf,
    shared: Arc<Shared>,
    page: Arc<Page>,
    pictures: Pictures,
    info: Option<Info>,
    /// What was there when FFmpeg last could not tell what the file is.
    tried: u64,
    /// The whole file was there when its length was read.
    measured: bool,
    session: Option<Session<Picture>>,
    /// The graphics card makes the pictures of the session.
    #[cfg(target_os = "linux")]
    on_card: Option<OnCard>,
    /// It did not manage this video: FFmpeg does.
    #[cfg(target_os = "linux")]
    not_card: bool,
    playing: bool,
    position: f64,
    /// What was there when FFmpeg last began to read.
    had: u64,
    /// The file ended before the video: what was there then.
    waiting: Option<u64>,
    /// The end was reached: a page that loops seeks back at once and goes on
    /// playing, else the player is paused a moment later.
    over: bool,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.session = None;
        // FFmpeg still has it open for a moment, which Windows minds.
        for _ in 0..20 {
            match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(100)),
                _ => break,
            }
        }
    }
}

impl Worker {
    /// Until the next picture is due, or something else is to be looked at. At 60 pictures a
    /// second a few milliseconds of delay put two of them in the same turn of the screen.
    fn until_next(&self) -> Duration {
        let next = self.session.as_ref().and_then(|session| session.next.as_ref());
        Duration::from_secs_f64(next.map_or(1.0, |next| next.at - self.now()).clamp(0.001, 0.008))
    }

    fn run(mut self, inbox: Receiver<Ask>) {
        let mut told = Instant::now();
        loop {
            let ask = if self.session.is_some() {
                match inbox.recv_timeout(self.until_next()) {
                    Ok(ask) => Some(ask),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else if self.over {
                match inbox.recv_timeout(Duration::from_millis(300)) {
                    Ok(ask) => Some(ask),
                    Err(RecvTimeoutError::Timeout) => {
                        self.over = false;
                        self.playing = false;
                        self.page.paused();
                        None
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match inbox.recv() {
                    Ok(ask) => Some(ask),
                    Err(_) => return,
                }
            };
            match ask {
                Some(Ask::Begin) => self.tell(PlayerEvent::NeedData),
                Some(Ask::More) => self.more(),
                Some(Ask::Play(times)) => {
                    self.page.plays(times);
                    if !self.playing || self.over {
                        self.playing = true;
                        self.over = false;
                        if self.info.is_some() {
                            self.start();
                            self.tell(PlayerEvent::StateChanged(PlaybackState::Playing));
                        }
                    }
                }
                Some(Ask::Pause) => {
                    if self.playing {
                        self.position = self.now();
                        self.playing = false;
                        self.over = false;
                        self.session = None;
                        self.waiting = None;
                        if self.info.is_some() {
                            self.tell(PlayerEvent::StateChanged(PlaybackState::Paused));
                        }
                    }
                }
                Some(Ask::Seek(at)) => {
                    self.position = at.min(self.duration());
                    self.waiting = None;
                    self.over = false;
                    if self.info.is_some() {
                        self.start();
                    }
                    self.tell(PlayerEvent::SeekDone(at));
                }
                Some(Ask::Source(source)) => {
                    return crate::mse::run(self.ffmpeg.clone(), source, self.shared.clone(), self.page.clone(), &inbox);
                }
                // A file plays at its own speed.
                Some(Ask::Rate(_)) | None => {}
            }
            self.show();
            if self.playing && self.session.is_some() && told.elapsed() >= POSITION_EVERY {
                told = Instant::now();
                self.tell(PlayerEvent::PositionChanged(self.now()));
            }
        }
    }

    fn tell(&self, event: PlayerEvent) {
        self.page.tell(event);
    }

    fn duration(&self) -> f64 {
        match self.info {
            Some(info) if info.duration > 0.0 => info.duration,
            _ => f64::MAX,
        }
    }

    fn now(&self) -> f64 {
        match &self.session {
            // The length of a file in fragments is only of what is there.
            Some(s) if self.playing && !self.shared.whole.load(Ordering::Relaxed) => s.now(),
            Some(s) if self.playing => s.now().min(self.duration()),
            _ => self.position,
        }
    }

    /// More of the file came, or all of it.
    fn more(&mut self) {
        let have = *lock(&self.shared.have);
        let whole = self.shared.whole.load(Ordering::Relaxed);
        if self.info.is_none() {
            // FFmpeg is asked again each time what is there has doubled.
            if !whole && have < (self.tried * 2).max(ENOUGH) {
                return;
            }
            self.tried = have;
            self.measured = whole;
            match decode::probe_with(&self.ffmpeg, &LIMITS, &self.path.to_string_lossy()) {
                Ok(info) => self.ready(info),
                Err(why) if whole => {
                    tracing::warn!(target: "browser", "media: {why}");
                    self.tell(PlayerEvent::Error(why));
                }
                // An MP4 whose index is at its end: the rest is waited for.
                Err(_) => {}
            }
            return;
        }
        if whole && !self.measured {
            self.measure();
        }
        if self.waiting.is_some_and(|had| whole || have >= had + MORE) {
            self.waiting = None;
            self.start();
        }
    }

    /// The length again, now that the whole file is there: before, FFmpeg
    /// counts only the fragments that have come.
    fn measure(&mut self) {
        self.measured = true;
        let (Some(info), Ok(now)) = (&mut self.info, decode::probe_with(&self.ffmpeg, &LIMITS, &self.path.to_string_lossy())) else {
            return;
        };
        if now.duration > 0.0 && now.duration != info.duration {
            info.duration = now.duration;
            self.tell(PlayerEvent::DurationChanged(Some(Duration::from_secs_f64(now.duration))));
        }
    }

    fn ready(&mut self, info: Info) {
        self.info = Some(info);
        let (width, height) = if info.width > 0 { info.decoded(WIDEST) } else { (0, 0) };
        self.tell(PlayerEvent::MetadataUpdated(Metadata {
            duration: (info.duration > 0.0).then(|| Duration::from_secs_f64(info.duration)),
            width,
            height,
            format: String::new(),
            is_seekable: info.duration > 0.0,
            video_tracks: if info.width > 0 { vec!["video".into()] } else { Vec::new() },
            audio_tracks: if info.audio { vec!["audio".into()] } else { Vec::new() },
            is_live: false,
            title: None,
        }));
        self.start();
        self.tell(PlayerEvent::StateChanged(if self.playing { PlaybackState::Playing } else { PlaybackState::Paused }));
    }

    /// Decoding from the position on: playing, or one picture while paused.
    fn start(&mut self) {
        self.session = None;
        let Some(info) = self.info else {
            return;
        };
        self.had = *lock(&self.shared.have);
        let source = self.path.to_string_lossy().into_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = sync_channel(if self.playing { 6 } else { 1 });
        if info.width > 0 && self.page.has_pictures() {
            if let Err(why) = self.pictures_from(self.position, &info, stop.clone(), tx) {
                self.tell(PlayerEvent::Error(why));
                return;
            }
        } else if !self.playing {
            return;
        }
        let mut played = None;
        if self.playing && info.audio {
            let volume = self.shared.volume.clone();
            match decode::spawn_audio_with(&self.ffmpeg, &LIMITS, &source, self.position, stop.clone(), move |s| volume.apply(s)) {
                Ok(sound) => played = Some(sound),
                // No speakers: the pictures go on the wall clock.
                Err(why) => tracing::warn!(target: "browser", "media sound: {why}"),
            }
        }
        self.session = Some(Session {
            stop,
            frames: rx,
            next: None,
            from: self.position,
            started: Instant::now(),
            played,
            ended: false,
        });
    }

    /// The pictures from `from` on: the graphics card's, or FFmpeg's.
    fn pictures_from(
        &mut self,
        from: f64,
        info: &Info,
        stop: Arc<AtomicBool>,
        tx: SyncSender<Frame<Picture>>,
    ) -> Result<(), String> {
        let source = self.path.to_string_lossy();
        #[cfg(target_os = "linux")]
        {
            self.on_card = None;
            if !info.alpha
                && !self.not_card
                && let Some((codec, bits)) = info.coded
                && let Some(decoder) = card::decoder(codec, bits, (info.width, info.height))
            {
                let failed = Arc::new(AtomicBool::new(false));
                match card::spawn(decoder, &source, from, stop.clone(), failed.clone(), tx.clone(), Picture::Card) {
                    Ok(()) => {
                        self.on_card = Some(OnCard { failed, shown: false });
                        return Ok(());
                    }
                    Err(why) => tracing::warn!(target: "browser", "video on the card: {why}"),
                }
            }
        }
        let size = info.decoded(WIDEST);
        let pixels = if info.alpha {
            Pixels::Transparent(info.alpha_decoder)
        } else {
            Pixels::Planes { hd: info.is_hd(), no_matrix: info.no_matrix, no_range: info.no_range }
        };
        let pictures = self.pictures.clone();
        let make = move |bytes: &mut Vec<u8>| {
            match pixels {
                Pixels::Bgra | Pixels::Transparent(_) => pictures.copy(bytes),
                Pixels::Planes { hd, .. } => pictures.bgra(bytes, size, hd).ok(),
            }
            .map(Picture::Memory)
        };
        decode::spawn_video_with(&self.ffmpeg, &LIMITS, &source, from, size, pixels, stop, tx, make)
    }

    /// The card gave up: FFmpeg goes on from here, under the same sound and clock. Before the
    /// first picture, everything starts again: the video must not begin without its beginning.
    #[cfg(target_os = "linux")]
    fn leave_card(&mut self, info: &Info, shown: bool) {
        self.not_card = true;
        let from = self.now();
        let stop = self.session.as_ref().map(|session| session.stop.clone());
        let (true, Some(stop)) = (shown, stop) else {
            return self.start();
        };
        let (tx, rx) = sync_channel(if self.playing { 6 } else { 1 });
        if let Err(why) = self.pictures_from(from, info, stop, tx) {
            self.session = None;
            self.tell(PlayerEvent::Error(why));
        } else if let Some(session) = &mut self.session {
            session.frames = rx;
            session.ended = false;
        }
    }

    /// Give the page the picture that is due, and see whether it is over.
    fn show(&mut self) {
        let Some(info) = self.info else {
            return;
        };
        let now = self.now();
        let Some(session) = &mut self.session else {
            return;
        };
        let mut due = None;
        loop {
            if session.next.is_none() {
                match session.frames.try_recv() {
                    Ok(frame) => session.next = Some(frame),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        session.ended = true;
                        break;
                    }
                }
            }
            if self.playing && session.next.as_ref().is_some_and(|f| f.at > now) {
                break;
            }
            due = session.next.take();
            if !self.playing {
                break;
            }
        }
        #[cfg(target_os = "linux")]
        if session.ended
            && session.next.is_none()
            && due.is_none()
            && let Some(card) = self.on_card.take_if(|card| card.failed.load(Ordering::Relaxed))
        {
            return self.leave_card(&info, card.shown);
        }
        let silent = session.played.as_ref().is_none_or(|s| s.drained.load(Ordering::Relaxed));
        let over = session.ended && session.next.is_none() && silent;
        #[cfg(target_os = "linux")]
        let over = over && self.on_card.as_ref().is_none_or(|card| !card.failed.load(Ordering::Relaxed));
        // The last picture stays up for its own time.
        let last = session.from.max(now);
        if let Some(frame) = due {
            // The card's are as large as the video.
            let size = match &frame.image {
                Picture::Memory(_) => info.decoded(WIDEST),
                Picture::Card(frame) => frame.size(),
            };
            self.page.show(frame.image, size);
            #[cfg(target_os = "linux")]
            if let Some(card) = &mut self.on_card {
                card.shown = true;
            }
            if !self.playing {
                self.session = None;
                return;
            }
        }
        if !over {
            return;
        }
        self.session = None;
        if !self.playing {
            return;
        }
        self.position = last;
        let whole = self.shared.whole.load(Ordering::Relaxed);
        let have = *lock(&self.shared.have);
        if last + 1.0 / FPS < self.duration() - 0.5 && have > self.had {
            // FFmpeg stopped where the file ended then; there is more of it.
            self.start();
            return;
        }
        if !whole {
            self.waiting = Some(have);
            self.tell(PlayerEvent::StateChanged(PlaybackState::Buffering));
            return;
        }
        self.over = true;
        if info.duration > 0.0 {
            self.position = info.duration;
        }
        self.tell(PlayerEvent::PositionChanged(self.position));
        self.tell(PlayerEvent::EndOfStream);
    }
}

/// Files a crash left behind, from an earlier run of the app.
pub(crate) fn sweep() {
    for entry in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > Duration::from_secs(24 * 3600)));
        if old && entry.file_name().to_string_lossy().starts_with("browser-media-") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is let go of is used again.
    #[test]
    fn pictures_come_back() {
        let pictures = Pictures::default();
        let first = pictures.copy(&[1; 8]).unwrap();
        let kept = pictures.copy(&[1; 8]).unwrap();
        let gone = Arc::as_ptr(&first);
        drop(first);
        let next = pictures.copy(&[2; 8]).unwrap();
        assert_eq!((Arc::as_ptr(&next), next[0], kept[0]), (gone, 2, 1));
    }
}
