//! Pictures from files, upright and no larger than asked, as frames in the order of colours that the
//! windows draw. Call it on a worker thread.

use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
use image::{AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

pub struct Picture {
    pub frames: Vec<Frame>,
    /// Of the file, upright.
    pub width: u32,
    pub height: u32,
}

/// What all the frames of an animation may take. A longer one shows its beginning.
const ANIMATION: usize = 256 << 20;

/// `most` limits both sides; `animate` keeps the frames after the first.
pub fn open(path: &Path, most: u32, animate: bool) -> Result<Picture, String> {
    let reader = || {
        // A pipe would never answer.
        if !std::fs::metadata(path)?.is_file() { return Err(std::io::Error::other("it is not a file")) }
        ImageReader::open(path)?.with_guessed_format()
    };
    let mut first = reader().map_err(|e| e.to_string())?;
    let format = first.format();
    if animate && matches!(format, Some(ImageFormat::Gif | ImageFormat::WebP)) {
        let file = || File::open(path).map(BufReader::new).map_err(|e| e.to_string());
        let limits = Limits::default();
        let (width, height, frames) = if format == Some(ImageFormat::Gif) {
            let mut decoder = GifDecoder::new(file()?).map_err(|e| e.to_string())?;
            decoder.set_limits(limits).map_err(|e| e.to_string())?;
            let (w, h) = decoder.dimensions();
            (w, h, Some(decoder.into_frames()))
        } else {
            let mut decoder = WebPDecoder::new(file()?).map_err(|e| e.to_string())?;
            decoder.set_limits(limits).map_err(|e| e.to_string())?;
            let (w, h) = decoder.dimensions();
            (w, h, decoder.has_animation().then(|| decoder.into_frames()))
        };
        if let Some(frames) = frames {
            let mut out = Vec::new();
            let mut size = 0;
            for frame in frames.map_while(Result::ok) {
                let delay = frame.delay();
                let picture = fit(DynamicImage::from(frame.into_buffer()), most);
                size += picture.as_bytes().len();
                if !out.is_empty() && size > ANIMATION { break }
                out.push(Frame::from_parts(bgra(picture), 0, 0, delay));
            }
            if !out.is_empty() { return Ok(Picture { frames: out, width, height }) }
        }
    }
    first.limits(Limits::default());
    let mut decoder = first.into_decoder().map_err(|e| e.to_string())?;
    let turn = decoder.orientation().map_err(|e| e.to_string())?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    picture.apply_orientation(turn);
    let (width, height) = (picture.width(), picture.height());
    Ok(Picture { frames: vec![Frame::new(bgra(fit(picture, most)))], width, height })
}

fn fit(picture: DynamicImage, most: u32) -> DynamicImage {
    if picture.width() <= most && picture.height() <= most { picture }
    // The fast one is enough for a tile; what is looked at gets the better one.
    else if most <= 512 { picture.thumbnail(most, most) }
    else { picture.resize(most, most, image::imageops::FilterType::Triangle) }
}

fn bgra(picture: DynamicImage) -> image::RgbaImage {
    let mut pixels = picture.into_rgba8();
    for pixel in pixels.chunks_exact_mut(4) { pixel.swap(0, 2) }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn a_picture_is_upright_and_fits() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("named wrongly.jpg");
        RgbaImage::from_pixel(400, 200, Rgba([200, 100, 50, 255])).save_with_format(&path, ImageFormat::Png).unwrap();
        let picture = open(&path, 100, true).unwrap();
        assert_eq!((picture.width, picture.height), (400, 200));
        assert_eq!(picture.frames[0].buffer().dimensions(), (100, 50));
        assert_eq!(picture.frames[0].buffer().get_pixel(0, 0).0, [50, 100, 200, 255]);

        // The smallest EXIF that says: turn it a quarter to the right.
        let mut jpeg = Vec::new();
        DynamicImage::from(RgbaImage::new(40, 20)).to_rgb8().write_to(&mut std::io::Cursor::new(&mut jpeg), ImageFormat::Jpeg).unwrap();
        let exif = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        jpeg.splice(2..2, exif.iter().copied());
        std::fs::write(&path, jpeg).unwrap();
        let picture = open(&path, 100, false).unwrap();
        assert_eq!((picture.width, picture.height), (20, 40));
        std::fs::write(&path, "no picture").unwrap();
        assert!(open(&path, 100, true).is_err());
    }

    #[test]
    fn an_animation_keeps_its_frames_and_their_time() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.gif");
        let mut encoder = image::codecs::gif::GifEncoder::new(File::create(&path).unwrap());
        let delay = image::Delay::from_numer_denom_ms(120, 1);
        encoder.encode_frames((0..3).map(|n| Frame::from_parts(RgbaImage::from_pixel(8, 8, Rgba([n * 80, 0, 0, 255])), 0, 0, delay))).unwrap();
        drop(encoder);
        let picture = open(&path, 100, true).unwrap();
        assert_eq!(picture.frames.len(), 3);
        assert_eq!(picture.frames[1].delay().numer_denom_ms(), (120, 1));
        assert_eq!(open(&path, 100, false).unwrap().frames.len(), 1);
    }
}
