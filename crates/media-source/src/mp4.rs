//! Fragmented MP4: `moov`, then `moof` + `mdat` pairs.
//! <https://www.w3.org/TR/mse-byte-stream-format-isobmff/>

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::{Bad, Codec, Config, Init, Input, Micros, Parser, Piece, Reader, Sample, Track, rescale};

/// A box that is kept whole may be this big at most (an index of hours of
/// video is a few hundred KB).
const LARGEST_BOX: u64 = 32 * 1024 * 1024;

struct TrackInfo {
    scale: u64,
    /// What the edit list takes off the times (or adds: an empty edit).
    shift: Micros,
    default_duration: u32,
    default_size: u32,
    default_flags: u32,
    known: bool,
}

struct Waiting {
    at: u64,
    size: u32,
    sample: Sample,
}

#[derive(Default)]
pub struct Mp4 {
    input: Input,
    tracks: HashMap<u32, TrackInfo>,
    /// The samples the last `moof` announced, by place.
    waiting: VecDeque<Waiting>,
}

impl Parser for Mp4 {
    fn push(&mut self, bytes: Vec<u8>, out: &mut Vec<Piece>) -> Result<(), Bad> {
        self.input.push(bytes);
        while self.step(out)? {}
        Ok(())
    }

    fn reset(&mut self) {
        self.input = Input::default();
        self.waiting.clear();
    }
}

fn text(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

/// The boxes in `bytes`: name and content. What is cut off is left out.
fn boxes(bytes: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut rest = Reader(bytes);
    std::iter::from_fn(move || {
        let size = rest.u32()? as usize;
        let name: [u8; 4] = rest.bytes(4)?.try_into().ok()?;
        let content = match size {
            0 => rest.0.len(),
            1 => usize::try_from(rest.u64()?).ok()?.checked_sub(16)?,
            _ => size.checked_sub(8)?,
        };
        Some((name, rest.bytes(content)?))
    })
}

fn find<'a>(bytes: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(bytes).find(|(n, _)| n == name).map(|(_, b)| b)
}

impl Mp4 {
    /// One box or one sample; false when more bytes are needed.
    fn step(&mut self, out: &mut Vec<Piece>) -> Result<bool, Bad> {
        if let Some(next) = self.waiting.front() {
            // Before the sample's place: the rest of the `mdat`'s header, or
            // a hole.
            if self.input.at < next.at {
                self.input.skip_to = next.at;
            }
            let (at, size) = (next.at, next.size as usize);
            if self.input.rest().len() < size || self.input.at < at {
                return Ok(false);
            }
            if let Some(mut next) = self.waiting.pop_front() {
                next.sample.data = self.input.take(size);
                out.push(Piece::Sample(next.sample));
            }
            return Ok(true);
        }
        let start = self.input.at.max(self.input.skip_to);
        let mut head = Reader(self.input.rest());
        let have = head.0.len() as u64;
        let (Some(size), Some(name)) = (head.u32(), head.bytes(4)) else {
            return Ok(false);
        };
        let name: [u8; 4] = [name[0], name[1], name[2], name[3]];
        let (size, header) = match size {
            0 => return Err(Bad::new("a box without a size")),
            1 => match head.u64() {
                Some(size) => (size, 16u64),
                None => return Ok(false),
            },
            n => (n as u64, 8u64),
        };
        if size < header || !name.iter().all(|c| (0x20..0x7f).contains(c)) {
            return Err(Bad::new(format!("not an MP4 box: {}", text(&name))));
        }
        match &name {
            b"moov" | b"moof" => {
                if size > LARGEST_BOX {
                    return Err(Bad::new(format!("a {} of {size} bytes", text(&name))));
                }
                if have < size {
                    return Ok(false);
                }
                let whole = self.input.take(size as usize);
                let content = &whole[header as usize..];
                if &name == b"moov" {
                    let init = self.moov(content)?;
                    out.push(Piece::Init(init));
                } else {
                    if self.tracks.is_empty() {
                        return Err(Bad::new("a media segment before the initialization"));
                    }
                    out.push(Piece::Segment);
                    self.moof(content, start).ok_or_else(|| Bad::new("a broken moof"))?;
                }
            }
            _ => self.input.skip_to = start.saturating_add(size),
        }
        Ok(true)
    }

