//! `<video>` and `<audio>` in pages, on the page's side: Servo asks its media backend for a player,
//! and this one's plays in the app's process ([`crate::media`]). A page's own process has no files,
//! no speakers and no programs to start: it says what to play, hears what comes of it, and has of
//! each picture a number. Everything else Servo asks of a media backend (cameras, WebRTC, WebAudio)
//! stays its dummy's.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use servo_base::generic_channel::{self, GenericCallback, GenericSender};
use servo_malloc_size_of::{MallocSizeOf, MallocSizeOfOps};
use servo_media::audio::context::{AudioContext, AudioContextOptions};
use servo_media::audio::sink::AudioSinkError;
use servo_media::player::apart::{News, Order, Picture};
use servo_media::player::audio::AudioRenderer;
use servo_media::player::context::PlayerGLContext;
use servo_media::player::video::{Buffer, Far, VideoFrame, VideoFrameData, VideoFrameRenderer};
use servo_media::player::{Player, PlayerError, PlayerEvent, StreamType};
use servo_media::streams::capture::MediaTrackConstraintSet;
use servo_media::streams::device_monitor::MediaDeviceMonitor;
use servo_media::streams::registry::MediaStreamId;
use servo_media::streams::{MediaOutput, MediaSocket, MediaStreamType};
use servo_media::webrtc::{WebRtcController, WebRtcSignaller};
use servo_media::{Backend, ClientContextId, MediaInstance, MediaInstanceError, ServoMedia, SupportsMediaType};
use servo_media_dummy::DummyBackend;

use crate::media::lock;

type Events = GenericCallback<PlayerEvent>;
type Renderer = Mutex<dyn VideoFrameRenderer>;

/// Servo's media in a process with pages. Before the first of them: it keeps the first backend it
/// is given.
pub(crate) fn install() {
    ServoMedia::init_with_backend(|| Box::new(Distant));
    // `init_with_backend` sets it on a thread of its own: this waits for it.
    let _ = ServoMedia::get();
    media_source::set_played();
}

struct Distant;

impl Backend for Distant {
    fn create_player(
        &self,
        _: &ClientContextId,
        _: StreamType,
        events: Events,
        video: Option<Arc<Renderer>>,
        _: Option<Arc<Mutex<dyn AudioRenderer>>>,
        _: Box<dyn PlayerGLContext>,
    ) -> Arc<Mutex<dyn Player>> {
        Arc::new(Mutex::new(DistantPlayer::new(events, video)))
    }

    fn can_play_type(&self, media_type: &str) -> SupportsMediaType {
        playable(media_type)
    }

    fn create_audiostream(&self) -> MediaStreamId {
        DummyBackend.create_audiostream()
    }
    fn create_videostream(&self) -> MediaStreamId {
        DummyBackend.create_videostream()
    }
    fn create_stream_output(&self) -> Box<dyn MediaOutput> {
        DummyBackend.create_stream_output()
    }
    fn create_stream_and_socket(&self, ty: MediaStreamType) -> (Box<dyn MediaSocket>, MediaStreamId) {
        DummyBackend.create_stream_and_socket(ty)
    }
    fn create_audioinput_stream(&self, set: MediaTrackConstraintSet) -> Option<MediaStreamId> {
        DummyBackend.create_audioinput_stream(set)
    }
    fn create_videoinput_stream(&self, set: MediaTrackConstraintSet) -> Option<MediaStreamId> {
        DummyBackend.create_videoinput_stream(set)
    }
    fn create_audio_context(
        &self,
        id: &ClientContextId,
        options: AudioContextOptions,
    ) -> Result<Arc<Mutex<AudioContext>>, AudioSinkError> {
        DummyBackend.create_audio_context(id, options)
    }
    fn create_webrtc(&self, signaller: Box<dyn WebRtcSignaller>) -> WebRtcController {
        DummyBackend.create_webrtc(signaller)
    }
    fn get_device_monitor(&self) -> Box<dyn MediaDeviceMonitor> {
        DummyBackend.get_device_monitor()
    }
}

/// `video/mp4; codecs="avc1.4d002a"` → whether FFmpeg plays it. Playlists
/// (HLS, DASH) are not files: no.
fn playable(media_type: &str) -> SupportsMediaType {
    let (kind, rest) = media_type.split_once(';').unwrap_or((media_type, ""));
    let known = matches!(
        kind.trim().to_ascii_lowercase().as_str(),
        "video/mp4" | "video/webm" | "video/ogg" | "video/quicktime" | "video/x-m4v" | "video/x-matroska"
            | "audio/mpeg" | "audio/mp3" | "audio/mp4" | "audio/x-m4a" | "audio/aac" | "audio/ogg" | "audio/webm"
            | "audio/wav" | "audio/wave" | "audio/x-wav" | "audio/flac" | "audio/x-flac" | "application/ogg"
    );
    match (known, rest.contains("codecs")) {
        (false, _) => SupportsMediaType::No,
        (true, false) => SupportsMediaType::Maybe,
        (true, true) => SupportsMediaType::Probably,
    }
}

