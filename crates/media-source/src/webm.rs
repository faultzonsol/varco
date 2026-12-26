//! WebM: a header, then clusters of blocks.
//! <https://www.w3.org/TR/mse-byte-stream-format-webm/>
//!
//! Every element's id says where it belongs, so segments and clusters are
//! just walked into: their size, often unknown, is not needed.

use std::sync::Arc;

use crate::{Bad, Codec, Config, Init, Input, Micros, Parser, Piece, Reader, SECOND, Sample, Track};

const EBML: u32 = 0x1a45_dfa3;
const SEGMENT: u32 = 0x1853_8067;
const INFO: u32 = 0x1549_a966;
const TRACKS: u32 = 0x1654_ae6b;
const CLUSTER: u32 = 0x1f43_b675;
const TIMESTAMP: u32 = 0xe7;
const SIMPLE_BLOCK: u32 = 0xa3;
const BLOCK_GROUP: u32 = 0xa0;
const BLOCK: u32 = 0xa1;
const BLOCK_DURATION: u32 = 0x9b;
const REFERENCE: u32 = 0xfb;

const LARGEST: u64 = 32 * 1024 * 1024;

struct TrackInfo {
    number: u64,
    codec: Codec,
    /// Zero when the file does not say.
    default_duration: Micros,
    /// A block's length is known when the next comes: the one waiting, and
    /// the last length seen.
    held: Option<Sample>,
    last: Micros,
}

pub struct Webm {
    input: Input,
    /// Nanoseconds per tick.
    scale: u64,
    duration: Option<f64>,
    tracks: Vec<TrackInfo>,
    cluster: i64,
}

impl Default for Webm {
    fn default() -> Self {
        Webm { input: Input::default(), scale: 1_000_000, duration: None, tracks: Vec::new(), cluster: 0 }
    }
}

/// An element's id with its marker bits, or a size without: value and
/// length. `None`: more bytes are needed. A size of all ones is unknown.
fn vint(b: &[u8], id: bool) -> Option<Result<(u64, usize), Bad>> {
    let first = *b.first()?;
    let len = first.leading_zeros() as usize + 1;
    if len > if id { 4 } else { 8 } {
        return Some(Err(Bad::new("not WebM")));
    }
    let raw = b.get(..len)?.iter().fold(0u64, |v, b| v << 8 | *b as u64);
    if id {
        return Some(Ok((raw, len)));
    }
    let mask = (1u64 << (7 * len)) - 1;
    let size = raw & mask;
    Some(Ok((if size == mask { u64::MAX } else { size }, len)))
}

/// The elements in `bytes`, whole ones only.
fn elements(bytes: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut rest = bytes;
    std::iter::from_fn(move || {
        let (id, n) = vint(rest, true)?.ok()?;
        let (size, m) = vint(&rest[n..], false)?.ok()?;
        let content = rest.get(n + m..)?.get(..usize::try_from(size).ok()?)?;
        rest = &rest[n + m + content.len()..];
        Some((id as u32, content))
    })
}

fn uint(b: &[u8]) -> u64 {
    b.iter().take(8).fold(0, |v, b| v << 8 | *b as u64)
}

fn float(b: &[u8]) -> Option<f64> {
    match b.len() {
        4 => Some(f32::from_be_bytes(b.try_into().ok()?) as f64),
        8 => Some(f64::from_be_bytes(b.try_into().ok()?)),
        _ => None,
    }
}

impl Parser for Webm {
    fn push(&mut self, bytes: Vec<u8>, out: &mut Vec<Piece>) -> Result<(), Bad> {
        self.input.push(bytes);
        while self.step(out)? {}
        // Nothing left over: the segment is likely whole, and its last
        // frames are not to wait for the next one.
        if self.input.rest().is_empty() {
            self.flush(out);
        }
        Ok(())
    }

    fn reset(&mut self) {
        self.input = Input::default();
        self.cluster = 0;
        for t in &mut self.tracks {
            t.held = None;
        }
    }
}