    fn moov(&mut self, moov: &[u8]) -> Result<Init, Bad> {
        let broken = || Bad::new("a broken moov");
        let (movie_scale, duration) = find(moov, b"mvhd").and_then(times).ok_or_else(broken)?;
        self.tracks.clear();
        let mut tracks = Vec::new();
        for (_, trak) in boxes(moov).filter(|(n, _)| n == b"trak") {
            let id = find(trak, b"tkhd").and_then(track_id).ok_or_else(broken)?;
            let mdia = find(trak, b"mdia").ok_or_else(broken)?;
            let (scale, _) = find(mdia, b"mdhd").and_then(times).ok_or_else(broken)?;
            let entry = find(mdia, b"minf")
                .and_then(|b| find(b, b"stbl"))
                .and_then(|b| find(b, b"stsd"))
                .and_then(|b| boxes(b.get(8..)?).next())
                .ok_or_else(broken)?;
            let shift = find(trak, b"edts")
                .and_then(|b| find(b, b"elst"))
                .and_then(|b| edit(b, movie_scale, scale))
                .unwrap_or(0);
            let handler = find(mdia, b"hdlr").and_then(|b| b.get(8..12)).ok_or_else(broken)?;
            let known = handler == b"vide" || handler == b"soun";
            if known {
                let config = config(entry.0, entry.1)?;
                tracks.push(Track { id: id as u64, config: Arc::new(config) });
            }
            let info = TrackInfo { scale, shift, default_duration: 0, default_size: 0, default_flags: 0, known };
            self.tracks.insert(id, info);
        }
        let mvex = find(moov, b"mvex").ok_or_else(|| Bad::new("an MP4 file, not a fragmented one"))?;
        for (_, trex) in boxes(mvex).filter(|(n, _)| n == b"trex") {
            let mut r = Reader(trex);
            let read = (|| Some((r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?)))();
            let (_, id, _, duration, size, flags) = read.ok_or_else(broken)?;
            if let Some(t) = self.tracks.get_mut(&id) {
                (t.default_duration, t.default_size, t.default_flags) = (duration, size, flags);
            }
        }
        if tracks.is_empty() {
            return Err(Bad::new("no picture and no sound in it"));
        }
        let fragments = find(mvex, b"mehd").and_then(|b| {
            let mut r = Reader(b);
            if r.u32()? >> 24 == 1 { r.u64() } else { r.u32().map(u64::from) }
        });
        let duration = fragments.or(duration).filter(|d| *d > 0);
        Ok(Init { duration: duration.map(|d| rescale(d.min(i64::MAX as u64) as i64, movie_scale)), tracks })
    }

    fn moof(&mut self, moof: &[u8], start: u64) -> Option<()> {
        // Where a track's data begins when its `traf` does not say.
        let mut running = start;
        let mut found = Vec::new();
        for (_, traf) in boxes(moof).filter(|(n, _)| n == b"traf") {
            let mut r = Reader(find(traf, b"tfhd")?);
            let flags = r.u32()?;
            let track = self.tracks.get(&r.u32()?);
            let id = u32::from_be_bytes(find(traf, b"tfhd")?.get(4..8)?.try_into().ok()?);
            let base = if flags & 0x1 != 0 {
                r.u64()?
            } else if flags & 0x20000 != 0 {
                start
            } else {
                running
            };
            if flags & 0x2 != 0 {
                r.u32()?;
            }
            let duration = if flags & 0x8 != 0 { Some(r.u32()?) } else { None };
            let size = if flags & 0x10 != 0 { Some(r.u32()?) } else { None };
            let sample_flags = if flags & 0x20 != 0 { Some(r.u32()?) } else { None };
            let track = track?;
            let duration = duration.unwrap_or(track.default_duration);
            let size = size.unwrap_or(track.default_size);
            let sample_flags = sample_flags.unwrap_or(track.default_flags);
            let mut dts = match find(traf, b"tfdt") {
                Some(b) => {
                    let mut r = Reader(b);
                    let version = r.u32()? >> 24;
                    (if version == 1 { r.u64()? } else { r.u32()? as u64 }).min(i64::MAX as u64 / 2) as i64
                }
                None => 0,
            };
            let mut place = base;
            for (_, trun) in boxes(traf).filter(|(n, _)| n == b"trun") {
                let mut r = Reader(trun);
                let head = r.u32()?;
                let (version, flags) = (head >> 24, head & 0xff_ffff);
                let count = r.u32()?;
                if flags & 0x1 != 0 {
                    place = base.checked_add_signed(r.i32()? as i64)?;
                }
                let first = if flags & 0x4 != 0 { Some(r.u32()?) } else { None };
                for k in 0..count {
                    let duration = if flags & 0x100 != 0 { r.u32()? } else { duration };
                    let size = if flags & 0x200 != 0 { r.u32()? } else { size };
                    let own = if flags & 0x400 != 0 { r.u32()? } else { sample_flags };
                    let flags_of = if k == 0 { first.unwrap_or(own) } else { own };
                    let offset = match (flags & 0x800 != 0, version) {
                        (false, _) => 0,
                        (true, 0) => r.u32()? as i64,
                        (true, _) => r.i32()? as i64,
                    };
                    // Nothing in the box limits a count of samples that take
                    // no room in it.
                    if found.len() > 200_000 {
                        return None;
                    }
                    let pts = rescale(dts + offset, track.scale) + track.shift;
                    let next = rescale(dts + duration as i64, track.scale) + track.shift;
                    let at = rescale(dts, track.scale) + track.shift;
                    if track.known {
                        found.push(Waiting {
                            at: place,
                            size,
                            sample: Sample {
                                track: id as u64,
                                pts,
                                dts: at,
                                duration: next - at,
                                // sample_is_non_sync_sample
                                key: flags_of & 0x1_0000 == 0,
                                data: crate::Data::new(Vec::new()),
                            },
                        });
                    }
                    place = place.checked_add(size as u64)?;
                    dts = dts.checked_add(duration as i64)?;
                }
            }
            running = place;
        }
        // In the order of the bytes, as they are read once; two samples on the
        // same bytes would never be found.
        found.sort_by_key(|w| w.at);
        let mut end = 0;
        for w in &found {
            if w.at < end || w.size as u64 > LARGEST_BOX {
                return None;
            }
            end = w.at + w.size as u64;
        }
        self.waiting = found.into();
        Some(())
    }
}

