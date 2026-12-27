//! The `MediaSource` itself: its buffers, filled by the page's thread and
//! read by the player's.

use std::ops::Range;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::change::{Change, Mirror};
use crate::kind::Kind;
use crate::track::{Buffer, Cursor, Frame, Next};
use crate::{Bad, Config, Init, Micros, Parser, Piece, SECOND, Sample, micros, seconds};

/// What a buffer may hold before the page is told it is full (or the player's
/// past is dropped): some minutes of picture, more of sound.
const VIDEO_ROOM: usize = 150 * 1024 * 1024;
const AUDIO_ROOM: usize = 16 * 1024 * 1024;

const FOREVER: Micros = Micros::MAX / 4;

struct TrackState {
    id: u64,
    config: Arc<Config>,
    frames: Buffer,
    last_dts: Option<Micros>,
    last_duration: Micros,
    highest_end: Option<Micros>,
    needs_key: bool,
}

struct SourceBuffer {
    id: u64,
    kind: Kind,
    parser: Box<dyn Parser>,
    tracks: Vec<TrackState>,
    sequence: bool,
    offset: Micros,
    window: Range<Micros>,
    group_start: Option<Micros>,
    group_end: Micros,
}

#[derive(Default)]
struct Inner {
    buffers: Vec<SourceBuffer>,
    last_id: u64,
    duration: Option<f64>,
    ended: bool,
    closed: bool,
    /// Goes up at every change.
    version: u64,
}

#[derive(Default)]
pub struct Source {
    inner: Mutex<Inner>,
    changed: Condvar,
    /// Locked before `inner`: the changes go in the order they are made.
    mirror: Mutex<Mirror>,
}

/// A track of a buffer, for the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackRef {
    buffer: u64,
    track: usize,
}

/// What the source plays.
#[derive(Clone, Debug, Default)]
pub struct Playing {
    pub video: Option<(TrackRef, Arc<Config>)>,
    pub audio: Option<(TrackRef, Arc<Config>)>,
}

/// What an append gave.
#[derive(Debug, Default)]
pub struct Appended {
    /// The buffer's first initialization segment was in it.
    pub first: bool,
    /// Any initialization segment's duration.
    pub duration: Option<Option<f64>>,
}

/// Both lists in order: where they overlap.
fn intersect(a: &[Range<Micros>], b: &[Range<Micros>]) -> Vec<Range<Micros>> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        let both = x.start.max(y.start)..x.end.min(y.end);
        if both.start < both.end {
            out.push(both);
        }
        if x.end < y.end { i += 1 } else { j += 1 }
    }
    out
}

/// Where all the lists overlap; at the end of the stream the shorter ones
/// count as long as the longest.
fn common(mut lists: Vec<Vec<Range<Micros>>>, ended: bool) -> Vec<Range<Micros>> {
    if ended {
        let end = lists.iter().filter_map(|l| l.last()).map(|r| r.end).max().unwrap_or(0);
        for last in lists.iter_mut().filter_map(|l| l.last_mut()) {
            last.end = end;
        }
    }
    let mut lists = lists.into_iter();
    let first = lists.next().unwrap_or_default();
    lists.fold(first, |a, b| intersect(&a, &b))
}

impl SourceBuffer {
    fn ranges(&self, ended: bool) -> Vec<Range<Micros>> {
        common(self.tracks.iter().map(|t| t.frames.ranges()).collect(), ended)
    }

    fn init(&mut self, init: &Init, said: &mut Appended) -> Result<(), Bad> {
        let count = |video: bool, kinds: &mut dyn Iterator<Item = bool>| kinds.filter(|v| *v == video).count();
        if self.tracks.is_empty() {
            said.first = true;
            for t in &init.tracks {
                self.tracks.push(TrackState {
                    id: t.id,
                    config: t.config.clone(),
                    frames: Buffer::default(),
                    last_dts: None,
                    last_duration: 0,
                    highest_end: None,
                    needs_key: true,
                });
            }
        } else {
            for video in [true, false] {
                let old = count(video, &mut self.tracks.iter().map(|t| t.config.codec.is_video()));
                let new = count(video, &mut init.tracks.iter().map(|t| t.config.codec.is_video()));
                if old != new {
                    return Err(Bad("the tracks are not the first segment's".into()));
                }
            }
            // The same track by its id, or the one of its kind.
            let mut left: Vec<_> = init.tracks.iter().collect();
            for t in &mut self.tracks {
                let video = t.config.codec.is_video();
                let of_kind = |n: &&crate::Track| n.config.codec.is_video() == video;
                let at = left
                    .iter()
                    .position(|n| of_kind(n) && n.id == t.id)
                    .or_else(|| left.iter().position(|n| of_kind(n)));
                if let Some(at) = at {
                    let new = left.swap_remove(at);
                    t.id = new.id;
                    if *t.config != *new.config {
                        t.config = new.config.clone();
                    }
                }
                t.needs_key = true;
                t.frames.close();
            }
        }
        said.duration = Some(init.duration.map(seconds));
        Ok(())
    }

