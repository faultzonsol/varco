//! Flow blocks and lines in CSS pixels. Device scale only affects rasterization.

mod flow;
mod image;

use image::Rect;

use std::collections::HashMap;
use std::ops::Range;
#[cfg(any(feature = "scripting", test))]
use std::rc::Rc;

use ab_glyph::{Font, FontRef, ScaleFont};
use markup5ever_rcdom::{Handle, NodeData};

use super::document::{Align, Color, Display, Document, Length, Style, attribute};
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
    Image { index: usize, bounds: Rect, clip: Rect, pixelated: bool },
    Block { bounds: Element, background: Option<Color> },
    Rect { x: f32, y: f32, width: f32, height: f32, color: Color },
    // Do not introduce a space when a word crosses markup or wraps mid-word.
    Text { x: f32, baseline: f32, text: String, style: Style, join_previous: bool },
}

pub(super) struct Link {
    items: Range<usize>,
    pub url: String,
}

pub(super) struct Control {
    pub items: Range<usize>,
    pub node: Handle,
    pub bounds: Element,
}

struct Fragment {
    index: usize,
    node: Handle,
    scroll_width: f32,
    clip: Option<Rect>,
}

pub(super) struct Layout {
    pub links: Vec<Link>,
    pub controls: Vec<Control>,
    pub items: Vec<Paint>,
    // Each inline fragment has independent geometry, but retains its DOM identity.
    nodes: Vec<Fragment>,
    ids: HashMap<String, f32>,
    names: HashMap<String, f32>,
    pub background: Color,
    pub height: f32,
}

impl Layout {
    pub fn new(doc: &Document, fonts: &Fonts, width: f32) -> Self {
        doc.set_viewport_width(width);
        let root = doc.root_style();
        let mut layout = Self {
            items: Vec::new(), links: Vec::new(), controls: Vec::new(), nodes: Vec::new(),
            ids: HashMap::new(), names: HashMap::new(),
            background: root.background.unwrap_or([255; 3]), height: 0.,
        };
        let body = doc.style(&doc.body, "body", root);
        if root.display != Display::None && body.display != Display::None {
            let area = Area { x: 0., y: 0., width, height: None };
            let mut builder = Builder { doc, fonts, page: &mut layout, right_edge: 0. };
            builder.block(&doc.body, body, area, 0);
        }
        layout
    }

    fn record_target(&mut self, node: &Handle, top: f32) {
        let id = attribute(node, "id");
        if !id.is_empty() {
            self.ids.entry(id).or_insert(top);
        }
        if tag(node) == "a" {
            let name = attribute(node, "name");
            if !name.is_empty() { self.names.entry(name).or_insert(top); }
        }
    }

    pub fn fragment_y(&self, fragment: &str) -> Option<f32> {
        if fragment.is_empty() { return Some(0.) }
        let target = |key: &str| self.ids.get(key).or_else(|| self.names.get(key)).copied();
        if let Some(top) = target(fragment) { return Some(top) }
        let decoded = percent_encoding::percent_decode_str(fragment).decode_utf8_lossy();
        target(&decoded).or_else(|| decoded.eq_ignore_ascii_case("top").then_some(0.))
    }

    fn hit(&self, x: f32, y: f32, scroll: f32) -> Option<(usize, &Element, &Handle)> {
        self.nodes.iter().rev().find_map(|fragment| {
            let Paint::Block { bounds, .. } = &self.items[fragment.index] else { return None };
            if let Some(clip) = fragment.clip
                && (x < clip.x || x >= clip.x + clip.width || y + scroll < clip.y || y + scroll >= clip.y + clip.height)
            {
                return None;
            }
            let top = bounds.y - scroll;
            (x >= bounds.x && x < bounds.x + bounds.width && y >= top && y < top + bounds.height)
                .then_some((fragment.index, bounds, &fragment.node))
        })
    }

    pub fn inspect(&self, x: f32, y: f32, scroll: f32) -> Option<Element> {
        let (_, bounds, _) = self.hit(x, y, scroll)?;
        Some(Element { y: bounds.y - scroll, ..bounds.clone() })
    }

    pub fn link_at(&self, x: f32, y: f32, scroll: f32) -> Option<usize> {
        let (index, _, _) = self.hit(x, y, scroll)?;
        self.links.iter().position(|link| link.items.contains(&index))
    }

    pub fn control_at(&self, x: f32, y: f32, scroll: f32) -> Option<usize> {
        let (index, _, _) = self.hit(x, y, scroll)?;
        self.controls.iter().position(|control| control.items.contains(&index))
    }

    #[cfg(any(feature = "scripting", test))]
    pub fn node_at(&self, x: f32, y: f32, scroll: f32) -> Option<Handle> {
        self.hit(x, y, scroll).map(|(_, _, node)| node.clone())
    }

