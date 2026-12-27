//! What a page's `MediaSource` holds: the segments it appends
//! ([`mp4`], [`webm`]) split into coded frames, kept by time ([`track`]) in
//! the source's buffers ([`source`]), and written out again for a decoder
//! ([`mkv`]). Servo's DOM side (vendor/servo-script, `mediasource.rs`) fills
//! it, the player (crates/engine, `mse.rs`) empties it.
//!
//! <https://w3c.github.io/media-source/>. No decoding and no I/O here, and
//! nothing in it trusts the bytes: they come from any page.

mod change;
pub mod kind;
pub mod mkv;
pub mod mp4;
pub mod source;
pub mod track;
pub mod webm;

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub use change::Change;
pub use source::Source;

/// Microseconds.
pub type Micros = i64;

pub const SECOND: Micros = 1_000_000;

/// Seconds with nothing in them that playback goes over: streams that start a
/// moment after 0, or whose segments do not quite touch.
pub const GAP: f64 = 0.25;

static PLAYED: AtomicBool = AtomicBool::new(false);

/// The app has a player for a [`Source`]: pages may know of `MediaSource`.
pub fn set_played() {
    PLAYED.store(true, Ordering::Relaxed);
}

pub fn is_played() -> bool {
    PLAYED.load(Ordering::Relaxed)
}

pub fn micros(seconds: f64) -> Micros {
    if seconds.is_nan() {
        return 0;
    }
    (seconds * SECOND as f64).round().clamp(-9e17, 9e17) as Micros
}

pub fn seconds(micros: Micros) -> f64 {
    micros as f64 / SECOND as f64
}

/// `value` of `scale` per second, in microseconds.
fn rescale(value: i64, scale: u64) -> Micros {
    if scale == 0 {
        return 0;
    }
    let exact = value as i128 * SECOND as i128 / scale as i128;
    exact.clamp(-900_000_000_000_000_000, 900_000_000_000_000_000) as Micros
}

/// A part of what the page appended, shared and not copied.
#[derive(Clone)]
pub struct Data {
    bytes: Arc<Vec<u8>>,
    range: Range<usize>,
}

impl Data {
    pub fn new(bytes: Vec<u8>) -> Self {
        let range = 0..bytes.len();
        Data { bytes: Arc::new(bytes), range }
    }

    /// How long it is, also when only that is left of it.
    pub fn size(&self) -> usize {
        self.range.len()
    }

    /// Lets the bytes go and remembers how many they were.
    fn hollow(&mut self) {
        self.bytes = Arc::default();
    }

    /// Clamped to what is there.
    fn slice(&self, range: Range<usize>) -> Self {
        let end = (self.range.start + range.end).min(self.range.end);
        let start = (self.range.start + range.start).min(end);
        Data { bytes: self.bytes.clone(), range: start..end }
    }
}

impl std::ops::Deref for Data {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.bytes.get(self.range.clone()).unwrap_or(&[])
    }
}

impl std::fmt::Debug for Data {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes", self.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    Vp8,
    Vp9,
    Av1,
    Aac,
    Mp3,
    Opus,
    Vorbis,
    Flac,
}

impl Codec {
    pub fn is_video(self) -> bool {
        matches!(self, Codec::H264 | Codec::Vp8 | Codec::Vp9 | Codec::Av1)
    }

    /// FFmpeg's.
    pub fn name(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::Vp8 => "vp8",
            Codec::Vp9 => "vp9",
            Codec::Av1 => "av1",
            Codec::Aac => "aac",
            Codec::Mp3 => "mp3",
            Codec::Opus => "opus",
            Codec::Vorbis => "vorbis",
            Codec::Flac => "flac",
        }
    }
}

/// How a track's frames are to be decoded. A new one (another quality) needs
/// a new decoder.
#[derive(Debug, PartialEq)]
pub struct Config {
    pub codec: Codec,
    /// The codec's own header, as Matroska's CodecPrivate.
    pub private: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub channels: u32,
    pub sample_rate: u32,
}

