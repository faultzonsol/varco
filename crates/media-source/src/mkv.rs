//! Coded frames written out as Matroska, for a decoder that reads a stream:
//! one container for every codec, with the times to the microsecond.

use crate::{Codec, Config, Micros, SECOND, track::Frame};

fn element(id: &[u8], content: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(id);
    // The size on eight bytes: always long enough.
    out.extend_from_slice(&((content.len() as u64) | 1 << 56).to_be_bytes());
    out.extend_from_slice(content);
}

fn number(id: &[u8], value: u64, out: &mut Vec<u8>) {
    element(id, &value.to_be_bytes(), out);
}

/// What comes before the frames. The segment and its clusters are of unknown
/// size, as in a live stream.
pub fn header(config: &Config) -> Vec<u8> {
    let (name, private): (&str, &[u8]) = match config.codec {
        Codec::H264 => ("V_MPEG4/ISO/AVC", &config.private),
        Codec::Vp8 => ("V_VP8", &[]),
        Codec::Vp9 => ("V_VP9", &[]),
        Codec::Av1 => ("V_AV1", &config.private),
        Codec::Aac => ("A_AAC", &config.private),
        Codec::Mp3 => ("A_MPEG/L3", &[]),
        Codec::Opus => ("A_OPUS", &config.private),
        Codec::Vorbis => ("A_VORBIS", &config.private),
        Codec::Flac => ("A_FLAC", &config.private),
    };
    let mut out = Vec::new();
    let mut ebml = Vec::new();
    element(&[0x42, 0x82], b"matroska", &mut ebml);
    number(&[0x42, 0x87], 4, &mut ebml);
    number(&[0x42, 0x85], 2, &mut ebml);
    element(&[0x1a, 0x45, 0xdf, 0xa3], &ebml, &mut out);
    out.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    let mut info = Vec::new();
    number(&[0x2a, 0xd7, 0xb1], 1000, &mut info);
    element(&[0x15, 0x49, 0xa9, 0x66], &info, &mut out);
    let mut entry = Vec::new();
    number(&[0xd7], 1, &mut entry);
    number(&[0x73, 0xc5], 1, &mut entry);
    number(&[0x9c], 0, &mut entry);
    number(&[0x83], if config.codec.is_video() { 1 } else { 2 }, &mut entry);
    element(&[0x86], name.as_bytes(), &mut entry);
    if !private.is_empty() {
        element(&[0x63, 0xa2], private, &mut entry);
    }
    let mut own = Vec::new();
    if config.codec.is_video() {
        number(&[0xb0], config.width as u64, &mut own);
        number(&[0xba], config.height as u64, &mut own);
        // For the streams that do not say: the matrix, and studio range. With
        // either missing FFmpeg converts every picture to what it is already.
        let mut colour = Vec::new();
        number(&[0x55, 0xb1], if config.is_hd() { 1 } else { 6 }, &mut colour);
        number(&[0x55, 0xb9], 1, &mut colour);
        element(&[0x55, 0xb0], &colour, &mut own);
        element(&[0xe0], &own, &mut entry);
    } else {
        element(&[0xb5], &(config.sample_rate as f64).to_be_bytes(), &mut own);
        number(&[0x9f], config.channels as u64, &mut own);
        element(&[0xe1], &own, &mut entry);
    }
    let mut tracks = Vec::new();
    element(&[0xae], &entry, &mut tracks);
    element(&[0x16, 0x54, 0xae, 0x6b], &tracks, &mut out);
    out
}

/// One frame, in a cluster of its own; the times count from `from`, which
/// must not be after any of them by more than an hour.
pub fn frame(frame: &Frame, from: Micros, out: &mut Vec<u8>) {
    // Never below zero, which a cluster cannot say.
    let at = (frame.pts - from + LEAD).max(0) as u64;
    let mut cluster = Vec::with_capacity(frame.data.len() + 32);
    number(&[0xe7], at, &mut cluster);
    let mut block = Vec::with_capacity(frame.data.len() + 4);
    block.extend_from_slice(&[0x81, 0, 0, if frame.key { 0x80 } else { 0 }]);
    block.extend_from_slice(&frame.data);
    element(&[0xa3], &block, &mut cluster);
    element(&[0x1f, 0x43, 0xb6, 0x75], &cluster, out);
}

/// Where `from` is in the stream written: what precedes it, which a decoder
/// needs to get there, still has a time.
pub const LEAD: Micros = 3600 * SECOND;
