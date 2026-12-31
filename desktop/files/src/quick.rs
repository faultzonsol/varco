//! What is inside a file, without opening it: the quick look and the small pictures of the grid.

use crate::folder::{Item, weigh};
use gpui_kit::{RenderImage, SharedString};
use image::{Frame, RgbaImage};
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use varco_documents::archive::{self, Entry};
use varco_documents::{Kind, choose::program, pdf, picture, preview, transfer::{display_name, plain}};

const TEXT: usize = 256 * 1024;
const LISTED: usize = 500;
pub const TILE: u32 = 384;

pub type Image = Arc<RenderImage>;

pub enum Content {
    Loading,
    Text { text: SharedString, whole: bool },
    /// Drawn as Markdown.
    Rich(SharedString),
    Picture(Image, Option<(u32, u32)>),
    /// The toolkit draws these itself, sharp at any size.
    Vector,
    Folder { bytes: u64, files: u64 },
    Archive { rows: Vec<Row>, more: bool },
    /// Nothing to show, and why.
    Nothing(SharedString),
}

/// One line of what is in an archive.
#[derive(Debug, PartialEq)]
pub struct Row {
    pub deep: usize,
    pub name: String,
    pub folder: bool,
    pub bytes: Option<u64>,
}

/// Each folder with what is in it below, also those that the archive does not name.
fn tree(entries: Vec<Entry>) -> Vec<Row> {
    let mut all: BTreeMap<PathBuf, (bool, Option<u64>)> = BTreeMap::new();
    for entry in entries {
        for dir in entry.path.ancestors().skip(1).filter(|dir| !dir.as_os_str().is_empty()) { all.insert(dir.to_owned(), (true, None)); }
        all.entry(entry.path).or_insert((entry.folder, entry.bytes));
    }
    all.into_iter().map(|(path, (folder, bytes))| Row { deep: path.components().count() - 1, name: display_name(&path), folder, bytes }).collect()
}

/// The beginning of a text file. `Ok(None)`: it is not text.
pub fn read_text(path: &Path, most: usize) -> io::Result<Option<(String, bool)>> {
    // Neither a pipe nor a device may stop the worker, not even one put there in between.
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
    if !file.metadata()?.is_file() { return Ok(None) }
    let mut bytes = Vec::new();
    file.take(most as u64 + 1).read_to_end(&mut bytes)?;
    let whole = bytes.len() <= most;
    bytes.truncate(most);
    if let Err(error) = std::str::from_utf8(&bytes) {
        // Cut in the middle of a character.
        if whole || error.error_len().is_some() { return Ok(None) }
        bytes.truncate(error.valid_up_to());
    }
    Ok(String::from_utf8(bytes).ok().filter(|text| !text.contains('\0')).map(|text| (text, whole)))
}

fn drawn(picture: picture::Picture) -> (Image, Option<(u32, u32)>) {
    (Arc::new(RenderImage::new(picture.frames)), Some((picture.width, picture.height)))
}

fn one(pixels: RgbaImage) -> Image {
    Arc::new(RenderImage::new(vec![Frame::new(pixels)]))
}

fn first_page(path: &Path, width: u32) -> Option<RgbaImage> {
    let book = pdf::Book::open(fs::read(path).ok()?).ok()?;
    let page = book.page(&pdf::RenderCache::new(), 0, width)?;
    RgbaImage::from_raw(page.width, page.height, page.bgra)
}

/// One picture from a video, a little after its start: many begin in black.
fn still(path: &Path, width: u32) -> Option<RgbaImage> {
    let scale = format!("scale='min({width},iw)':-2");
    let mut address = std::ffi::OsString::from("file:");
    address.push(path);
    for start in ["2", "0"] {
        let out = program("ffmpeg").args(["-v", "error", "-nostdin", "-protocol_whitelist", "file,pipe", "-ss", start, "-i"]).arg(&address)
            .args(["-frames:v", "1", "-vf", &scale, "-c:v", "png", "-f", "image2pipe", "-"])
            .stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        if let Ok(picture) = image::load_from_memory_with_format(&out.stdout, image::ImageFormat::Png) {
            let mut pixels = picture.into_rgba8();
            for pixel in pixels.chunks_exact_mut(4) { pixel.swap(0, 2) }
            return Some(pixels);
        }
    }
    None
}

pub fn vector(item: &Item) -> bool {
    item.name.to_ascii_lowercase().ends_with(".svg")
}