    fn break_groups(&mut self) {
        for t in &mut self.tracks {
            t.last_dts = None;
            t.last_duration = 0;
            t.highest_end = None;
            t.needs_key = true;
            t.frames.close();
        }
    }

    /// <https://w3c.github.io/media-source/#sourcebuffer-coded-frame-processing>
    fn sample(&mut self, sample: Sample) {
        let Some(k) = self.tracks.iter().position(|t| t.id == sample.track) else {
            return;
        };
        let duration = sample.duration.max(1);
        let (mut pts, mut dts);
        loop {
            if self.sequence && let Some(start) = self.group_start.take() {
                self.offset = start - sample.pts;
                self.group_end = start;
                self.break_groups();
            }
            (pts, dts) = (sample.pts.saturating_add(self.offset), sample.dts.saturating_add(self.offset));
            let t = &self.tracks[k];
            let Some(last) = t.last_dts else {
                break;
            };
            if dts >= last && dts - last <= (t.last_duration * 2).max(SECOND / 10) {
                break;
            }
            if self.sequence {
                self.group_start = Some(self.group_end);
            } else {
                self.group_end = pts;
            }
            self.break_groups();
        }
        let t = &mut self.tracks[k];
        let end = pts.saturating_add(duration);
        if pts < self.window.start || end > self.window.end {
            t.needs_key = true;
            t.frames.close();
            return;
        }
        if t.needs_key {
            if !sample.key {
                return;
            }
            t.needs_key = false;
            t.frames.close();
        }
        // What was there at that time goes.
        match t.highest_end {
            None => t.frames.remove(pts..end),
            Some(h) if h <= pts => t.frames.remove(h..end),
            _ => {}
        }
        let frame = Frame { pts, duration, key: sample.key, data: sample.data, config: t.config.clone() };
        if !t.frames.push(frame) {
            t.needs_key = true;
            return;
        }
        t.last_dts = Some(dts);
        t.last_duration = duration;
        t.highest_end = Some(t.highest_end.map_or(end, |h| h.max(end)));
        self.group_end = self.group_end.max(end);
    }

    fn room(&self) -> usize {
        if self.tracks.iter().any(|t| t.config.codec.is_video()) { VIDEO_ROOM } else { AUDIO_ROOM }
    }
}

impl Source {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn with<T>(&self, buffer: u64, f: impl FnOnce(&mut SourceBuffer) -> T) -> Option<T> {
        self.lock().buffers.iter_mut().find(|b| b.id == buffer).map(f)
    }

    fn touch(&self, mut inner: MutexGuard<'_, Inner>) {
        inner.version += 1;
        drop(inner);
        self.changed.notify_all();
    }

    pub(crate) fn with_mirror(mirror: Mirror) -> Self {
        Source { mirror: Mutex::new(mirror), ..Default::default() }
    }

    pub(crate) fn with_mirror_of(&self, f: impl FnOnce(&mut Mirror)) {
        f(&mut self.mirror.lock().unwrap_or_else(|e| e.into_inner()));
    }

