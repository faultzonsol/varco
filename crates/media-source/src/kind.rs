//! What `MediaSource.isTypeSupported` answers: only what is really played.

use crate::Parser;
use crate::mp4::Mp4;
use crate::webm::Webm;

/// The largest picture taken: 4K, which a processor alone still decodes.
const WIDEST: u32 = 4096;
const TALLEST: u32 = 2304;

#[derive(Clone, Copy, Debug, serde::Deserialize, PartialEq, Eq, serde::Serialize)]
pub enum Container {
    Mp4,
    Webm,
}

/// A type that is played.
#[derive(Clone, Copy, Debug, serde::Deserialize, PartialEq, Eq, serde::Serialize)]
pub struct Kind {
    pub container: Container,
    pub video: bool,
    pub audio: bool,
}

impl Kind {
    pub fn parser(&self) -> Box<dyn Parser> {
        match self.container {
            Container::Mp4 => Box::new(Mp4::default()),
            Container::Webm => Box::new(Webm::default()),
        }
    }
}

/// `video/mp4; codecs="avc1.4d401f, mp4a.40.2"` → what it is, `None` when it
/// is not played (or, as other browsers have it, when it does not name its
/// codecs).
pub fn parse(mime: &str) -> Option<Kind> {
    let mut parts = split(mime);
    let essence = parts.next()?.trim().to_ascii_lowercase();
    let (container, allows_video) = match essence.as_str() {
        "video/mp4" => (Container::Mp4, true),
        "audio/mp4" => (Container::Mp4, false),
        "video/webm" => (Container::Webm, true),
        "audio/webm" => (Container::Webm, false),
        _ => return None,
    };
    let mut kind = Kind { container, video: false, audio: false };
    for part in parts {
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim();
        // Not in any standard, but video sites and Chrome's tests ask with them.
        match name.trim().to_ascii_lowercase().as_str() {
            "codecs" => {
                for codec in value.split(',').map(str::trim) {
                    if video(container, codec) && allows_video {
                        kind.video = true;
                    } else if audio(container, codec) {
                        kind.audio = true;
                    } else {
                        return None;
                    }
                }
            }
            "width" if !value.parse().is_ok_and(|w: u32| w <= WIDEST) => return None,
            "height" if !value.parse().is_ok_and(|h: u32| h <= TALLEST) => return None,
            "framerate" if !value.parse().is_ok_and(|f: f64| f > 0.0 && f <= 60.0) => return None,
            "channels" if !value.parse().is_ok_and(|c: u32| c <= 8) => return None,
            "eotf" if value != "bt709" => return None,
            "cryptoblockformat" | "experimental" | "tunnelmode" => return None,
            _ => {}
        }
    }
    (kind.video || kind.audio).then_some(kind)
}

/// The codec of a type's pictures, by FFmpeg's name, and their bits: what a graphics card is
/// asked for. `None` when it has none, or names none that a card knows.
pub fn pictures(mime: &str) -> Option<(&'static str, u32)> {
    let codecs = split(mime).skip(1).find_map(|part| {
        let (name, value) = part.split_once('=')?;
        name.trim().eq_ignore_ascii_case("codecs").then(|| value.trim().trim_matches('"').trim())
    })?;
    codecs.split(',').map(str::trim).find_map(|codec| {
        let mut parts = codec.split('.');
        let (name, profile) = (parts.next()?, parts.next().unwrap_or(""));
        // `vp09.00.51.08`, `av01.0.08M.08`: the bits come last.
        let bits = parts.nth(1).and_then(|bits| bits.parse().ok()).unwrap_or(8);
        match name {
            "avc1" | "avc3" => Some(("h264", 8)),
            "hvc1" | "hev1" => Some(("hevc", if profile == "2" { 10 } else { 8 })),
            "vp8" | "vp08" => Some(("vp8", 8)),
            "vp9" | "vp09" => Some(("vp9", bits)),
            "av01" => Some(("av1", bits)),
            _ => None,
        }
    })
}

/// On `;`, but not inside quotes.
fn split(mime: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    mime.split(move |c| {
        quoted ^= c == '"';
        c == ';' && !quoted
    })
}