pub fn look(item: &Item, stop: &AtomicBool) -> Content {
    let path = &item.path;
    if item.folder {
        let (bytes, files) = weigh(path, stop);
        return Content::Folder { bytes, files };
    }
    if item.bytes.is_none() { return Content::Nothing(if item.link { "What this link points to is not there" } else { "This is not a regular file" }.into()) }
    if item.archive() {
        return archive::list(path, LISTED, stop).map_or_else(|e| Content::Nothing(format!("It cannot be opened: {}", plain(&e)).into()), |found| Content::Archive { rows: tree(found.entries), more: found.more });
    }
    match item.kind() {
        Some(Kind::Image) if vector(item) => return Content::Vector,
        Some(Kind::Image) => return picture::open(path, 2048, true).map(drawn).map_or(Content::Nothing("This picture cannot be read".into()), |(image, size)| Content::Picture(image, size)),
        Some(Kind::Pdf) => return first_page(path, 1200).map_or(Content::Nothing("This PDF cannot be read".into()), |page| Content::Picture(one(page), None)),
        Some(Kind::Video) => return still(path, 1280).map_or(Content::Nothing("Press Enter to play it".into()), |frame| Content::Picture(one(frame), None)),
        Some(Kind::Audio) => return Content::Nothing("Press Enter to play it".into()),
        _ => {}
    }
    match read_text(path, TEXT) {
        Ok(Some((text, whole))) => match item.kind() {
            Some(kind) if kind.rendered() && whole => match preview(kind, &text) {
                Ok(rich) => Content::Rich(rich.into()),
                Err(_) => Content::Text { text: text.into(), whole },
            },
            _ if text.is_empty() => Content::Nothing("This file is empty".into()),
            _ => Content::Text { text: text.into(), whole },
        },
        Ok(None) => Content::Nothing("There is no preview for this kind of file".into()),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Content::Nothing("You do not have permission to read it".into()),
        Err(_) => Content::Nothing("This file cannot be read".into()),
    }
}

/// For a tile of the grid. A very large file is left with its icon.
/// For the grid, where a picture is three wide and two high. One that lies nearly so fills it; a standing
/// one, or a very wide one, stays whole.
pub fn small(item: &Item) -> Option<Image> {
    let bytes = item.bytes?;
    let pixels = match item.kind()? {
        Kind::Image if bytes <= 60 << 20 && !vector(item) => picture::open(&item.path, TILE, false).ok()?.frames.into_iter().next()?.into_buffer(),
        Kind::Pdf if bytes <= 30 << 20 => return first_page(&item.path, TILE).map(one),
        Kind::Video => still(&item.path, TILE)?,
        _ => return None,
    };
    Some(one(filling(pixels)))
}

fn filling(pixels: RgbaImage) -> RgbaImage {
    let (w, h) = pixels.dimensions();
    if w * 10 < h * 12 || w * 10 > h * 22 { return pixels }
    let (wide, high) = if w * 2 > h * 3 { (h * 3 / 2, h) } else { (w, w * 2 / 3) };
    if wide == 0 || high == 0 { return pixels }
    image::imageops::crop_imm(&pixels, (w - wide) / 2, (h - high) / 2, wide, high).to_image()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_in_an_archive_is_shown_as_folders() {
        let entry = |path: &str, bytes| Entry { path: path.into(), folder: false, bytes: Some(bytes) };
        let row = |deep, name: &str, bytes: Option<u64>| Row { deep, name: name.into(), folder: bytes.is_none(), bytes };
        let rows = tree(vec![entry("b/two/x", 3), entry("a", 1), entry("b/one", 2)]);
        assert_eq!(rows, [row(0, "a", Some(1)), row(0, "b", None), row(1, "one", Some(2)), row(1, "two", None), row(2, "x", Some(3))]);
    }

    #[test]
    fn text_is_cut_between_characters_and_the_rest_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("text");
        fs::write(&file, "aaa🌙").unwrap();
        assert_eq!(read_text(&file, 5).unwrap(), Some(("aaa".into(), false)));
        assert_eq!(read_text(&file, 7).unwrap(), Some(("aaa🌙".into(), true)));
        for bytes in [&[0u8, 1][..], &[0xfe, 0xff], &[0xe2, 0x82]] {
            fs::write(&file, bytes).unwrap();
            assert_eq!(read_text(&file, 100).unwrap(), None);
        }
        assert!(std::process::Command::new("mkfifo").arg(tmp.path().join("pipe")).status().unwrap().success());
        assert_eq!(read_text(&tmp.path().join("pipe"), 100).unwrap(), None);
    }
}
