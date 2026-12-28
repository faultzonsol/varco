//! Search visible text, keeping the positions in the layout for highlighting.
use ab_glyph::ScaleFont;
use std::ops::Range;

use super::layout::{Fonts, Layout, Paint};

#[derive(Default)]
pub struct Find {
    text: String,
    case: bool,
    pub current: usize,
    pub total: usize,
    selection: Vec<(usize, Range<usize>)>,
}

impl Find {
    pub fn search(&mut self, layout: Option<&Layout>, text: String, case: bool, forward: bool, again: bool) -> Option<f32> {
        let previous = if again && self.text == text && self.case == case { self.current } else { 0 };
        *self = Self { text, case, ..Default::default() };
        let layout = layout?;
        let needle = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if needle.is_empty() {
            return None;
        }
        let fold = |s: &str| if case { s.to_owned() } else { s.to_lowercase() };
        let mut page = String::new();
        let mut runs = Vec::new();
        let mut fields = layout.controls.iter().peekable();
        for (index, item) in layout.items.iter().enumerate() {
            let Paint::Text { text, join_previous, .. } = item else { continue };
            while fields.peek().is_some_and(|field| field.items.end <= index) {
                fields.next();
            }
            if fields.peek().is_some_and(|field| field.items.contains(&index)) {
                continue;
            }
            if !page.is_empty() && !join_previous { page.push(' ') }
            let start = page.len();
            page.push_str(&fold(text));
            runs.push((index, start..page.len()));
        }
        let needle = fold(&needle);
        let matches = page.match_indices(&needle);
        self.total = matches.clone().count();
        if self.total == 0 {
            return None;
        }
        self.current = if forward { previous % self.total + 1 }
            else if previous <= 1 { self.total }
            else { (previous - 2) % self.total + 1 };
        let (start, _) = matches.into_iter().nth(self.current - 1)?;
        let end = start + needle.len();
        let mut first = None;
        for (index, run) in runs {
            if run.end <= start || run.start >= end {
                continue;
            }
            let Paint::Text { text, baseline, .. } = &layout.items[index] else { continue };
            first.get_or_insert(*baseline);
            // Lowercasing can change the UTF-8 byte count of a character.
            let mut offset = run.start;
            let mut span = text.len()..0;
            for (byte, ch) in text.char_indices() {
                let next = offset + if case { ch.len_utf8() } else { ch.to_lowercase().map(char::len_utf8).sum() };
                if offset < end && next > start {
                    span.start = span.start.min(byte);
                    span.end = byte + ch.len_utf8();
                }
                offset = next;
            }
            if !span.is_empty() {
                self.selection.push((index, span));
            }
        }
        first
    }

    pub fn clear_marks(&mut self) {
        self.selection.clear();
    }

    // Insert only while rasterizing, then restore the indices used for hit testing.
    pub fn highlight(&self, layout: &mut Layout, fonts: &Fonts) {
        for (i, range) in self.selection.iter().rev() {
            let Paint::Text { x, baseline, text, style, .. } = &layout.items[*i] else { continue };
            let font = fonts.scaled(*style, 1.);
            let width = |s: &str| s.chars().map(|c| font.h_advance(font.glyph_id(c))).sum::<f32>();
            let rect = Paint::Rect {
                x: x + width(&text[..range.start]), y: baseline - font.ascent(),
                width: width(&text[range.clone()]), height: font.height(), color: [104, 221, 255],
            };
            layout.items.insert(*i, rect);
        }
    }

    pub fn restore(&self, layout: &mut Layout) {
        for (i, _) in &self.selection {
            layout.items.remove(*i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::Document;

    #[test]
    fn inline_links_and_mid_word_wraps_preserve_the_search_text() {
        let doc = Document::parse("<p style='overflow-wrap:anywhere'>Visit <a href='#'>Varco</a>, then
            re<b>ad</b> the documentation.</p><p>Second paragraph</p>".into());
        let fonts = Fonts::new();
        for width in [800., 45.] {
            let mut layout = Layout::new(&doc, &fonts, width);
            let mut find = Find::default();
            let text = "Visit Varco, then read the documentation. Second".to_owned();
            assert!(find.search(Some(&layout), text, true, true, false).is_some());
            assert_eq!(find.total, 1);
            let count = layout.items.len();
            find.highlight(&mut layout, &fonts);
            assert!(layout.items.len() > count);
            find.restore(&mut layout);
            assert_eq!(layout.items.len(), count);
        }
    }
}