/// What it is known that the player does, without asking it.
struct Known {
    paused: AtomicBool,
    /// How many times it was told to play.
    plays: AtomicU64,
    /// It has the whole file.
    whole: AtomicBool,
    duration: Mutex<f64>,
}

type Orders = GenericSender<Order>;

struct DistantPlayer {
    id: usize,
    /// The player's end of it closes when this and the pictures are gone.
    orders: Arc<Orders>,
    known: Arc<Known>,
    muted: AtomicBool,
    volume: Mutex<f64>,
    rate: Mutex<f64>,
}

impl DistantPlayer {
    fn new(events: Events, video: Option<Arc<Renderer>>) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let known = Arc::new(Known {
            paused: AtomicBool::new(true),
            plays: AtomicU64::new(0),
            whole: AtomicBool::new(false),
            duration: Mutex::new(0.0),
        });
        let (orders, receiver) = generic_channel::channel().expect("a channel to the player");
        let orders = Arc::new(orders);
        let page = Page {
            events,
            // (The element has it. It holds the pictures, and they the orders: this must not hold it.)
            video: video.as_ref().map(Arc::downgrade),
            orders: Arc::downgrade(&orders),
            known: known.clone(),
        };
        let news = GenericCallback::new(move |news| {
            if let Ok(news) = news {
                page.hear(news);
            }
        });
        script::new_player(video.is_some(), news.expect("a channel from the player"), receiver);
        DistantPlayer {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            orders,
            known,
            muted: AtomicBool::new(false),
            volume: Mutex::new(1.0),
            rate: Mutex::new(1.0),
        }
    }

    fn order(&self, order: Order) -> Result<(), PlayerError> {
        self.orders.send(order).map_err(|_| PlayerError::Backend("the player is gone".into()))
    }
}

impl Drop for DistantPlayer {
    fn drop(&mut self) {
        let _ = self.orders.send(Order::Stop);
    }
}

/// Where the player's news go.
struct Page {
    events: Events,
    video: Option<Weak<Renderer>>,
    orders: Weak<Orders>,
    known: Arc<Known>,
}

impl Page {
    fn hear(&self, news: News) {
        match news {
            News::Event(event) => {
                match &event {
                    PlayerEvent::MetadataUpdated(is) => self.lasts(is.duration.map_or(0.0, |d| d.as_secs_f64())),
                    PlayerEvent::DurationChanged(Some(duration)) => self.lasts(duration.as_secs_f64()),
                    _ => {}
                }
                let _ = self.events.send(event);
            }
            News::Picture(picture) => {
                let (Some(video), Some(orders)) = (self.video.as_ref().and_then(Weak::upgrade), self.orders.upgrade()) else {
                    return;
                };
                let (width, height) = (picture.width, picture.height);
                if let Some(frame) = VideoFrame::new(width, height, Arc::new(FarPicture { picture, orders })) {
                    lock(&video).render(frame);
                    let _ = self.events.send(PlayerEvent::VideoFrameUpdated);
                }
            }
            // Unless it was told to play again meanwhile.
            News::Paused(plays) => {
                if plays == self.known.plays.load(Ordering::SeqCst) {
                    self.known.paused.store(true, Ordering::SeqCst);
                }
            }
        }
    }

    fn lasts(&self, seconds: f64) {
        *lock(&self.known.duration) = seconds;
    }
}

/// A picture that is with the player.
#[derive(Clone)]
struct FarPicture {
    picture: Picture,
    orders: Arc<Orders>,
}

impl Far for FarPicture {
    fn id(&self) -> u64 {
        self.picture.id
    }

    fn is_on_card(&self) -> bool {
        self.picture.on_card
    }

    fn pixels(&self) -> Option<Arc<Vec<u8>>> {
        let (to, answer) = generic_channel::channel()?;
        self.orders.send(Order::Pixels(self.picture.id, to)).ok()?;
        Some(answer.recv().ok()??.into_arc_vec())
    }
}

impl MallocSizeOf for FarPicture {
    fn size_of(&self, _: &mut MallocSizeOfOps) -> usize {
        0
    }
}

impl Buffer for FarPicture {
    fn to_vec(&self) -> Option<VideoFrameData> {
        Some(VideoFrameData::Far(Arc::new(self.clone())))
    }
}