    /// The other source hears of it too.
    #[must_use]
    fn tell(&self, change: impl FnOnce() -> Change) -> MutexGuard<'_, Mirror> {
        let mut mirror = self.mirror.lock().unwrap_or_else(|e| e.into_inner());
        mirror.hear(change);
        mirror
    }

    // The page's side.

    pub fn add(&self, kind: Kind) -> u64 {
        let _told = self.tell(|| Change::Add(kind));
        let mut inner = self.lock();
        inner.last_id += 1;
        let id = inner.last_id;
        inner.buffers.push(SourceBuffer {
            id,
            kind,
            parser: kind.parser(),
            tracks: Vec::new(),
            sequence: false,
            offset: 0,
            window: 0..FOREVER,
            group_start: None,
            group_end: 0,
        });
        id
    }

    pub fn remove_buffer(&self, buffer: u64) {
        let _told = self.tell(|| Change::RemoveBuffer(buffer));
        let mut inner = self.lock();
        inner.buffers.retain(|b| b.id != buffer);
        self.touch(inner);
    }

    /// Reads `bytes` into the buffer. After an error the buffer is not to be
    /// appended to again but for a [`Self::reset_parser`].
    pub fn append(&self, buffer: u64, bytes: Vec<u8>) -> Result<Appended, Bad> {
        let told = self.tell(|| Change::Append(buffer, bytes.clone()));
        // The other one has the bytes.
        let hollow = !matches!(*told, Mirror::None);
        let mut inner = self.lock();
        let mut said = Appended::default();
        let Some(b) = inner.buffers.iter_mut().find(|b| b.id == buffer) else {
            return Ok(said);
        };
        let mut pieces = Vec::new();
        let mut result = b.parser.push(bytes, &mut pieces);
        for piece in pieces {
            match piece {
                Piece::Init(init) => {
                    if let Err(why) = b.init(&init, &mut said) {
                        result = Err(why);
                        break;
                    }
                }
                Piece::Segment => {}
                Piece::Sample(mut sample) => {
                    if hollow {
                        sample.data.hollow();
                    }
                    b.sample(sample)
                }
            }
        }
        self.touch(inner);
        result.map(|()| said)
    }

    /// Makes room for `more` bytes; false when there is none.
    pub fn make_room(&self, buffer: u64, more: usize, position: f64) -> bool {
        let _told = self.tell(|| Change::MakeRoom(buffer, more, position));
        let at = micros(position);
        let mut inner = self.lock();
        let Some(b) = inner.buffers.iter_mut().find(|b| b.id == buffer) else {
            return true;
        };
        let room = b.room();
        let held: usize = b.tracks.iter().map(|t| t.frames.bytes()).sum();
        let mut over = (held + more).saturating_sub(room);
        if over == 0 {
            return true;
        }
        // Played for good, but for a few seconds to go back to; and what a
        // jump left far ahead.
        for t in &mut b.tracks {
            let freed = t.frames.evict(over, at - 10 * SECOND..at + 120 * SECOND);
            over = over.saturating_sub(freed);
        }
        self.touch(inner);
        over == 0
    }

    pub fn reset_parser(&self, buffer: u64) {
        let _told = self.tell(|| Change::ResetParser(buffer));
        self.with(buffer, |b| {
            b.parser.reset();
            b.break_groups();
            if b.sequence {
                b.group_start = Some(b.group_end);
            }
        });
    }

    pub fn change_type(&self, buffer: u64, kind: Kind) {
        let _told = self.tell(|| Change::ChangeType(buffer, kind));
        self.with(buffer, |b| {
            if b.kind.container != kind.container {
                b.parser = kind.parser();
            }
            b.kind = kind;
            for t in &mut b.tracks {
                t.needs_key = true;
            }
        });
    }

    pub fn remove(&self, buffer: u64, from: f64, to: f64) {
        let _told = self.tell(|| Change::Remove(buffer, from, to));
        let mut inner = self.lock();
        let gone = micros(from)..if to.is_finite() { micros(to) } else { FOREVER };
        if let Some(b) = inner.buffers.iter_mut().find(|b| b.id == buffer) {
            for t in &mut b.tracks {
                t.frames.remove(gone.clone());
            }
        }
        self.touch(inner);
    }

    pub fn offset(&self, buffer: u64) -> f64 {
        self.with(buffer, |b| seconds(b.offset)).unwrap_or(0.0)
    }

    pub fn set_offset(&self, buffer: u64, offset: f64) {
        let _told = self.tell(|| Change::SetOffset(buffer, offset));
        self.with(buffer, |b| {
            b.offset = micros(offset);
            if b.sequence {
                b.group_start = Some(b.offset);
            }
        });
    }

    pub fn set_sequence(&self, buffer: u64, sequence: bool) {
        let _told = self.tell(|| Change::SetSequence(buffer, sequence));
        self.with(buffer, |b| {
            b.sequence = sequence;
            if sequence {
                b.group_start = Some(b.group_end);
            }
        });
    }

    pub fn set_window(&self, buffer: u64, from: f64, to: f64) {
        let _told = self.tell(|| Change::SetWindow(buffer, from, to));
        let to = if to.is_finite() { micros(to) } else { FOREVER };
        self.with(buffer, |b| b.window = micros(from)..to);
    }

    /// The buffer's own `buffered`.
    pub fn buffered_in(&self, buffer: u64) -> Vec<Range<f64>> {
        let inner = self.lock();
        let b = inner.buffers.iter().find(|b| b.id == buffer);
        b.map(|b| to_seconds(b.ranges(inner.ended))).unwrap_or_default()
    }

    /// Whether the buffer has something of the picture or sound played.
    pub fn is_active(&self, buffer: u64) -> bool {
        let playing = self.playing();
        [playing.video, playing.audio].iter().flatten().any(|(t, _)| t.buffer == buffer)
    }

    /// Every buffer has had its initialization segment.
    pub fn is_ready(&self) -> bool {
        let inner = self.lock();
        !inner.buffers.is_empty() && inner.buffers.iter().all(|b| !b.tracks.is_empty())
    }

    pub fn duration(&self) -> Option<f64> {
        self.lock().duration
    }

    pub fn set_duration(&self, duration: Option<f64>) {
        let _told = self.tell(|| Change::SetDuration(duration));
        let mut inner = self.lock();
        inner.duration = duration;
        self.touch(inner);
    }

    /// The end of what is buffered, the longest track's; and the highest
    /// time a frame starts at.
    pub fn highest(&self) -> (f64, f64) {
        let inner = self.lock();
        let tracks = || inner.buffers.iter().flat_map(|b| &b.tracks);
        let end = tracks().filter_map(|t| t.frames.end()).max().unwrap_or(0);
        let start = tracks().filter_map(|t| t.frames.last_start()).max().unwrap_or(0);
        (seconds(end), seconds(start))
    }

    pub fn set_ended(&self, ended: bool) {
        let _told = self.tell(|| Change::SetEnded(ended));
        let mut inner = self.lock();
        inner.ended = ended;
        self.touch(inner);
    }

    /// Detached: the frames go at once.
    pub fn close(&self) {
        let _told = self.tell(|| Change::Close);
        let mut inner = self.lock();
        inner.closed = true;
        inner.buffers.clear();
        self.touch(inner);
    }

    // The player's side.

    pub fn playing(&self) -> Playing {
        let inner = self.lock();
        let mut playing = Playing::default();
        for b in &inner.buffers {
            for (k, t) in b.tracks.iter().enumerate() {
                let slot = if t.config.codec.is_video() { &mut playing.video } else { &mut playing.audio };
                if slot.is_none() {
                    *slot = Some((TrackRef { buffer: b.id, track: k }, t.config.clone()));
                }
            }
        }
        playing
    }

    /// Where every track played has something: the element's `buffered`.
    pub fn buffered(&self) -> Vec<Range<f64>> {
        let playing = self.playing();
        let used = |id: u64| [&playing.video, &playing.audio].into_iter().flatten().any(|(t, _)| t.buffer == id);
        let inner = self.lock();
        let lists = inner.buffers.iter().filter(|b| used(b.id)).map(|b| b.ranges(inner.ended)).collect();
        to_seconds(common(lists, inner.ended))
    }

    pub fn is_ended(&self) -> bool {
        self.lock().ended
    }

    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    pub fn version(&self) -> u64 {
        self.lock().version
    }

    /// Waits for a change after `version`, at most `most`.
    pub fn wait(&self, version: u64, most: Duration) -> u64 {
        let inner = self.lock();
        match self.changed.wait_timeout_while(inner, most, |i| i.version == version) {
            Ok((inner, _)) => inner.version,
            Err(e) => e.into_inner().0.version,
        }
    }

    fn track<T>(&self, track: TrackRef, f: impl FnOnce(&Buffer) -> T) -> Option<T> {
        self.with(track.buffer, |b| b.tracks.get(track.track).map(|t| f(&t.frames)))?
    }

    pub fn seek(&self, track: TrackRef, at: Micros) -> Option<Cursor> {
        self.track(track, |b| b.seek(at))?
    }

    pub fn next(&self, track: TrackRef, cursor: &mut Cursor) -> Next {
        self.track(track, |b| b.next(cursor)).unwrap_or(Next::Nothing)
    }

    /// The track has nothing after `at` and will have nothing.
    pub fn is_over(&self, track: TrackRef, at: Micros) -> bool {
        let ended = self.is_ended();
        ended && self.track(track, |b| b.end().is_none_or(|end| end <= at + SECOND / 10)).unwrap_or(true)
    }
}

fn to_seconds(ranges: Vec<Range<Micros>>) -> Vec<Range<f64>> {
    ranges.into_iter().map(|r| seconds(r.start)..seconds(r.end)).collect()
}