    #[cfg(any(feature = "scripting", test))]
    pub fn bounds(&self, node: &Handle) -> Option<&Element> {
        let fragment = self.nodes.iter().find(|f| Rc::ptr_eq(&f.node, node))?;
        let Paint::Block { bounds, .. } = &self.items[fragment.index] else { return None };
        Some(bounds)
    }

    #[cfg(any(feature = "scripting", test))]
    pub fn scroll_width(&self, node: &Handle) -> f32 {
        self.nodes.iter().find(|f| Rc::ptr_eq(&f.node, node)).map_or(0., |f| f.scroll_width)
    }
}

#[derive(Clone, Copy)]
struct Area {
    x: f32,
    y: f32,
    width: f32,
    height: Option<f32>,
}

struct Builder<'a> {
    doc: &'a Document,
    fonts: &'a Fonts,
    page: &'a mut Layout,
    right_edge: f32,
}

fn tag(node: &Handle) -> &str {
    match &node.data {
        NodeData::Element { name, .. } => &name.local,
        _ => "",
    }
}

fn clamp(size: f32, min: Length, max: Length, reference: Option<f32>) -> f32 {
    size.min(max.resolve(reference).unwrap_or(f32::MAX)).max(min.resolve(reference).unwrap_or_default())
}

fn offset(align: Align, space: f32) -> f32 {
    match align {
        Align::Center => space / 2.,
        Align::End => space,
        _ => 0.,
    }
}