impl Config {
    /// Of a picture's colours, when the header says it: 8 in most.
    pub fn bits(&self) -> u32 {
        // av1C: the third byte's `high_bitdepth`.
        let high = self.codec == Codec::Av1 && self.private.get(2).is_some_and(|b| b & 0x40 != 0);
        if high { 10 } else { 8 }
    }

    /// Big enough that colours which do not say their matrix are taken for
    /// BT.709's, as every browser does, and not for BT.601's.
    pub fn is_hd(&self) -> bool {
        self.height >= 720
    }
}

/// A track an initialization segment names.
#[derive(Clone, Debug)]
pub struct Track {
    pub id: u64,
    pub config: Arc<Config>,
}

/// An initialization segment.
#[derive(Clone, Debug)]
pub struct Init {
    pub duration: Option<Micros>,
    pub tracks: Vec<Track>,
}

/// A coded frame as the segment gives it.
#[derive(Clone, Debug)]
pub struct Sample {
    pub track: u64,
    pub pts: Micros,
    pub dts: Micros,
    pub duration: Micros,
    pub key: bool,
    pub data: Data,
}

#[derive(Debug)]
pub enum Piece {
    Init(Init),
    /// A media segment begins.
    Segment,
    Sample(Sample),
}

/// The bytes make no sense, or are of a kind that is not played: why.
#[derive(Debug, PartialEq)]
pub struct Bad(pub String);

impl Bad {
    fn new(why: impl Into<String>) -> Self {
        Bad(why.into())
    }
}

/// Splits what is appended, in pieces of any size, into [`Piece`]s.
pub trait Parser: Send {
    fn push(&mut self, bytes: Vec<u8>, out: &mut Vec<Piece>) -> Result<(), Bad>;
    /// Forget a segment left halfway; the initialization stays.
    fn reset(&mut self);
}

/// What was appended and not read yet, with its place in the whole stream.
#[derive(Default)]
struct Input {
    data: Option<Data>,
    /// The place of `data`'s first byte.
    at: u64,
    /// Up to here the stream is of no interest.
    skip_to: u64,
}

impl Input {
    fn push(&mut self, bytes: Vec<u8>) {
        let all = match self.data.take() {
            Some(rest) if !rest.is_empty() => {
                let mut all = Vec::with_capacity(rest.len() + bytes.len());
                all.extend_from_slice(&rest);
                all.extend_from_slice(&bytes);
                all
            }
            _ => bytes,
        };
        self.data = Some(Data::new(all));
    }

    /// What is there, past anything to skip.
    fn rest(&mut self) -> &[u8] {
        if self.skip_to > self.at {
            let n = (self.skip_to - self.at).min(self.data.as_ref().map_or(0, |d| d.len()) as u64);
            self.take(n as usize);
        }
        if self.skip_to > self.at { &[] } else { self.data.as_deref().unwrap_or(&[]) }
    }

    fn take(&mut self, n: usize) -> Data {
        let Some(data) = &mut self.data else {
            return Data::new(Vec::new());
        };
        let n = n.min(data.len());
        let taken = data.slice(0..n);
        *data = data.slice(n..data.len());
        self.at += n as u64;
        taken
    }
}

/// Big-endian numbers off the front of a slice; `None` past its end.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }
    fn uint(&mut self, n: usize) -> Option<u64> {
        Some(self.bytes(n)?.iter().fold(0, |v, b| v << 8 | *b as u64))
    }
    fn u8(&mut self) -> Option<u8> {
        self.uint(1).map(|v| v as u8)
    }
    fn u16(&mut self) -> Option<u16> {
        self.uint(2).map(|v| v as u16)
    }
    fn u32(&mut self) -> Option<u32> {
        self.uint(4).map(|v| v as u32)
    }
    fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }
    fn u64(&mut self) -> Option<u64> {
        self.uint(8)
    }
}
