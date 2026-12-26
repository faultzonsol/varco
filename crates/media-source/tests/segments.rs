//! Real segments, made by the FFmpeg at hand (without one the tests say so
//! and pass): both containers, appended whole and in crumbs, replaced and
//! removed, and read back by a decoder.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use media_source::source::{Source, TrackRef};
use media_source::track::Next;
use media_source::{SECOND, kind, mkv};

fn ffmpeg() -> Option<PathBuf> {
    let own = std::env::var_os("TEST_FFMPEG").map(PathBuf::from).unwrap_or("ffmpeg".into());
    let there = Command::new(&own).arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status();
    let there = there.is_ok_and(|s| s.success());
    if !there {
        eprintln!("no ffmpeg here: not tested");
    }
    there.then_some(own)
}

/// 6 seconds of a test picture and a tone, a key frame every second.
fn make(ffmpeg: &Path, name: &str, size: &str, args: &[&str]) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    let out = std::env::temp_dir().join(format!("media-source-{}-{next}-{name}", std::process::id()));
    let ok = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(["-f", "lavfi", "-i", &format!("testsrc=size={size}:rate=25:duration=6")])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=6"])
        .args(args)
        .arg(&out)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg could not make {name}");
    let bytes = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    bytes
}

const MP4: &[&str] = &["-movflags", "empty_moov+default_base_moof+frag_keyframe+negative_cts_offsets", "-f", "mp4"];

fn h264(ffmpeg: &Path, name: &str, size: &str) -> Vec<u8> {
    let video = ["-map", "0:v", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "25", "-bf", "2"];
    make(ffmpeg, name, size, &[&video, MP4].concat())
}

fn aac(ffmpeg: &Path) -> Vec<u8> {
    let audio = ["-map", "1:a", "-c:a", "aac", "-movflags", "empty_moov+default_base_moof", "-frag_duration", "1000000"];
    make(ffmpeg, "a.mp4", "64x64", &[&audio[..], &["-f", "mp4"]].concat())
}

fn webm(ffmpeg: &Path) -> Vec<u8> {
    let args = ["-c:v", "libvpx-vp9", "-g", "25", "-deadline", "realtime", "-c:a", "libopus", "-f", "webm"];
    make(ffmpeg, "av.webm", "320x180", &args)
}

/// The frames from `at` on, as the player reads them, and the decoder's
/// verdict on them.
fn read(ffmpeg: &Path, source: &Source, track: TrackRef, at: i64) -> usize {
    let mut cursor = source.seek(track, at).expect("nothing there");
    let mut out = Vec::new();
    let (mut count, mut config) = (0, None);
    loop {
        match source.next(track, &mut cursor) {
            Next::Frame(f) => {
                if config.is_none() {
                    assert!(f.key);
                    out = mkv::header(&f.config);
                    config = Some(f.config.clone());
                }
                mkv::frame(&f, at, &mut out);
                count += 1;
            }
            Next::Moved => panic!("nothing moved"),
            Next::Nothing => break,
        }
    }
    // The tests run side by side in one process: a name of its own for each.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!("media-source-{}-read-{next}.mkv", std::process::id()));
    std::fs::write(&file, &out).unwrap();
    let said = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(&file)
        .args(["-f", "null", "-"])
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    assert_eq!(String::from_utf8_lossy(&said.stderr), "", "the decoder complains");
    count
}

fn near(ranges: &[std::ops::Range<f64>], wanted: &[(f64, f64)]) {
    let same = ranges.len() == wanted.len()
        && ranges.iter().zip(wanted).all(|(r, w)| (r.start - w.0).abs() < 0.05 && (r.end - w.1).abs() < 0.05);
    assert!(same, "{ranges:?} is not {wanted:?}");
}

