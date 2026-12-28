//! Inline runs share a single line cursor, even when markup interrupts a sentence.

use super::*;

struct Line {
    area: Area,
    align: Align,
    start: usize,
    used: f32,
    ascent: f32,
    descent: f32,
    space: bool,
    remaining: usize,
    images: Vec<(Range<usize>, f32)>,
    after_image: bool,
}

impl Line {
    fn finish(&mut self, builder: &mut Builder, minimum: f32) {
        let shift = offset(self.align, (self.area.width - self.used).max(0.));
        let height = (self.ascent + self.descent).max(minimum);
        let layout = &mut builder.page;
        builder.right_edge = builder.right_edge.max(self.area.x + shift + self.used);
        let mut images = self.images.drain(..).peekable();
        for (index, item) in layout.items.iter_mut().enumerate().skip(self.start) {
            if images.peek().is_some_and(|(range, _)| range.end <= index) { images.next(); }
            if let Some((range, height)) = images.peek() && range.contains(&index) {
                // Align the replaced box's bottom margin edge with the baseline.
                // Move its border, content and any fallback text as a single unit.
                let dy = self.ascent - height;
                match item {
                    Paint::Block { bounds, .. } => { bounds.x += shift; bounds.y += dy; }
                    Paint::Image { bounds, clip, .. } => {
                        for rect in [bounds, clip] { rect.x += shift; rect.y += dy; }
                    }
                    Paint::Rect { x, y, .. } => { *x += shift; *y += dy; }
                    Paint::Text { x, baseline, .. } => { *x += shift; *baseline += dy; }
                }
                continue;
            }
            match item {
                Paint::Text { x, baseline, .. } => {
                    *x += shift;
                    *baseline = self.area.y + self.ascent;
                }
                Paint::Block { bounds, .. } => {
                    bounds.x += shift;
                    bounds.height = height;
                }
                _ => {}
            }
        }
        if height > 0. { self.remaining = self.remaining.saturating_sub(1) }
        self.start = layout.items.len();
        self.area.y += height;
        self.used = 0.;
        self.ascent = 0.;
        self.descent = 0.;
        self.space = false;
        self.after_image = false;
    }

    fn image(&mut self, builder: &mut Builder, node: &Handle, mut style: Style, depth: usize) {
        let font = builder.fonts.scaled(style, 1.);
        let gap = if self.space && self.used > 0. { font.h_advance(font.glyph_id(' ')) } else { 0. };
        let mut width = style.width.px(self.area.width);
        for side in [1, 3] {
            if !style.border_box {
                width += style.padding[side].px(self.area.width) + style.border;
            }
            if style.margin[side] == Length::Auto { style.margin[side] = Length::ZERO }
            width += style.margin[side].px(self.area.width);
        }
        if self.used > 0. && self.used + gap + width > self.area.width {
            self.finish(builder, 0.);
            if self.remaining == 0 { return }
        } else {
            self.used += gap;
        }
        let start = builder.page.items.len();
        let area = Area { x: self.area.x + self.used, ..self.area };
        let height = builder.block(node, style, area, depth);
        self.images.push((start..builder.page.items.len(), height));
        self.used += width;
        self.ascent = self.ascent.max(height);
        self.space = false;
        self.after_image = true;
    }

    fn emit(&self, builder: &mut Builder, owner: Option<&Handle>, style: Style, x: f32, text: &mut String, join_previous: bool) {
        if text.is_empty() { return }
        let x = self.area.x + x;
        if let Some(node) = owner {
            let width = self.area.x + self.used - x;
            builder.fragment(node, Area { x, width, ..self.area }, style.background);
        }
        builder.page.items.push(Paint::Text { x, baseline: 0., text: std::mem::take(text), style, join_previous });
    }

    fn text(&mut self, builder: &mut Builder, owner: Option<&Handle>, style: Style, text: &str) {
        let font = builder.fonts.scaled(style, 1.);
        let advance = |c| font.h_advance(font.glyph_id(c));
        let leading = (style.line_height() - font.height()) / 2.;
        let mut run = String::new();
        let mut x = self.used;
        let mut join = false;
        for token in text.split_inclusive(|c: char| c.is_ascii_whitespace()) {
            let word = token.trim_end_matches(|c: char| c.is_ascii_whitespace());
            if word.is_empty() {
                self.space = true;
                continue;
            }
            let width = word.chars().map(advance).sum::<f32>();
            let gap = if self.space && self.used > 0. { advance(' ') } else { 0. };
            if self.used > 0. && (self.space || self.after_image) && self.used + gap + width > self.area.width {
                self.emit(builder, owner, style, x, &mut run, join);
                self.finish(builder, 0.);
                if self.remaining == 0 { return }
            } else if gap > 0. {
                if !run.is_empty() { run.push(' ') }
                self.used += gap;
            }
            if run.is_empty() {
                x = self.used;
                join = x > 0. && !self.space && !self.after_image;
            }
            self.after_image = false;
            for ch in word.chars() {
                let w = advance(ch);
                if style.wrap_words && self.used > 0. && self.used + w > self.area.width {
                    self.emit(builder, owner, style, x, &mut run, join);
                    self.finish(builder, 0.);
                    if self.remaining == 0 { return }
                    x = 0.;
                    join = true;
                }
                run.push(ch);
                self.used += w;
                self.ascent = self.ascent.max(font.ascent() + leading);
                self.descent = self.descent.max(-font.descent() + leading);
            }
            self.space = word.len() != token.len();
        }
        self.emit(builder, owner, style, x, &mut run, join);
    }
}

