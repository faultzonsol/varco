//! Images are replaced elements. The display list keeps geometry and an index,
//! while the page owns the decoded pixels across reflows and frame updates.

use super::*;
use super::super::document::Fit;

#[derive(Clone, Copy)]
pub(in super::super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub(super) fn intersect(self, other: Self) -> Self {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        Self { x, y, width: (right - x).max(0.), height: (bottom - y).max(0.) }
    }

    fn fitted(self, style: Style, width: f32, height: f32) -> Self {
        let (sx, sy) = (self.width / width, self.height / height);
        let scale = match style.fit {
            Fit::Fill => return self,
            Fit::Contain => sx.min(sy),
            Fit::Cover => sx.max(sy),
            Fit::None => 1.,
            Fit::ScaleDown => sx.min(sy).min(1.),
        };
        let (width, height) = (width * scale, height * scale);
        let x = self.x + style.object_position[0].px(self.width - width);
        let y = self.y + style.object_position[1].px(self.height - height);
        Self { x, y, width, height }
    }
}

impl Builder<'_> {
    /// Resolve the replaced element's size before choosing the line or flex slot.
    /// Its intrinsic aspect ratio relates content dimensions, excluding borders.
    pub(super) fn size_image(&self, node: &Handle, style: &mut Style, area: Area) {
        let [top, right, bottom, left] = style.padding.map(|l| l.px(area.width) + style.border);
        let bx = if style.border_box { left + right } else { 0. };
        let by = if style.border_box { top + bottom } else { 0. };
        let width = style.width.resolve(Some(area.width)).map(|w| (w - bx).max(0.));
        let height = style.height.resolve(area.height).map(|h| (h - by).max(0.));
        let min_w = (style.min_width.px(area.width) - bx).max(0.);
        let min_h = (style.min_height.resolve(area.height).unwrap_or_default() - by).max(0.);
        let max_w = (style.max_width.resolve(Some(area.width)).unwrap_or(65536.) - bx).max(min_w);
        let max_h = (style.max_height.resolve(area.height).unwrap_or(65536.) - by).max(min_h);

        let Some((_, image)) = self.doc.image(node) else {
            if let Some(width) = width {
                style.width = Length::Px(width.clamp(min_w, max_w) + bx);
            } else {
                let font = self.fonts.scaled(*style, 1.);
                let advance: f32 = attribute(node, "alt").chars().map(|c| font.h_advance(font.glyph_id(c))).sum();
                let available = (area.width - left - right).max(0.);
                style.width = Length::Px(advance.min(available).clamp(min_w, max_w) + bx);
            }
            return;
        };

        let ratio = style.aspect.unwrap_or(image.width as f32 / image.height as f32);
        let (w, h) = match (width, height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w.clamp(min_w, max_w) / ratio),
            (None, Some(h)) => (h.clamp(min_h, max_h) * ratio, h),
            (None, None) => {
                // Both dimensions are automatic. Try to satisfy both sets of
                // constraints with one proportional resize before clamping.
                let lower = min_w.max(min_h * ratio);
                let upper = max_w.min(max_h * ratio);
                let w = (image.width as f32).min(upper).max(lower);
                (w, w / ratio)
            }
        };
        style.width = Length::Px(w.clamp(min_w, max_w) + bx);
        style.height = Length::Px(h.clamp(min_h, max_h) + by);
    }

    pub(super) fn image(&mut self, node: &Handle, mut style: Style, area: Area, depth: usize) -> f32 {
        let Some((index, image)) = self.doc.image(node) else {
            if area.width <= 0. { return 0. }
            style.wrap_words = true;
            if let Some(height) = area.height {
                let lines = (height / style.line_height()).floor() as usize;
                if lines == 0 { return 0. }
                style.line_limit = Some(lines);
            }
            return self.flow(node, style, area, depth);
        };
        let height = area.height.unwrap_or_default();
        if area.width > 0. && height > 0. {
            let content = Rect { x: area.x, y: area.y, width: area.width, height };
            let bounds = content.fitted(style, image.width as f32, image.height as f32);
            self.page.items.push(Paint::Image {
                index, bounds, clip: bounds.intersect(content), pixelated: style.pixelated,
            });
        }
        height
    }
}