fn video(container: Container, codec: &str) -> bool {
    let mut parts = codec.split('.');
    let name = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    let number = |i: usize| rest.get(i).and_then(|p| p.parse::<u32>().ok());
    match (container, name) {
        // Baseline to High: 8 bits, 4:2:0.
        (Container::Mp4, "avc1" | "avc3") => {
            let [level] = rest.as_slice() else {
                return false;
            };
            let bytes = level.len() == 6 && level.is_ascii();
            bytes
                && u32::from_str_radix(level, 16)
                    .is_ok_and(|v| matches!(v >> 16, 0x42 | 0x4d | 0x58 | 0x64) && (10..=52).contains(&(v & 0xff)))
        }
        (Container::Webm, "vp8" | "vp8.0" | "vp9" | "vp9.0") => rest.is_empty() || rest == ["0"],
        (Container::Webm, "vp08") => true,
        // Profile, level, bits; profiles 1 and 3 (4:4:4) and HDR's transfers
        // are left out.
        (_, "vp09") => {
            matches!(number(0), Some(0 | 2))
                && number(1).is_some_and(|l| l <= 52)
                && matches!(number(2), Some(8 | 10))
                && !matches!(number(5), Some(16 | 18))
        }
        (_, "av01") => {
            number(0) == Some(0)
                && rest.get(1).is_some_and(|l| {
                    l.len() == 3 && l[..2].parse::<u32>().is_ok_and(|l| l <= 13) && matches!(&l[2..], "M" | "H")
                })
                && matches!(number(2), Some(8 | 10))
                && !matches!(number(6), Some(16 | 18))
        }
        _ => false,
    }
}

fn audio(container: Container, codec: &str) -> bool {
    match container {
        Container::Mp4 => matches!(
            codec,
            "mp4a.40.2" | "mp4a.40.02" | "mp4a.40.5" | "mp4a.40.05" | "mp4a.40.29" | "mp4a.67" | "mp4a.69" | "mp4a.6B"
                | "mp4a.6b" | "mp3" | "opus" | "Opus" | "flac" | "fLaC"
        ),
        Container::Webm => matches!(codec, "opus" | "vorbis"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_names_its_pictures() {
        assert_eq!(pictures(r#"video/mp4; codecs="mp4a.40.2, avc1.4d401f""#), Some(("h264", 8)));
        assert_eq!(pictures(r#"video/webm; codecs="vp9""#), Some(("vp9", 8)));
        assert_eq!(pictures(r#"video/webm; codecs="vp09.02.51.10.01.09.16.09.00""#), Some(("vp9", 10)));
        assert_eq!(pictures("video/mp4; codecs=av01.0.08M.08"), Some(("av1", 8)));
        assert_eq!(pictures(r#"audio/webm; codecs="opus""#), None);
        assert_eq!(pictures(r#"video/mp4; codecs="hvc1.2.4.L93.B0""#), Some(("hevc", 10)));
        assert_eq!(pictures("video/mp4"), None);
    }

    #[test]
    fn only_what_is_played_is_supported() {
        for yes in [
            r#"video/mp4; codecs="avc1.4d401f""#,
            r#"video/mp4; codecs="avc1.64002a, mp4a.40.2""#,
            r#"audio/mp4;codecs="mp4a.40.2""#,
            r#"video/webm; codecs="vp9"; width=1920; height=1080; framerate=30; bitrate=2000000"#,
            r#"video/webm; codecs="vp09.00.51.08.01.01.01.01.00""#,
            r#"video/mp4; codecs="av01.0.08M.08""#,
            r#"audio/webm; codecs="opus""#,
            "video/webm;codecs=vp8,vorbis",
        ] {
            assert!(parse(yes).is_some(), "{yes}");
        }
        for no in [
            "",
            "video/mp4",
            "video/mp4; codecs=\"\"",
            r#"video/mp4; codecs="hvc1.1.6.L93.B0""#,
            r#"video/mp4; codecs="avc1.6e0033""#,
            r#"video/mp4; codecs="avc1.nope""#,
            r#"video/mp4; codecs="avc1.4d401f, ec-3""#,
            r#"audio/mp4; codecs="avc1.4d401f""#,
            r#"video/webm; codecs="avc1.4d401f""#,
            r#"video/webm; codecs="vp9"; width=99999"#,
            r#"video/webm; codecs="vp9"; framerate=9999"#,
            r#"video/webm; codecs="vp9"; eotf=smpte2084"#,
            r#"video/webm; codecs="vp09.02.51.10.01.09.16.09.00""#,
            r#"video/mp4; codecs="av01.0.99M.08""#,
            r#"audio/webm; codecs="opus"; channels=99"#,
            r#"video/mp2t; codecs="avc1.4d401f""#,
            "application/vnd.apple.mpegurl",
        ] {
            assert_eq!(parse(no), None, "{no}");
        }
        let muxed = parse(r#"video/mp4; codecs="avc1.64002a, mp4a.40.2""#).unwrap();
        assert!(muxed.video && muxed.audio);
    }
}
