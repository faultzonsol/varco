//! HTML and a small set of CSS rules for the local page experiment.

use html5ever::{parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

/// Blue, green and red, in the same order as the frame.
pub(super) type Color = [u8; 3];

#[derive(Clone, Copy)]
pub(super) struct Style {
    pub color: Color,
    pub background: Option<Color>,
    pub font_size: f32,
    pub bold: bool,
    pub padding: f32,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub hidden: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            color: [0; 3], background: None, font_size: 16.0, bold: false, padding: 0.0,
            width: None, height: None, hidden: false,
        }
    }
}

fn color(value: &str) -> Option<Color> {
    let digits = value.strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let byte = |at| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([byte(4)?, byte(2)?, byte(0)?])
}

fn pixels(value: &str) -> Option<f32> {
    let number: f32 = value.strip_suffix("px")?.parse().ok()?;
    (0.0..=65536.0).contains(&number).then_some(number)
}

impl Style {
    fn apply(&mut self, declarations: &str) {
        for entry in declarations.split(';') {
            let Some((name, value)) = entry.split_once(':') else { continue };
            let value = value.trim();
            match name.trim() {
                "background" | "background-color" => self.background = color(value).or(self.background),
                "color" => self.color = color(value).unwrap_or(self.color),
                "font-size" => self.font_size = pixels(value).filter(|n| (1.0..=128.0).contains(n)).unwrap_or(self.font_size),
                "font-weight" if matches!(value, "bold" | "normal") => self.bold = value == "bold",
                "padding" => self.padding = pixels(value).unwrap_or(self.padding),
                "width" => self.width = pixels(value).or(self.width),
                "height" => self.height = pixels(value).or(self.height),
                "display" if matches!(value, "none" | "block") => self.hidden = value == "none",
                _ => {}
            }
        }
    }
}

pub(super) fn attribute(node: &Handle, key: &str) -> String {
    let NodeData::Element { attrs, .. } = &node.data else { return String::new() };
    attrs.borrow().iter().find(|attr| &*attr.name.local == key).map(|attr| attr.value.to_string()).unwrap_or_default()
}

pub(super) struct Document {
    pub title: Option<String>,
    // RcDom clears descendant lists when the root is dropped, even for retained handles.
    _root: Handle,
    pub body: Handle,
    rules: Vec<(String, String)>,
}

impl Document {
    pub fn parse(html: String) -> Self {
        let dom = parse_document(RcDom::default(), Default::default()).one(html);
        let mut title = None;
        let mut body = None;
        let mut rules = Vec::new();
        let mut pending = vec![dom.document.clone()];
        while let Some(node) = pending.pop() {
            if let NodeData::Element { name, .. } = &node.data {
                let text = || node.children.borrow().iter().filter_map(|child| match &child.data {
                    NodeData::Text { contents } => Some(contents.borrow().to_string()),
                    _ => None,
                }).collect::<String>();
                match &*name.local {
                    "title" if title.is_none() => title = Some(text().split_whitespace().collect::<Vec<_>>().join(" ")),
                    "body" => body = Some(node.clone()),
                    "style" => {
                        for rule in text().split('}') {
                            let Some((selectors, properties)) = rule.split_once('{') else { continue };
                            for selector in selectors.split(',') {
                                rules.push((selector.trim().to_owned(), properties.to_owned()));
                            }
                        }
                    }
                    _ => {}
                }
            }
            pending.extend(node.children.borrow().iter().rev().cloned());
        }
        // Each supported selector contains one tag, class or ID. Apply less specific
        // rules first, preserving source order for ties. Inline style comes last.
        rules.sort_by_key(|(name, _)| match name.chars().next() {
            Some('#') => 2,
            Some('.') => 1,
            _ => 0,
        });
        Self { title, body: body.unwrap_or_else(|| dom.document.clone()), _root: dom.document, rules }
    }

    pub fn style(&self, node: &Handle, tag: &str, parent: Style) -> Style {
        let mut style = Style {
            font_size: parent.font_size,
            bold: parent.bold,
            color: parent.color,
            ..Style::default()
        };
        let id = attribute(node, "id");
        let classes = attribute(node, "class");
        for (selector, properties) in &self.rules {
            let matches = if let Some(name) = selector.strip_prefix('#') {
                !id.is_empty() && id == name
            } else if let Some(name) = selector.strip_prefix('.') {
                classes.split_ascii_whitespace().any(|class| class == name)
            } else {
                selector == tag
            };
            if matches {
                style.apply(properties);
            }
        }
        style.apply(&attribute(node, "style"));
        style
    }
}