/// `mvhd` and `mdhd`: the scale, and the duration when it is known.
fn times(b: &[u8]) -> Option<(u64, Option<u64>)> {
    let mut r = Reader(b);
    if r.u32()? >> 24 == 1 {
        r.bytes(16)?;
        let scale = r.u32()? as u64;
        let duration = r.u64()?;
        Some((scale, (duration != u64::MAX).then_some(duration)))
    } else {
        r.bytes(8)?;
        let scale = r.u32()? as u64;
        let duration = r.u32()?;
        Some((scale, (duration != u32::MAX).then_some(duration as u64)))
    }
}

fn track_id(b: &[u8]) -> Option<u32> {
    let mut r = Reader(b);
    let long = r.u32()? >> 24 == 1;
    r.bytes(if long { 16 } else { 8 })?;
    r.u32()
}

/// An empty edit puts the track later, the first real one takes off what
/// precedes it (an encoder's delay).
fn edit(b: &[u8], movie_scale: u64, scale: u64) -> Option<Micros> {
    let mut r = Reader(b);
    let long = r.u32()? >> 24 == 1;
    let count = r.u32()?;
    let mut empty = 0;
    for _ in 0..count.min(8) {
        let (length, from) = if long { (r.u64()? as i64, r.u64()? as i64) } else { (r.u32()? as i64, r.i32()? as i64) };
        r.u32()?;
        if from >= 0 {
            return Some(empty - rescale(from, scale));
        }
        empty += rescale(length, movie_scale);
    }
    Some(empty)
}