impl Builder<'_> {
    fn style(&self, node: &Handle, parent: Style, area: Area) -> Option<Style> {
        let NodeData::Element { attrs, .. } = &node.data else { return None };
        let name = tag(node);
        if matches!(name, "script" | "style" | "title" | "template" | "meta" | "link" | "noscript")
            || attrs.borrow().iter().any(|a| &*a.name.local == "hidden")
            || (name == "input" && !matches!(attribute(node, "type").to_ascii_lowercase().as_str(), "" | "text" | "search" | "submit"))
        {
            return None;
        }
        let mut style = self.doc.style(node, name, parent);
        if style.display == Display::None { return None }
        if name == "img" { self.size_image(node, &mut style, area) }
        if matches!(name, "input" | "button") {
            if style.display == Display::Inline { style.display = Display::Block }
            if attribute(node, "data-varco-focus") == "true" {
                style.border_color = Some([215, 83, 39]);
            }
        }
        Some(style)
    }

    fn fragment(&mut self, node: &Handle, area: Area, background: Option<Color>) -> usize {
        let name = tag(node);
        let id = attribute(node, "id");
        let label = if id.is_empty() { name.to_owned() } else { format!("{name}#{id}") };
        let bounds = Element {
            label, tag: name.to_owned(), element_id: id, class_name: attribute(node, "class"),
            x: area.x, y: area.y, width: area.width, height: area.height.unwrap_or_default(), ..Element::default()
        };
        let start = self.page.items.len();
        self.page.nodes.push(Fragment { index: start, node: node.clone(), scroll_width: area.width, clip: None });
        self.page.items.push(Paint::Block { bounds, background });
        start
    }

    fn link(&mut self, node: &Handle, start: usize) {
        if tag(node) != "a" || start == self.page.items.len() { return }
        let href = attribute(node, "href");
        if !href.trim().is_empty() {
            self.page.links.push(Link { items: start..self.page.items.len(), url: href.trim().to_owned() });
        }
    }

    fn block(&mut self, node: &Handle, style: Style, area: Area, depth: usize) -> f32 {
        if depth > 64 { return 0. }
        let name = tag(node);
        if name == "body" && let Some(color) = style.background {
            self.page.background = color;
        }

        // Vertical padding and margin percentages also resolve against the containing width.
        let [mt, mr, mb, ml] = style.margin.map(|side| side.px(area.width));
        let [pt, pr, pb, pl] = style.padding.map(|side| side.px(area.width) + style.border);
        let inset_x = if style.border_box { pl + pr } else { 0. };
        let inset_y = if style.border_box { pt + pb } else { 0. };
        let specified_height = style.height.resolve(area.height);
        let auto_width = (area.width - ml - mr - pl - pr + inset_x).max(0.);
        let preferred = style.width.resolve(Some(area.width))
            .or_else(|| specified_height.zip(style.aspect).map(|(h, ratio)| (h * ratio).min(65536.)))
            .unwrap_or(auto_width);
        let sized_width = clamp(preferred, style.min_width, style.max_width, Some(area.width));
        let width = (sized_width - inset_x).max(0.);
        let border_width = width + pl + pr;
        let free = (area.width - border_width - ml - mr).max(0.);
        let left = match (style.margin[3], style.margin[1]) {
            (Length::Auto, Length::Auto) => free / 2.,
            (Length::Auto, _) => free,
            _ => ml,
        };
        let (x, y) = (area.x + left, area.y + mt);
        self.page.record_target(node, y);
        let clip_height = |h| (clamp(h, style.min_height, style.max_height, area.height) - inset_y).max(0.);
        let height = specified_height.or_else(|| style.aspect.map(|ratio| (sized_width / ratio).min(65536.))).map(clip_height);
        let content = Area { x: x + pl, y: y + pt, width, height };
        // Scroll width includes the padding box and overflowing descendants,
        // never the outer border or the contents of earlier siblings.
        let previous_bottom = self.page.height;
        let fragment = self.page.nodes.len();
        let outer_edge = std::mem::replace(&mut self.right_edge, x + border_width - style.border);
        let start = self.fragment(node, Area { x, y, width: border_width, height: None }, style.background);
        let natural = if name == "img" {
            self.image(node, style, content, depth)
        } else if name == "input" {
            self.field(node, style, content)
        } else if style.display == Display::Flex {
            self.flex(node, style, content, depth)
        } else {
            self.flow(node, style, content, depth)
        };
        self.page.nodes[fragment].scroll_width = (self.right_edge - x - style.border).max(0.);
        self.right_edge = outer_edge.max(self.right_edge).max(x + border_width);
        let height = height.unwrap_or_else(|| clip_height(natural + inset_y)) + pt + pb;
        let Paint::Block { bounds, .. } = &mut self.page.items[start] else { unreachable!() };
        bounds.height = height;
        if matches!(name, "input" | "button") && bounds.width > 0. && bounds.height > 0. {
            self.page.controls.push(Control { node: node.clone(), bounds: bounds.clone(), items: start..self.page.items.len() });
        }
        if style.clip_overflow {
            self.page.height = previous_bottom;
            self.right_edge = outer_edge.max(x + border_width);
            let b = style.border;
            let inside = Rect { x: x + b, y: y + b, width: border_width - 2. * b, height: height - 2. * b };
            for item in &mut self.page.items[start + 1..] {
                if let Paint::Image { clip, .. } = item { *clip = clip.intersect(inside) }
            }
            for child in &mut self.page.nodes[fragment + 1..] {
                if tag(&child.node) == "img" {
                    child.clip = Some(child.clip.map_or(inside, |clip| clip.intersect(inside)));
                }
            }
        }
        if style.border > 0. {
            let color = style.border_color.unwrap_or(style.color);
            let b = style.border;
            for (x, y, width, height) in [(x, y, border_width, b), (x, y + height - b, border_width, b),
                (x, y, b, height), (x + border_width - b, y, b, height)]
            {
                self.page.items.push(Paint::Rect { x, y, width, height, color });
            }
        }
        self.link(node, start);
        self.page.height = self.page.height.max(y + height + mb);
        mt + height + mb
    }

    fn field(&mut self, node: &Handle, mut style: Style, area: Area) -> f32 {
        let mut value = attribute(node, "value");
        let submit = attribute(node, "type").eq_ignore_ascii_case("submit");
        let focused = attribute(node, "data-varco-focus") == "true" && !submit;
        let caret = attribute(node, "data-varco-caret").parse::<usize>().ok()
            .filter(|&i| value.is_char_boundary(i)).unwrap_or(value.len());
        if value.is_empty() {
            if submit { value = "Submit".into() }
            else {
                value = attribute(node, "placeholder");
                style.color = [135, 120, 110];
            }
        }
        let font = self.fonts.scaled(style, 1.);
        let advance = |c| font.h_advance(font.glyph_id(c));
        let mut cursor: f32 = value[..caret].chars().map(advance).sum();
        let mut start = 0;
        if focused {
            for c in value[..caret].chars() {
                if cursor <= area.width { break }
                cursor -= advance(c);
                start += c.len_utf8();
            }
        }
        let mut width = 0.;
        let text = value[start..].chars().take_while(|&ch| {
            if width + advance(ch) > area.width { return false }
            width += advance(ch);
            true
        }).collect::<String>();
        let height = style.line_height();
        let y = area.y + (area.height.unwrap_or(height) - height).max(0.) / 2.;
        let x = area.x;
        if focused && attribute(node, "data-varco-selected") == "true" {
            self.page.items.push(Paint::Rect { x, y, width, height, color: [250, 222, 190] });
        } else if focused {
            self.page.items.push(Paint::Rect { x: x + cursor, y, width: 1., height, color: style.color });
        }
        let baseline = y + (height - font.height()) / 2. + font.ascent();
        self.page.items.push(Paint::Text { x, baseline, text, style, join_previous: false });
        height
    }
}

#[cfg(test)]
mod tests;
