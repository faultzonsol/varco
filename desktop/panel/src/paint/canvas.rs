//! Small antialiased primitives for a little-endian ARGB8888 Wayland buffer.
use ab_glyph::{Font, FontRef, ScaleFont, point};

pub(super) fn color(rgb: u32) -> [u8; 4] {
    (rgb | 0xff000000).to_le_bytes()
}

pub(super) struct Canvas<'a> {
    pixels: &'a mut [u8],
    width: i32,
    height: i32,
    font: FontRef<'static>,
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u8], width: i32, height: i32) -> Self {
        let font = FontRef::try_from_slice(include_bytes!("../../../../crates/ui/assets/fonts/Inter-Medium.ttf")).unwrap();
        Self { pixels, width, height, font }
    }

    pub fn pixel(&mut self, x: i32, y: i32, ink: u32, opacity: f32) {
        if !(0..self.width).contains(&x) || !(0..self.height).contains(&y) { return }
        let offset = 4 * (y as usize * self.width as usize + x as usize);
        let Some(dest) = self.pixels.get_mut(offset..offset + 3) else { return };
        for (c, src) in dest.iter_mut().zip(color(ink)) {
            *c = (*c as f32 * (1. - opacity) + src as f32 * opacity).round() as u8;
        }
    }

    pub fn rect(&mut self, left: i32, top: i32, w: i32, h: i32, radius: i32, ink: u32) {
        self.tint((left, top, w, h), radius, ink, 1.);
    }

    pub fn tint(&mut self, (left, top, w, h): (i32, i32, i32, i32), radius: i32, ink: u32, opacity: f32) {
        let r = radius.min((w.min(h) - 1) / 2);
        for y in 0..h {
            for x in 0..w {
                let dx = x - x.clamp(r, w - r - 1);
                let dy = y - y.clamp(r, h - r - 1);
                let coverage = (r as f32 + 1. - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0., 1.);
                self.pixel(x + left, y + top, ink, opacity * coverage);
            }
        }
    }

    pub fn label(&mut self, text: &str, center: i32, y: i32, available: i32, size: f32, ink: u32) {
        self.text(text, (center, y), available, size, ink, true);
    }

    pub fn left_label(&mut self, text: &str, left: i32, y: i32, available: i32, size: f32, ink: u32) {
        self.text(text, (left, y), available, size, ink, false);
    }

    pub fn message(&mut self, text: &str, x: i32, available: i32, ink: u32) {
        let font = self.font.as_scaled(14.5);
        let mut width = 0.;
        let mut split = 0;
        for (i, c) in text.char_indices() {
            if c.is_whitespace() { split = i }
            width += font.h_advance(font.glyph_id(c));
            if width > available as f32 {
                if split == 0 { split = i }
                self.left_label(&text[..split], x, 17, available, 14.5, ink);
                self.left_label(text[split..].trim_start(), x, 35, available, 14.5, ink);
                return;
            }
        }
        self.left_label(text, x, 26, available, 14.5, ink);
    }

    fn text(&mut self, text: &str, (x, y): (i32, i32), available: i32, size: f32, ink: u32, centered: bool) {
        if available < size as i32 { return }
        let font = self.font.clone();
        let scaled = font.as_scaled(size);
        let mut glyphs = Vec::new();
        let mut width = 0.;
        let limit = available as f32;
        for c in text.chars().filter(|c| !c.is_control()) {
            let id = scaled.glyph_id(c);
            if width + scaled.h_advance(id) > limit {
                let dots = scaled.glyph_id('…');
                while width + scaled.h_advance(dots) > limit {
                    let Some((_, offset)) = glyphs.pop() else { return };
                    width = offset;
                }
                glyphs.push((dots, width));
                width += scaled.h_advance(dots);
                break;
            }
            glyphs.push((id, width));
            width += scaled.h_advance(id);
        }
        let left = x as f32 - if centered { width * 0.5 } else { 0. };
        let baseline = y as f32 + (scaled.ascent() + scaled.descent()) * 0.5;
        for (id, offset) in glyphs {
            let glyph = id.with_scale_and_position(size, point(left + offset, baseline.round()));
            if let Some(outline) = font.outline_glyph(glyph) {
                let bounds = outline.px_bounds();
                outline.draw(|x, y, a| self.pixel(bounds.min.x as i32 + x as i32, bounds.min.y as i32 + y as i32, ink, a));
            }
        }
    }
}