fn config(name: [u8; 4], entry: &[u8]) -> Result<Config, Bad> {
    let broken = || Bad::new(format!("a broken {} entry", text(&name)));
    let mut config =
        Config { codec: Codec::H264, private: Vec::new(), width: 0, height: 0, channels: 0, sample_rate: 0 };
    match &name {
        b"avc1" | b"avc3" | b"vp08" | b"vp09" | b"av01" => {
            let mut r = Reader(entry.get(24..).ok_or_else(broken)?);
            config.width = r.u16().ok_or_else(broken)? as u32;
            config.height = r.u16().ok_or_else(broken)? as u32;
            let inside = entry.get(78..).ok_or_else(broken)?;
            match &name {
                b"avc1" | b"avc3" => config.private = find(inside, b"avcC").ok_or_else(broken)?.to_vec(),
                b"vp08" => config.codec = Codec::Vp8,
                b"vp09" => config.codec = Codec::Vp9,
                _ => {
                    config.codec = Codec::Av1;
                    config.private = find(inside, b"av1C").ok_or_else(broken)?.to_vec();
                }
            }
        }
        b"mp4a" | b"Opus" | b"fLaC" | b".mp3" => {
            // The entry's version, QuickTime's: 1 and 2 have more in them.
            let version = entry.get(8..10).ok_or_else(broken)?;
            let more = match version {
                [0, 1] => 16,
                [0, 2] => 36,
                _ => 0,
            };
            config.channels = entry.get(16..18).map(|b| u16::from_be_bytes([b[0], b[1]]) as u32).ok_or_else(broken)?;
            config.sample_rate = entry.get(24..26).map(|b| u16::from_be_bytes([b[0], b[1]]) as u32).ok_or_else(broken)?;
            let inside = entry.get(28 + more..).ok_or_else(broken)?;
            match &name {
                b"mp4a" => {
                    let esds = find(inside, b"esds")
                        .or_else(|| find(inside, b"wave").and_then(|b| find(b, b"esds")))
                        .ok_or_else(broken)?;
                    let (kind, private) = descriptor(esds.get(4..).ok_or_else(broken)?).ok_or_else(broken)?;
                    match kind {
                        0x40 | 0x66..=0x68 => {
                            config.codec = Codec::Aac;
                            (config.channels, config.sample_rate) =
                                aac(&private).unwrap_or((config.channels, config.sample_rate));
                        }
                        0x69 | 0x6b => config.codec = Codec::Mp3,
                        _ => return Err(Bad::new(format!("sound of kind {kind:#x} is not played"))),
                    }
                    config.private = private;
                }
                b"Opus" => {
                    config.codec = Codec::Opus;
                    config.private = opus_head(find(inside, b"dOps").ok_or_else(broken)?).ok_or_else(broken)?;
                    config.channels = config.private[9] as u32;
                    config.sample_rate = 48_000;
                }
                b"fLaC" => {
                    config.codec = Codec::Flac;
                    let blocks = find(inside, b"dfLa").and_then(|b| b.get(4..)).ok_or_else(broken)?;
                    config.private = [b"fLaC", blocks].concat();
                }
                _ => config.codec = Codec::Mp3,
            }
            if config.channels == 0 || config.sample_rate == 0 {
                return Err(broken());
            }
        }
        b"encv" | b"enca" => return Err(Bad::new("protected media (DRM) is not played")),
        _ => return Err(Bad::new(format!("{} is not played", text(&name)))),
    }
    Ok(config)
}

/// The object type and the decoder's own header, out of an `esds`.
fn descriptor(b: &[u8]) -> Option<(u8, Vec<u8>)> {
    fn next<'a>(r: &mut Reader<'a>) -> Option<(u8, Reader<'a>)> {
        let tag = r.u8()?;
        let mut size = 0usize;
        for _ in 0..4 {
            let b = r.u8()?;
            size = size << 7 | (b & 0x7f) as usize;
            if b & 0x80 == 0 {
                break;
            }
        }
        let size = size.min(r.0.len());
        Some((tag, Reader(r.bytes(size)?)))
    }
    let (tag, mut es) = next(&mut Reader(b))?;
    if tag != 3 {
        return None;
    }
    es.u16()?;
    let flags = es.u8()?;
    if flags & 0x80 != 0 {
        es.u16()?;
    }
    if flags & 0x40 != 0 {
        let n = es.u8()? as usize;
        es.bytes(n)?;
    }
    if flags & 0x20 != 0 {
        es.u16()?;
    }
    let (tag, mut decoder) = next(&mut es)?;
    if tag != 4 {
        return None;
    }
    let kind = decoder.u8()?;
    decoder.bytes(12)?;
    let private = match next(&mut decoder) {
        Some((5, own)) => own.0.to_vec(),
        _ => Vec::new(),
    };
    Some((kind, private))
}

/// Channels and rate from AAC's AudioSpecificConfig; the entry's own fields
/// are often wrong.
pub(crate) fn aac(private: &[u8]) -> Option<(u32, u32)> {
    const RATES: [u32; 13] =
        [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350];
    let head = private.iter().chain(std::iter::repeat(&0)).take(8).fold(0u64, |v, b| v << 8 | *b as u64);
    let mut at = 0;
    let mut bits = |n: u32| {
        at += n;
        head >> (64 - at) & ((1 << n) - 1)
    };
    if private.len() < 2 {
        return None;
    }
    if bits(5) == 31 {
        bits(6);
    }
    let rate = match bits(4) {
        15 => bits(24) as u32,
        i => *RATES.get(i as usize)?,
    };
    let channels = match bits(4) {
        c @ 1..=6 => c as u32,
        7 => 8,
        _ => return None,
    };
    Some((channels, rate))
}

/// `dOps` as the OpusHead that everything else uses: the same fields, little
/// endian, after a name.
fn opus_head(b: &[u8]) -> Option<Vec<u8>> {
    let mut r = Reader(b);
    r.u8()?;
    let channels = r.u8()?;
    let (skip, rate, gain) = (r.u16()?, r.u32()?, r.u16()?);
    let mut head = b"OpusHead\x01".to_vec();
    head.push(channels);
    head.extend(skip.to_le_bytes());
    head.extend(rate.to_le_bytes());
    head.extend(gain.to_le_bytes());
    head.extend(r.0);
    Some(head)
}