impl Webm {
    fn step(&mut self, out: &mut Vec<Piece>) -> Result<bool, Bad> {
        let start = self.input.at.max(self.input.skip_to);
        let rest = self.input.rest();
        let Some(id) = vint(rest, true) else {
            return Ok(false);
        };
        let (id, n) = id?;
        let id = id as u32;
        let Some(size) = vint(&rest[n..], false) else {
            return Ok(false);
        };
        let (size, m) = size?;
        let head = n + m;
        match id {
            SEGMENT => {
                self.input.take(head);
            }
            CLUSTER => {
                self.input.take(head);
                self.flush(out);
                out.push(Piece::Segment);
            }
            EBML | INFO | TRACKS | TIMESTAMP | SIMPLE_BLOCK | BLOCK_GROUP => {
                if size > LARGEST {
                    return Err(Bad::new(format!("an element of {size} bytes")));
                }
                let size = size as usize;
                if rest.len() < head + size {
                    return Ok(false);
                }
                self.input.take(head);
                let content = self.input.take(size);
                match id {
                    EBML => {
                        let kind = elements(&content).find(|(id, _)| *id == 0x4282).map(|(_, b)| b.to_vec());
                        if kind.is_some_and(|k| !k.starts_with(b"webm") && !k.starts_with(b"matroska")) {
                            return Err(Bad::new("not WebM"));
                        }
                        self.flush(out);
                        (self.scale, self.duration) = (1_000_000, None);
                    }
                    INFO => {
                        for (id, b) in elements(&content) {
                            match id {
                                0x2ad7b1 => self.scale = uint(b).clamp(1, 1_000_000_000),
                                0x4489 => self.duration = float(b),
                                _ => {}
                            }
                        }
                    }
                    TRACKS => {
                        let init = self.tracks(&content)?;
                        out.push(Piece::Init(init));
                    }
                    TIMESTAMP => self.cluster = uint(&content).min(i64::MAX as u64 / 4) as i64,
                    SIMPLE_BLOCK => self.block(&content, None, None, out)?,
                    _ => {
                        let (mut block, mut duration, mut key) = (None, None, true);
                        for (id, b) in elements(&content) {
                            match id {
                                BLOCK => {
                                    let from = b.as_ptr() as usize - content.as_ptr() as usize;
                                    block = Some(content.slice(from..from + b.len()));
                                }
                                BLOCK_DURATION => duration = Some(uint(b).min(i64::MAX as u64 / 4) as i64),
                                REFERENCE => key = false,
                                _ => {}
                            }
                        }
                        if let Some(block) = block {
                            self.block(&block, duration.map(|d| self.ticks(d)), Some(key), out)?;
                        }
                    }
                }
            }
            // Of no use here: cues, tags, padding.
            0x1c53_bb6b | 0x1254_c367 | 0x114d_9b74 | 0x1941_a469 | 0x1043_a770 | 0xec | 0xbf | 0xa7 | 0xab | 0x5854 => {
                if size == u64::MAX {
                    return Err(Bad::new("an element without a size"));
                }
                self.input.skip_to = start.saturating_add(head as u64).saturating_add(size);
            }
            _ => return Err(Bad::new(format!("not a WebM element: {id:#x}"))),
        }
        Ok(true)
    }

    fn ticks(&self, ticks: i64) -> Micros {
        (ticks as i128 * self.scale as i128 / 1000).clamp(-900_000_000_000_000_000, 900_000_000_000_000_000) as i64
    }

