//! Clip in device pixels and publish the tiles which changed since the previous frame.

use ab_glyph::{ScaleFont, point};

use super::Raster;
use super::layout::{Fonts, Layout, Paint};
use crate::{Frame, Picture, TILE, TabId, Tile};

impl Layout {
    pub fn draw(&self, (fonts, images): (&Fonts, &[Raster]), tab: TabId, size: (u32, u32), scale: f32, scroll: f32, last: &mut Picture) -> Frame {
        let (width, height) = size;
        let [b, g, r] = self.background;
        let mut pixels = [b, g, r, 255].repeat(width as usize * height as usize);
        let horizontal = |x: f32| (x * scale).round().clamp(0.0, width as f32) as usize;
        let vertical = |y: f32| ((y - scroll) * scale).round().clamp(0.0, height as f32) as usize;
        for item in &self.items {
            if let Paint::Image { index, bounds, clip, pixelated } = item {
                let Some(image) = images.get(*index).filter(|image| image.valid()) else { continue };
                let (left, right) = (horizontal(clip.x), horizontal(clip.x + clip.width));
                let (top, bottom) = (vertical(clip.y), vertical(clip.y + clip.height));
                if left >= right || top >= bottom { continue }
                // Coordinates refer to the full destination, even when only a
                // sliver survives the viewport or a containing block's clip.
                let xs = samples(left..right, bounds.x * scale, bounds.width * scale, image.width, *pixelated);
                let ys = samples(top..bottom, (bounds.y - scroll) * scale, bounds.height * scale, image.height, *pixelated);
                for (y, sy) in (top..bottom).zip(ys) {
                    let start = (y * width as usize + left) * 4;
                    let row = &mut pixels[start..start + (right - left) * 4];
                    for (dst, sx) in row.as_chunks_mut::<4>().0.iter_mut().zip(&xs) {
                        blend(dst, image, *sx, sy);
                    }
                }
                continue;
            }
            let rect = match item {
                Paint::Block { bounds, background: Some(color) } => Some((bounds.x, bounds.y, bounds.width, bounds.height, *color)),
                Paint::Rect { x, y, width, height, color } => Some((*x, *y, *width, *height, *color)),
                _ => None,
            };
            if let Some((x, y, w, h, [b, g, r])) = rect {
                let (left, right) = (horizontal(x), horizontal(x + w));
                let (top, bottom) = (vertical(y), vertical(y + h));
                if left >= right || top >= bottom { continue }
                let row = [b, g, r, 255].repeat(right - left);
                for y in top..bottom {
                    let start = (y * width as usize + left) * 4;
                    pixels[start..start + row.len()].copy_from_slice(&row);
                }
            } else if let Paint::Text { x, baseline, text, style, .. } = item {
                let mut at = point(x * scale, (baseline - scroll) * scale);
                let font = fonts.scaled(*style, scale);
                if at.y < -font.height() || at.y > height as f32 + font.height() {
                    continue;
                }
                for c in text.chars() {
                    if at.x > width as f32 {
                        break;
                    }
                    let id = font.glyph_id(c);
                    let glyph = id.with_scale_and_position(font.scale(), at);
                    at.x += font.h_advance(id);
                    let Some(outline) = font.outline_glyph(glyph) else { continue };
                    let corner = outline.px_bounds().min;
                    outline.draw(|x, y, coverage| {
                        let x = corner.x as i32 + x as i32;
                        let y = corner.y as i32 + y as i32;
                        if !(0..width as i32).contains(&x) || !(0..height as i32).contains(&y) {
                            return;
                        }
                        let at = (y as usize * width as usize + x as usize) * 4;
                        for (old, new) in pixels[at..at + 3].iter_mut().zip(style.color) {
                            *old = (*old as f32 + (new as f32 - *old as f32) * coverage).round() as u8;
                        }
                    });
                }
            }
        }

        let mut tiles = Vec::new();
        let same_size = (last.width, last.height) == size;
        for y in (0..height).step_by(TILE as usize) {
            for x in (0..width).step_by(TILE as usize) {
                let w = TILE.min(width - x);
                let h = TILE.min(height - y);
                let rows = (y..y + h).map(|row| {
                    let start = (row * width + x) as usize * 4;
                    start..start + w as usize * 4
                });
                if same_size && rows.clone().all(|row| last.bgra[row.clone()] == pixels[row]) {
                    continue;
                }
                let mut bgra = Vec::with_capacity((w * h * 4) as usize);
                for row in rows {
                    bgra.extend_from_slice(&pixels[row]);
                }
                tiles.push(Tile { x, y, width: w, height: h, bgra });
            }
        }
        *last = Picture { width, height, bgra: pixels };
        Frame { tab, width, height, moving: None, tiles }
    }
}

#[derive(Clone, Copy)]
struct Sample {
    a: usize,
    b: usize,
    fraction: f32,
}

fn samples(range: std::ops::Range<usize>, origin: f32, extent: f32, count: u32, pixelated: bool) -> Vec<Sample> {
    let last = (count - 1) as usize;
    let step = count as f32 / extent;
    range.map(|pixel| {
        let center = (pixel as f32 + 0.5 - origin) * step;
        let coord = if pixelated { center.floor() } else { center - 0.5 };
        let coord = coord.clamp(0., last as f32);
        let a = coord as usize;
        Sample { a, b: (a + 1).min(last), fraction: coord - a as f32 }
    }).collect()
}

/// Bilinear resampling in premultiplied RGBA prevents fully transparent colors
/// from bleeding into their neighbors. The frame underneath is opaque BGRA.
fn blend(dst: &mut [u8; 4], image: &Raster, x: Sample, y: Sample) {
    let pixel = |x, y| {
        let start = (y * image.width as usize + x) * 4;
        &image.rgba[start..start + 4]
    };
    let first = pixel(x.a, y.a);
    if x.fraction == 0. && y.fraction == 0. {
        let alpha = u32::from(first[3]);
        if alpha == 0 { return }
        if alpha == 255 {
            dst[..3].copy_from_slice(&[first[2], first[1], first[0]]);
            return;
        }
        for i in 0..3 {
            dst[i] = ((first[2 - i] as u32 * alpha + dst[i] as u32 * (255 - alpha) + 127) / 255) as u8;
        }
        return;
    }
    let (u, v) = (x.fraction, y.fraction);
    let mut alpha = 0.;
    let mut color = [0.; 3];
    for (sample, weight) in [
        (first, (1. - u) * (1. - v)), (pixel(x.b, y.a), u * (1. - v)),
        (pixel(x.a, y.b), (1. - u) * v), (pixel(x.b, y.b), u * v),
    ] {
        let a = weight * sample[3] as f32 / 255.;
        alpha += a;
        for i in 0..3 {
            color[i] += sample[2 - i] as f32 * a;
        }
    }
    for i in 0..3 {
        dst[i] = (color[i] + (1. - alpha) * dst[i] as f32).round() as u8;
    }
}