/// Servo's memory reports: the page's part is small.
impl MallocSizeOf for DistantPlayer {
    fn size_of(&self, _: &mut MallocSizeOfOps) -> usize {
        0
    }
}

impl MediaInstance for DistantPlayer {
    fn get_id(&self) -> usize {
        self.id
    }
    fn mute(&self, val: bool) -> Result<(), MediaInstanceError> {
        self.set_mute(val).map_err(|_| MediaInstanceError)
    }
    fn suspend(&self) -> Result<(), MediaInstanceError> {
        self.pause().map_err(|_| MediaInstanceError)
    }
    fn resume(&self) -> Result<(), MediaInstanceError> {
        self.play().map_err(|_| MediaInstanceError)
    }
}

impl Player for DistantPlayer {
    fn play(&self) -> Result<(), PlayerError> {
        let plays = self.known.plays.fetch_add(1, Ordering::SeqCst) + 1;
        self.known.paused.store(false, Ordering::SeqCst);
        self.order(Order::Play(plays))
    }
    fn pause(&self) -> Result<(), PlayerError> {
        self.known.paused.store(true, Ordering::SeqCst);
        self.order(Order::Pause)
    }
    fn paused(&self) -> bool {
        self.known.paused.load(Ordering::SeqCst)
    }
    fn can_resume(&self) -> bool {
        true
    }
    fn stop(&self) -> Result<(), PlayerError> {
        self.pause()
    }
    fn seek(&self, time: f64) -> Result<(), PlayerError> {
        self.order(Order::Seek(time))
    }
    fn seekable(&self) -> Vec<Range<f64>> {
        let duration = *lock(&self.known.duration);
        if duration > 0.0 { vec![0.0..duration] } else { Vec::new() }
    }
    fn set_mute(&self, muted: bool) -> Result<(), PlayerError> {
        self.muted.store(muted, Ordering::Relaxed);
        self.order(Order::SetMute(muted))
    }
    fn muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }
    fn set_volume(&self, volume: f64) -> Result<(), PlayerError> {
        *lock(&self.volume) = volume;
        self.order(Order::SetVolume(volume))
    }
    fn volume(&self) -> f64 {
        *lock(&self.volume)
    }
    fn set_input_size(&self, _: u64) -> Result<(), PlayerError> {
        Ok(())
    }
    fn set_seekable(&self, _: bool) -> Result<(), PlayerError> {
        self.order(Order::SetSeekable)
    }
    fn set_download_buffering_enabled(&self, _: bool) -> Result<(), PlayerError> {
        Ok(())
    }
    fn set_playback_rate(&self, rate: f64) -> Result<(), PlayerError> {
        *lock(&self.rate) = rate;
        self.order(Order::SetPlaybackRate(rate))
    }
    fn playback_rate(&self) -> f64 {
        *lock(&self.rate)
    }
    fn push_data(&self, data: Vec<u8>) -> Result<(), PlayerError> {
        self.order(Order::PushData(data))
    }
    fn end_of_stream(&self) -> Result<(), PlayerError> {
        self.known.whole.store(true, Ordering::Relaxed);
        self.order(Order::EndOfStream)
    }
    fn buffered(&self) -> Vec<Range<f64>> {
        if self.known.whole.load(Ordering::Relaxed) { self.seekable() } else { Vec::new() }
    }
    fn set_stream(&self, _: &MediaStreamId, _: bool) -> Result<(), PlayerError> {
        Err(PlayerError::SetStreamFailed)
    }
    fn set_media_source(&self, source: Arc<media_source::Source>) -> Result<(), PlayerError> {
        self.order(Order::SetMediaSource)?;
        let orders = Arc::downgrade(&self.orders);
        source.mirror(move |change| {
            if let Some(orders) = orders.upgrade() {
                let _ = orders.send(Order::Change(change));
            }
        });
        Ok(())
    }
    fn render_use_gl(&self) -> bool {
        false
    }
    fn set_audio_track(&self, _: i32, _: bool) -> Result<(), PlayerError> {
        Ok(())
    }
    fn set_video_track(&self, _: i32, _: bool) -> Result<(), PlayerError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_play_and_playlists_do_not() {
        assert_eq!(playable("video/mp4"), SupportsMediaType::Maybe);
        assert_eq!(playable("video/webm; codecs=\"vp9\""), SupportsMediaType::Probably);
        assert_eq!(playable("Audio/MPEG"), SupportsMediaType::Maybe);
        assert_eq!(playable("application/vnd.apple.mpegurl"), SupportsMediaType::No);
        assert_eq!(playable("text/html"), SupportsMediaType::No);
    }
}
