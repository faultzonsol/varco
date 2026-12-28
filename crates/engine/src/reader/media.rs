//! Only the closed helper interprets compressed images. The browser accepts one
//! fixed-format frame with a checked size, never codec metadata or file paths.

use std::io::{self, Cursor, Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::native::Raster;

pub(super) const DECODE: &str = "--varco-decode-image";
pub(super) const MAX_INPUT: usize = 3 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 8 * 1024 * 1024;
const MAX_DECODED: u64 = 48 * 1024 * 1024;
const WIDTH: u32 = 1600;
const HEIGHT: u32 = 1200;
const MAGIC: [u8; 4] = *b"VRG1";

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid or oversized image")
}

// The child writes VRG1, width and height in little endian, then tightly
// packed RGBA8 rows. Check both axes before allocating the parent buffer.
fn read_frame(mut input: impl Read) -> io::Result<Raster> {
    let mut word = [0; 4];
    input.read_exact(&mut word)?;
    if word != MAGIC { return Err(invalid()) }
    input.read_exact(&mut word)?;
    let width = u32::from_le_bytes(word);
    input.read_exact(&mut word)?;
    let height = u32::from_le_bytes(word);
    if !(1..=WIDTH).contains(&width) || !(1..=HEIGHT).contains(&height) {
        return Err(invalid());
    }
    let mut image = Raster { width, height, rgba: vec![0; (width * height * 4) as usize] };
    input.read_exact(&mut image.rgba)?;
    if input.read(&mut [0])? != 0 || !image.valid() {
        return Err(invalid());
    }
    Ok(image)
}

pub(super) fn decode(bytes: &[u8]) -> io::Result<Raster> {
    if bytes.is_empty() || bytes.len() > MAX_INPUT { return Err(invalid()) }
    let mut child = Command::new(std::env::current_exe()?).arg(DECODE)
        .env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let result = (|| {
        // Close stdin before reading the frame. The child reads until EOF.
        child.stdin.take().unwrap().write_all(bytes)?;
        read_frame(child.stdout.take().unwrap())
    })();
    if result.is_err() { let _ = child.kill(); }
    if !child.wait()?.success() { return Err(invalid()) }
    result
}

pub(super) fn decode_process() {
    varco_closed::let_go();
    // The filter applies to the watchdog too. A timeout ends the process
    // immediately, so the parent sees an incomplete frame or no frame.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(8));
        varco_closed::end();
    });
    if varco_closed::close().is_err() { std::process::exit(1) }
    if convert(io::stdin().lock(), io::stdout().lock()).is_err() { std::process::exit(1) }
}

fn convert(input: impl Read, mut output: impl Write) -> io::Result<()> {
    let mut bytes = Vec::new();
    input.take(MAX_INPUT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_INPUT { return Err(invalid()) }
    let format = image::guess_format(&bytes).map_err(|_| invalid())?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP) {
        return Err(invalid());
    }

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(64 * 1024 * 1024);
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|_| invalid())?;
    // The codec allocation budget is advisory. Independently bound pixels
    // and storage (including 16-bit channels) before allocating a full image.
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > MAX_PIXELS || decoder.total_bytes() > MAX_DECODED {
        return Err(invalid());
    }
    let image = DynamicImage::from_decoder(decoder).map_err(|_| invalid())?;
    let image = if width > WIDTH || height > HEIGHT {
        image.thumbnail(WIDTH, HEIGHT)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    output.write_all(&MAGIC)?;
    output.write_all(&rgba.width().to_le_bytes())?;
    output.write_all(&rgba.height().to_le_bytes())?;
    output.write_all(rgba.as_raw())?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    fn encoded(image: DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    fn round_trip(bytes: &[u8]) -> Raster {
        let mut frame = Vec::new();
        convert(bytes, &mut frame).unwrap();
        read_frame(frame.as_slice()).unwrap()
    }

    #[test]
    fn png_and_webp_preserve_straight_alpha_and_jpeg_is_opaque() {
        let color = [211, 47, 19, 128];
        for format in [ImageFormat::Png, ImageFormat::WebP] {
            let image = RgbaImage::from_pixel(3, 2, Rgba(color));
            let raster = round_trip(&encoded(image.into(), format));
            assert_eq!((raster.width, raster.height), (3, 2));
            assert_eq!(raster.rgba, color.repeat(6));
        }
        let image = RgbImage::from_pixel(3, 2, Rgb([50, 50, 50]));
        let raster = round_trip(&encoded(image.into(), ImageFormat::Jpeg));
        assert_eq!((raster.width, raster.height), (3, 2));
        assert!(raster.rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn shrinks_only_oversized_axes_and_preserves_aspect_ratio() {
        for (w, h, expected) in [(3200, 20, (1600, 10)), (10, 2400, (5, 1200)), (3, 2, (3, 2))] {
            let raster = round_trip(&encoded(DynamicImage::new_rgb8(w, h), ImageFormat::Png));
            assert_eq!((raster.width, raster.height), expected);
        }
    }

    #[test]
    fn invalid_or_excessive_inputs_produce_no_frame() {
        let wide = encoded(DynamicImage::new_luma8(MAX_SIDE + 1, 1), ImageFormat::Png);
        let many_pixels = encoded(DynamicImage::new_luma8(4096, 2049), ImageFormat::Png);
        let mut frame = Vec::new();
        for bytes in [&b"<svg/>"[..], b"GIF89a", b"\x89PNG\r\n\x1a\n", &wide, &many_pixels] {
            assert!(convert(bytes, &mut frame).is_err());
        }
        assert!(convert(io::repeat(0), &mut frame).is_err());
        assert!(frame.is_empty());
        assert!(decode(&[]).is_err());
        assert!(decode(&vec![0; MAX_INPUT + 1]).is_err());
    }

    #[test]
    fn parent_rejects_bad_headers_dimensions_truncation_and_trailing_data() {
        let packet = |w: u32, h: u32| {
            [MAGIC, w.to_le_bytes(), h.to_le_bytes(), [9, 8, 7, 6]].concat()
        };
        for (w, h) in [(0, 1), (1, 0), (WIDTH + 1, 1), (1, HEIGHT + 1), (u32::MAX, u32::MAX)] {
            assert!(read_frame(packet(w, h).as_slice()).is_err());
        }
        let mut frame = packet(1, 1);
        assert_eq!(read_frame(frame.as_slice()).unwrap().rgba, [9, 8, 7, 6]);
        for end in 0..frame.len() {
            assert!(read_frame(&frame[..end]).is_err());
        }
        frame.push(0);
        assert!(read_frame(frame.as_slice()).is_err());
        frame[0] = 0;
        assert!(read_frame(&frame[..16]).is_err());
    }
}
