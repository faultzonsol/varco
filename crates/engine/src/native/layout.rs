//! Flow blocks and lines in CSS pixels. Device scale only affects rasterization.

use std::ops::Range;

use ab_glyph::{Font, FontRef, ScaleFont};
use markup5ever_rcdom::{Handle, NodeData};

use super::document::{Color, Document, Style, attribute};
use crate::Element;

pub(super) struct Fonts([FontRef<'static>; 2]);

impl Fonts {
    pub fn new() -> Self {
        Self([
            FontRef::try_from_slice(include_bytes!("../../../ui/assets/fonts/Inter-Regular.ttf")).unwrap(),
            FontRef::try_from_slice(include_bytes!("../../../ui/assets/fonts/Inter-SemiBold.ttf")).unwrap(),
        ])
    }

    pub fn scaled(&self, style: Style, scale: f32) -> impl ScaleFont<&FontRef<'static>> {
        let font = &self.0[style.bold as usize];
        let em = font.units_per_em().unwrap();
        font.as_scaled(style.font_size * scale * font.height_unscaled() / em)
    }
}

pub(super) enum Paint {
    Block { bounds: Element, background: Option<Color> },
    Text { x: f32, baseline: f32, text: String, style: Style },
}

pub(super) struct Link {
    // All the items of the anchor and its descendants share a click target.
    items: Range<usize>,
    pub url: String,
}

pub(super) struct Layout {
    pub links: Vec<Link>,
    pub items: Vec<Paint>,
    pub background: Color,
    pub height: f32,
}

impl Layout {
    pub fn new(doc: &Document, fonts: &Fonts, width: f32) -> Self {
        let mut layout = Self { items: Vec::new(), links: Vec::new(), background: [255; 3], height: 0.0 };
        layout.block(doc, &doc.body, fonts, Style::default(), (0.0, 0.0), width);
        layout
    }

    fn hit(&self, x: f32, y: f32, scroll: f32) -> Option<(usize, &Element)> {
        self.items.iter().enumerate().rev().find_map(|(index, item)| {
            let Paint::Block { bounds, .. } = item else { return None };
            let top = bounds.y - scroll;
            (x >= bounds.x && x < bounds.x + bounds.width && y >= top && y < top + bounds.height)
                .then_some((index, bounds))
        })
    }

    pub fn inspect(&self, x: f32, y: f32, scroll: f32) -> Option<Element> {
        let (_, bounds) = self.hit(x, y, scroll)?;
        Some(Element { y: bounds.y - scroll, ..bounds.clone() })
    }

    pub fn link_at(&self, x: f32, y: f32, scroll: f32) -> Option<usize> {
        let (index, _) = self.hit(x, y, scroll)?;
        self.links.iter().position(|link| link.items.contains(&index))
    }

    fn block(&mut self, doc: &Document, node: &Handle, fonts: &Fonts, parent: Style, (x, y): (f32, f32), available: f32) -> f32 {
        let NodeData::Element { name, .. } = &node.data else { return 0.0 };
        let tag = &*name.local;
        if matches!(tag, "script" | "style" | "title" | "template") {
            return 0.0;
        }
        let style = doc.style(node, tag, parent);
        if style.hidden {
            return 0.0;
        }
        if tag == "body" && let Some(color) = style.background {
            self.background = color;
        }
        let padding = style.padding;
        let width = style.width.unwrap_or((available - 2.0 * padding).max(0.0));
        let id = attribute(node, "id");
        let label = if id.is_empty() { tag.to_owned() } else { format!("{tag}#{id}") };
        let bounds = Element {
            label, tag: tag.to_owned(), element_id: id, class_name: attribute(node, "class"),
            x, y, width: width + 2.0 * padding, ..Element::default()
        };
        // The parent paints first. Its auto height becomes known after the children.
        let start = self.items.len();
        self.items.push(Paint::Block { bounds, background: style.background });
        let mut next = y + padding;
        for child in node.children.borrow().iter() {
            next += match &child.data {
                NodeData::Text { contents } => self.lines(fonts, &contents.borrow(), style, x + padding, next, width),
                NodeData::Element { .. } => self.block(doc, child, fonts, style, (x + padding, next), width),
                _ => 0.0,
            };
        }
        let height = style.height.unwrap_or(next - y - padding) + 2.0 * padding;
        if let Paint::Block { bounds, .. } = &mut self.items[start] {
            bounds.height = height;
        }
        if tag == "a" {
            let href = attribute(node, "href");
            if !href.trim().is_empty() {
                self.links.push(Link { items: start..self.items.len(), url: href.trim().to_owned() });
            }
        }
        self.height = self.height.max(y + height);
        height
    }

    fn lines(&mut self, fonts: &Fonts, text: &str, style: Style, x: f32, y: f32, width: f32) -> f32 {
        let font = fonts.scaled(style, 1.0);
        let spacing = font.h_advance(font.glyph_id(' '));
        let line_height = style.font_size * 1.4;
        let mut baseline = y + (line_height - font.height()) / 2.0 + font.ascent();
        let mut height = 0.0;
        let mut line = String::new();
        let mut used = 0.0;
        for word in text.split_ascii_whitespace() {
            let advance: f32 = word.chars().map(|c| font.h_advance(font.glyph_id(c))).sum();
            if !line.is_empty() && used + spacing + advance > width {
                self.items.push(Paint::Text { x, baseline, text: std::mem::take(&mut line), style });
                baseline += line_height;
                height += line_height;
                used = 0.0;
            }
            if !line.is_empty() {
                line.push(' ');
                used += spacing;
            }
            line.push_str(word);
            used += advance;
        }
        if !line.is_empty() {
            self.items.push(Paint::Text { x, baseline, text: line, style });
            height += line_height;
        }
        height
    }
}