impl Builder<'_> {
    pub(super) fn flow(&mut self, node: &Handle, style: Style, area: Area, depth: usize) -> f32 {
        let mut line = Line {
            images: Vec::new(), after_image: false, remaining: style.line_limit.unwrap_or(usize::MAX),
            area, align: style.text_align, start: self.page.items.len(), used: 0., ascent: 0., descent: 0., space: false,
        };
        if tag(node) == "img" {
            line.text(self, None, style, &attribute(node, "alt"));
        } else {
            self.children(node, style, &mut line, depth);
        }
        line.finish(self, 0.);
        line.area.y - area.y
    }

    fn children(&mut self, node: &Handle, style: Style, line: &mut Line, depth: usize) {
        if depth > 64 { return }
        for child in node.children.borrow().iter() {
            if line.remaining == 0 { break }
            if let NodeData::Text { contents } = &child.data {
                let owner = (style.display == Display::Inline).then_some(node);
                line.text(self, owner, style, &contents.borrow());
                continue;
            }
            let Some(child_style) = self.style(child, style, line.area) else { continue };
            if tag(child) == "br" {
                line.finish(self, style.line_height());
            } else if tag(child) == "img" && child_style.display == Display::Inline {
                line.image(self, child, child_style, depth + 1);
            } else if child_style.display == Display::Inline {
                let start = self.page.items.len();
                let top = line.area.y;
                self.children(child, child_style, line, depth + 1);
                // The first word may have wrapped. An empty anchor still has
                // a scroll destination without introducing a clickable box.
                let y = match self.page.items.get(start) {
                    Some(Paint::Block { bounds, .. }) => bounds.y,
                    _ => top,
                };
                self.page.record_target(child, y);
                self.link(child, start);
            } else {
                line.finish(self, 0.);
                if line.remaining == 0 { break }
                line.area.y += self.block(child, child_style, line.area, depth + 1);
                line.start = self.page.items.len();
            }
        }
    }

    /// One flex line. Reserve definite sizes and spacing first, then divide the
    /// free main-axis space among growing children or justify the remaining gap.
    pub(super) fn flex(&mut self, node: &Handle, style: Style, area: Area, depth: usize) -> f32 {
        let children = node.children.borrow();
        if children.iter().any(|child| matches!(&child.data, NodeData::Text { contents } if !contents.borrow().trim().is_empty())) {
            return self.flow(node, style, area, depth);
        }
        let column = style.column;
        let height = area.height.or_else(|| style.min_height.resolve(None).filter(|n| *n > 0.));
        let main = if column { height } else { Some(area.width) };
        let cross = if column { Some(area.width) } else { height };
        let mut gap = style.gap.px(main.unwrap_or_default());
        let mut items = Vec::new();
        let mut reserved = 0.;
        let mut total_grow = 0.;
        for child in children.iter() {
            let Some(mut item) = self.style(child, style, area) else { continue };
            let pad = item.padding.map(|l| l.px(area.width) + item.border);
            let margin = item.margin.map(|l| l.px(area.width));
            let (a, b) = if column { (0, 1) } else { (1, 0) };
            let inset = pad[a] + pad[a + 2];
            let size = if column { item.height } else { item.width }.resolve(main);
            let basis = size.map_or_else(|| {
                if column || item.grow > 0. { 0. }
                else {
                    let font = self.fonts.scaled(item, 1.);
                    let mut width = 0.;
                    for node in child.children.borrow().iter() {
                        if let NodeData::Text { contents } = &node.data {
                            width += contents.borrow().chars().map(|c| font.h_advance(font.glyph_id(c))).sum::<f32>();
                        }
                    }
                    width + inset
                }
            }, |n| n + if item.border_box { 0. } else { inset });
            let outer = basis + margin[a] + margin[a + 2];
            let across = if column { item.width } else { item.height }.resolve(cross)
                .map(|n| n + margin[b] + margin[b + 2] + if item.border_box { 0. } else { pad[b] + pad[b + 2] });
            if item.display == Display::Inline { item.display = Display::Block }
            total_grow += item.grow;
            reserved += outer;
            items.push((child, item, basis, outer, inset, across));
        }
        let gaps = items.len().saturating_sub(1) as f32;
        let free = (main.unwrap_or_default() - reserved - gap * gaps).max(0.);
        let mut at = 0.;
        if total_grow == 0. {
            at = offset(style.justify, free);
            if style.justify == Align::Between && gaps > 0. { gap += free / gaps }
        }
        let mut tallest: f32 = 0.;
        for (child, mut item, basis, outer, inset, across) in items {
            let extra = if total_grow > 0. { free * item.grow / total_grow } else { 0. };
            let cross_free = cross.zip(across).map_or(0., |(c, n)| (c - n).max(0.));
            let shift = offset(style.align, cross_free);
            let size = Length::Px((basis + extra - if item.border_box { 0. } else { inset }).max(0.));
            let mut slot = area;
            if column {
                if item.grow > 0. && main.is_some() { item.height = size }
                slot.y += at;
                slot.x += shift;
            } else {
                item.width = size;
                if style.align == Align::Stretch && item.height == Length::Auto && let Some(h) = height {
                    let inset = if item.border_box { 0. } else {
                        item.padding[0].px(area.width) + item.padding[2].px(area.width) + 2. * item.border
                    };
                    item.height = Length::Px((h - inset).max(0.));
                }
                slot.x += at;
                slot.y += shift;
            }
            let extent = self.block(child, item, slot, depth + 1);
            tallest = tallest.max(extent + shift);
            at += if column { extent } else { outer + extra };
            at += gap;
        }
        if column { (at - gap).max(0.) } else { tallest }
    }
}