    fn tracks(&mut self, content: &[u8]) -> Result<Init, Bad> {
        let mut tracks = Vec::new();
        self.tracks.clear();
        for (_, entry) in elements(content).filter(|(id, _)| *id == 0xae) {
            let (mut number, mut kind, mut name, mut default) = (0, 0, String::new(), 0);
            let mut config =
                Config { codec: Codec::Vp9, private: Vec::new(), width: 0, height: 0, channels: 1, sample_rate: 8000 };
            for (id, b) in elements(entry) {
                match id {
                    0xd7 => number = uint(b),
                    0x83 => kind = uint(b),
                    0x86 => name = String::from_utf8_lossy(b).trim_end_matches('\0').to_owned(),
                    0x63a2 => config.private = b.to_vec(),
                    0x23e383 => default = (uint(b) / 1000).min(10 * SECOND as u64) as Micros,
                    0x6d80 => return Err(Bad::new("protected media (DRM) is not played")),
                    0xe0 => {
                        for (id, b) in elements(b) {
                            match id {
                                0xb0 => config.width = uint(b) as u32,
                                0xba => config.height = uint(b) as u32,
                                _ => {}
                            }
                        }
                    }
                    0xe1 => {
                        for (id, b) in elements(b) {
                            match id {
                                0x9f => config.channels = uint(b) as u32,
                                0xb5 => config.sample_rate = float(b).unwrap_or(0.0) as u32,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            if kind != 1 && kind != 2 {
                continue;
            }
            config.codec = match name.as_str() {
                "V_VP8" => Codec::Vp8,
                "V_VP9" => Codec::Vp9,
                "V_AV1" => Codec::Av1,
                "A_OPUS" => Codec::Opus,
                "A_VORBIS" => Codec::Vorbis,
                _ => return Err(Bad::new(format!("{name} is not played"))),
            };
            self.tracks.push(TrackInfo {
                number,
                codec: config.codec,
                default_duration: default,
                held: None,
                last: 0,
            });
            tracks.push(Track { id: number, config: Arc::new(config) });
        }
        if tracks.is_empty() {
            return Err(Bad::new("no picture and no sound in it"));
        }
        let duration = self.duration.filter(|d| d.is_finite() && *d > 0.0);
        let duration = duration.map(|d| self.ticks(d.min(9e15) as i64));
        Ok(Init { duration, tracks })
    }

    fn block(
        &mut self,
        block: &crate::Data,
        duration: Option<Micros>,
        key: Option<bool>,
        out: &mut Vec<Piece>,
    ) -> Result<(), Bad> {
        if self.tracks.is_empty() {
            return Err(Bad::new("a media segment before the initialization"));
        }
        let broken = || Bad::new("a broken block");
        let (number, n) = vint(block, false).ok_or_else(broken)??;
        let mut r = Reader(block.get(n..).ok_or_else(broken)?);
        let relative = r.u16().ok_or_else(broken)? as i16;
        let flags = r.u8().ok_or_else(broken)?;
        if flags & 0x06 != 0 {
            return Err(Bad::new("laced blocks are not played"));
        }
        let pts = self.ticks(self.cluster + relative as i64);
        let Some(track) = self.tracks.iter_mut().find(|t| t.number == number) else {
            return Ok(());
        };
        let data = block.slice(n + 3..block.len());
        let known = duration.or_else(|| match track.codec {
            Codec::Opus => opus_duration(&data),
            _ if track.default_duration > 0 => Some(track.default_duration),
            _ => None,
        });
        if let Some(mut held) = track.held.take() {
            let length = pts - held.pts;
            if length > 0 && length < SECOND {
                track.last = length;
            }
            held.duration = track.last;
            out.push(Piece::Sample(held));
        }
        let key = !track.codec.is_video() || key.unwrap_or(flags & 0x80 != 0);
        let sample = Sample { track: number, pts, dts: pts, duration: known.unwrap_or(0), key, data };
        match known {
            Some(_) => out.push(Piece::Sample(sample)),
            None => track.held = Some(sample),
        }
        Ok(())
    }

    fn flush(&mut self, out: &mut Vec<Piece>) {
        for track in &mut self.tracks {
            if let Some(mut held) = track.held.take() {
                held.duration = if track.last > 0 { track.last } else { SECOND / 30 };
                out.push(Piece::Sample(held));
            }
        }
    }
}

/// From an Opus packet's first bytes (RFC 6716, 3.1).
fn opus_duration(packet: &[u8]) -> Option<Micros> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let frame = match config {
        0..=11 => [10_000, 20_000, 40_000, 60_000][config as usize % 4],
        12..=15 => [10_000, 20_000][config as usize % 2],
        _ => [2_500, 5_000, 10_000, 20_000][config as usize % 4],
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => (*packet.get(1)? & 0x3f) as i64,
    };
    Some(frame * count)
}
