//! Small antialiased primitives for a little-endian ARGB8888 Wayland buffer. The lock screen draws
//! by itself: it must come up when nothing else does.
use ab_glyph::{Font, FontRef, ScaleFont, point};

/// Left, top, width and height.
pub(crate) type Place = (f32, f32, f32, f32);

pub(crate) struct Canvas<'a> {
    pixels: &'a mut [u8],
    width: i32,
    height: i32,
    /// Pixels in a point of the display.
    scale: f32,
    regular: FontRef<'static>,
    medium: FontRef<'static>,
}

impl<'a> Canvas<'a> {
    /// What is drawn is measured in points: `scale` pixels each.
    pub fn new(pixels: &'a mut [u8], (width, height): (i32, i32), scale: f32) -> Self {
        let font = |bytes| FontRef::try_from_slice(bytes).unwrap();
        Self {
            pixels, width, height, scale,
            regular: font(include_bytes!("../../../crates/ui/assets/fonts/Inter-Regular.ttf")),
            medium: font(include_bytes!("../../../crates/ui/assets/fonts/Inter-Medium.ttf")),
        }
    }

    fn pixel(&mut self, x: i32, y: i32, ink: u32, opacity: f32) {
        if opacity <= 0. || !(0..self.width).contains(&x) || !(0..self.height).contains(&y) { return }
        let offset = 4 * (y as usize * self.width as usize + x as usize);
        let Some(dest) = self.pixels.get_mut(offset..offset + 3) else { return };
        for (c, src) in dest.iter_mut().zip(ink.to_le_bytes()) {
            *c = (*c as f32 * (1. - opacity) + src as f32 * opacity).round() as u8;
        }
    }

    /// Fills where `away` is below zero, the distance in points from the edge of a shape inside `place`.
    fn fill(&mut self, (x, y, w, h): Place, ink: u32, opacity: f32, away: impl Fn(f32, f32) -> f32) {
        let s = self.scale;
        for py in ((y * s) as i32 - 1).max(0)..(((y + h) * s) as i32 + 2).min(self.height) {
            for px in ((x * s) as i32 - 1).max(0)..(((x + w) * s) as i32 + 2).min(self.width) {
                let covered = (0.5 - s * away((px as f32 + 0.5) / s, (py as f32 + 0.5) / s)).clamp(0., 1.);
                self.pixel(px, py, ink, opacity * covered);
            }
        }
    }

    pub fn plate(&mut self, place: Place, radius: f32, ink: u32, opacity: f32) {
        self.fill(place, ink, opacity, |x, y| rounded(place, radius, x, y));
    }

    /// The outline of a plate, inside its edge.
    pub fn outline(&mut self, place: Place, radius: f32, wide: f32, ink: u32, opacity: f32) {
        self.fill(place, ink, opacity, |x, y| (rounded(place, radius, x, y) + wide / 2.).abs() - wide / 2.);
    }

    /// Lines with round ends in a square of 24, as the icons of the windows are drawn.
    pub fn strokes(&mut self, (left, top): (f32, f32), edge: f32, lines: &[&[(f32, f32)]], ink: u32) {
        let unit = edge / 24.;
        self.fill((left, top, edge, edge), ink, 1., |x, y| {
            let (x, y) = ((x - left) / unit, (y - top) / unit);
            let near = lines.iter().flat_map(|line| line.windows(2)).map(|ends| segment(ends[0], ends[1], x, y)).fold(f32::MAX, f32::min);
            (near - 0.75) * unit
        });
    }

    /// Writes `text` with its line in the middle of `y`, from `x` on, or up to it when `to_the_left`.
    /// What does not fit in `room` ends with dots. Gives back how wide it is.
    pub fn text(&mut self, text: &str, (x, y): (f32, f32), room: f32, size: f32, medium: bool, ink: u32, to_the_left: bool) -> f32 {
        let font = if medium { &self.medium } else { &self.regular }.clone();
        let (size, room) = (size * self.scale, room * self.scale);
        // Inter's own size is per em, ab_glyph's from the ascent to the descent.
        let size = size * font.height_unscaled() / font.units_per_em().unwrap_or(2048.);
        let scaled = font.as_scaled(size);
        let (mut glyphs, mut width) = (Vec::new(), 0.);
        for c in text.chars().filter(|c| !c.is_control()) {
            let id = scaled.glyph_id(c);
            if width + scaled.h_advance(id) > room {
                let dots = scaled.glyph_id('…');
                while width + scaled.h_advance(dots) > room {
                    let Some((_, offset)) = glyphs.pop() else { return 0. };
                    width = offset;
                }
                glyphs.push((dots, width));
                width += scaled.h_advance(dots);
                break;
            }
            glyphs.push((id, width));
            width += scaled.h_advance(id);
        }
        let left = x * self.scale - if to_the_left { width } else { 0. };
        let baseline = y * self.scale + (scaled.ascent() + scaled.descent()) * 0.5;
        for (id, offset) in glyphs {
            let glyph = id.with_scale_and_position(size, point(left + offset, baseline.round()));
            if let Some(outline) = font.outline_glyph(glyph) {
                let bounds = outline.px_bounds();
                outline.draw(|x, y, a| self.pixel(bounds.min.x as i32 + x as i32, bounds.min.y as i32 + y as i32, ink, a));
            }
        }
        width / self.scale
    }
}

fn rounded((left, top, w, h): Place, radius: f32, x: f32, y: f32) -> f32 {
    let (dx, dy) = ((x - left - w / 2.).abs() - w / 2. + radius, (y - top - h / 2.).abs() - h / 2. + radius);
    dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - radius
}

fn segment(a: (f32, f32), b: (f32, f32), x: f32, y: f32) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = dx * dx + dy * dy;
    let along = if long > 0. { (((x - a.0) * dx + (y - a.1) * dy) / long).clamp(0., 1.) } else { 0. };
    (x - a.0 - along * dx).hypot(y - a.1 - along * dy)
}