#[test]
fn mp4_whole_and_in_crumbs() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let (video, audio) = (h264(&ffmpeg, "v.mp4", "320x180"), aac(&ffmpeg));
    for crumb in [usize::MAX, 1000, 7] {
        let source = Source::default();
        let v = source.add(kind::parse(r#"video/mp4; codecs="avc1.64000d""#).unwrap());
        let a = source.add(kind::parse(r#"audio/mp4; codecs="mp4a.40.2""#).unwrap());
        let mut first = 0;
        for part in video.chunks(crumb.min(video.len())) {
            first += source.append(v, part.to_vec()).unwrap().first as u32;
        }
        assert!(!source.is_ready());
        for part in audio.chunks(crumb.min(audio.len())) {
            first += source.append(a, part.to_vec()).unwrap().first as u32;
        }
        assert_eq!((first, source.is_ready()), (2, true));
        near(&source.buffered_in(v), &[(0.0, 6.0)]);
        near(&source.buffered(), &[(0.0, 6.0)]);
        let playing = source.playing();
        let ((v, config), (a, sound)) = (playing.video.unwrap(), playing.audio.unwrap());
        assert_eq!((config.width, config.height), (320, 180));
        assert_eq!((sound.channels, sound.sample_rate), (1, 48_000));
        assert_eq!(read(&ffmpeg, &source, v, 0), 150);
        // From the key frame before: 2 to 6 seconds.
        assert_eq!(read(&ffmpeg, &source, v, SECOND * 5 / 2), 100);
        assert!(read(&ffmpeg, &source, a, 0) >= 281);
    }
}

#[test]
fn webm_whole_and_in_crumbs() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let file = webm(&ffmpeg);
    for crumb in [usize::MAX, 1000, 3] {
        let source = Source::default();
        let id = source.add(kind::parse("video/webm; codecs=\"vp9,opus\"").unwrap());
        for part in file.chunks(crumb.min(file.len())) {
            source.append(id, part.to_vec()).unwrap();
        }
        near(&source.buffered(), &[(0.0, 6.0)]);
        let playing = source.playing();
        assert_eq!(read(&ffmpeg, &source, playing.video.unwrap().0, 0), 150);
        assert!((250..=253).contains(&read(&ffmpeg, &source, playing.audio.unwrap().0, SECOND)));
    }
}

#[test]
fn another_quality_takes_over_from_where_it_is_appended() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let (low, high) = (h264(&ffmpeg, "low.mp4", "320x180"), h264(&ffmpeg, "high.mp4", "640x360"));
    let source = Source::default();
    let id = source.add(kind::parse(r#"video/mp4; codecs="avc1.64001e""#).unwrap());
    source.append(id, low).unwrap();
    let track = source.playing().video.unwrap().0;
    let mut cursor = source.seek(track, 0).unwrap();
    // The reader is 60 frames in when the better picture comes, from 3 s on.
    for _ in 0..60 {
        assert!(matches!(source.next(track, &mut cursor), Next::Frame(_)));
    }
    source.remove(id, 3.0, f64::INFINITY);
    source.append(id, high.clone()).unwrap();
    // Appended whole, it replaced everything: the reader starts again.
    near(&source.buffered(), &[(0.0, 6.0)]);
    assert!(matches!(source.next(track, &mut cursor), Next::Moved));
    let mut cursor = source.seek(track, cursor.end).unwrap();
    let Next::Frame(f) = source.next(track, &mut cursor) else { panic!("no frame") };
    assert_eq!((f.pts, f.config.width, f.key), (2 * SECOND, 640, true));
}

#[test]
fn removing_leaves_what_can_still_be_decoded() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let file = h264(&ffmpeg, "r.mp4", "320x180");
    let source = Source::default();
    let id = source.add(kind::parse(r#"video/mp4; codecs="avc1.64000d""#).unwrap());
    source.append(id, file.clone()).unwrap();
    source.remove(id, 1.5, 2.5);
    // The rest of the third second needed its key frame.
    near(&source.buffered(), &[(0.0, 1.5), (3.0, 6.0)]);
    let track = source.playing().video.unwrap().0;
    assert!(source.seek(track, 2 * SECOND).is_none());
    // And back in its place, only there.
    source.set_window(id, 1.0, 3.0);
    source.append(id, file).unwrap();
    near(&source.buffered(), &[(0.0, 6.0)]);
    assert_eq!(read(&ffmpeg, &source, track, 0), 150);
}

#[test]
fn offsets_and_sequences_move_the_frames() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let file = h264(&ffmpeg, "o.mp4", "320x180");
    let source = Source::default();
    let id = source.add(kind::parse(r#"video/mp4; codecs="avc1.64000d""#).unwrap());
    source.set_offset(id, 10.0);
    source.append(id, file.clone()).unwrap();
    near(&source.buffered(), &[(10.0, 16.0)]);
    source.set_sequence(id, true);
    source.append(id, file).unwrap();
    near(&source.buffered(), &[(10.0, 22.0)]);
    assert!((source.offset(id) - 16.0).abs() < 0.05);
}

#[test]
fn a_full_buffer_lets_the_past_go() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let file = h264(&ffmpeg, "f.mp4", "320x180");
    let source = Source::default();
    let id = source.add(kind::parse(r#"video/mp4; codecs="avc1.64000d""#).unwrap());
    for k in 0..20 {
        source.set_offset(id, k as f64 * 6.0);
        source.append(id, file.clone()).unwrap();
    }
    assert!(source.make_room(id, 1000, 60.0));
    near(&source.buffered(), &[(0.0, 120.0)]);
    let room = 150 * 1024 * 1024;
    let held = 20 * file.len();
    // Room for all but a third of what is held.
    assert!(source.make_room(id, room - held * 2 / 3, 60.0));
    let left = source.buffered();
    assert!(left[0].start > 30.0 && left[0].start <= 50.0 && left[0].end > 119.0, "{left:?}");
    assert!(!source.make_room(id, room, 60.0));
}

/// Bytes from any page: errors, never a panic.
#[test]
fn broken_bytes_are_errors() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let mut seed = 0x2545_f491u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    for (file, mime) in [
        (h264(&ffmpeg, "x.mp4", "64x64"), r#"video/mp4; codecs="avc1.64000d""#),
        (aac(&ffmpeg), r#"audio/mp4; codecs="mp4a.40.2""#),
        (webm(&ffmpeg), r#"video/webm; codecs="vp9,opus""#),
    ] {
        let kind = kind::parse(mime).unwrap();
        for round in 0..400 {
            let mut bad = file.clone();
            // The headers are where it hurts.
            let within = if round % 2 == 0 { 1500.min(bad.len()) } else { bad.len() };
            for _ in 0..1 + round % 8 {
                let at = next() % within;
                bad[at] = next() as u8;
            }
            bad.truncate(bad.len() - next() % 100);
            let source = Source::default();
            let id = source.add(kind);
            for part in bad.chunks(1 + next() % bad.len()) {
                if source.append(id, part.to_vec()).is_err() {
                    source.reset_parser(id);
                    break;
                }
            }
            source.remove(id, 1.0, 2.0);
            source.buffered();
            if let Some((track, _)) = source.playing().video
                && let Some(mut cursor) = source.seek(track, SECOND)
            {
                while matches!(source.next(track, &mut cursor), Next::Frame(_)) {}
            }
        }
    }
}
