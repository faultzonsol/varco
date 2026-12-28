//! Clip in device pixels and publish the tiles which changed since the previous frame.

use ab_glyph::{ScaleFont, point};

use super::layout::{Fonts, Layout, Paint};
use crate::{Frame, Picture, TILE, TabId, Tile};

impl Layout {
    pub fn draw(&self, fonts: &Fonts, tab: TabId, size: (u32, u32), scale: f32, scroll: f32, last: &mut Picture) -> Frame {
        let (width, height) = size;
        let [b, g, r] = self.background;
        let mut pixels = [b, g, r, 255].repeat(width as usize * height as usize);
        let horizontal = |x: f32| (x * scale).round().clamp(0.0, width as f32) as usize;
        let vertical = |y: f32| ((y - scroll) * scale).round().clamp(0.0, height as f32) as usize;
        for item in &self.items {
            match item {
                Paint::Block { bounds, background: Some([b, g, r]) } => {
                    let left = horizontal(bounds.x);
                    let right = horizontal(bounds.x + bounds.width);
                    let top = vertical(bounds.y);
                    let bottom = vertical(bounds.y + bounds.height);
                    if left == right || top == bottom {
                        continue;
                    }
                    let row = [*b, *g, *r, 255].repeat(right - left);
                    for y in top..bottom {
                        let start = (y * width as usize + left) * 4;
                        pixels[start..start + row.len()].copy_from_slice(&row);
                    }
                }
                Paint::Block { background: None, .. } => {}
                Paint::Text { x, baseline, text, style } => {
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
