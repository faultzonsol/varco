//! HTML, author rules and inherited text properties for the native renderer.

mod selectors;
mod values;

use std::rc::Rc;
use html5ever::{parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
pub(super) use selectors::Selector;
pub(super) use values::{Align, Display, Fit, Length, Style};

/// Blue, green and red, in the same order as the frame.
pub(super) type Color = [u8; 3];

pub(super) fn attribute(node: &Handle, key: &str) -> String {
    let NodeData::Element { attrs, .. } = &node.data else { return String::new() };
    attrs.borrow().iter().find(|attr| &*attr.name.local == key).map(|attr| attr.value.to_string()).unwrap_or_default()
}

struct Declaration {
    name: String,
    value: String,
    important: bool,
}

fn declarations(text: &str) -> Vec<Declaration> {
    text.split(';').filter_map(|entry| {
        let (name, value) = entry.split_once(':')?;
        let value = value.trim().to_ascii_lowercase();
        let important = value.strip_suffix("important").and_then(|v| v.trim_end().strip_suffix('!'));
        Some(Declaration {
            name: name.trim().to_ascii_lowercase(),
            value: important.unwrap_or(&value).trim_end().into(),
            important: important.is_some(),
        })
    }).collect()
}

struct Rule {
    selector: Selector,
    declarations: Rc<Vec<Declaration>>,
}

fn stylesheet(mut css: &str, rules: &mut Vec<Rule>) {
    let mut cleaned = String::new();
    while let Some((before, comment)) = css.split_once("/*") {
        cleaned.push_str(before);
        css = comment.split_once("*/").map_or("", |(_, after)| after);
    }
    cleaned.push_str(css);
    for rule in cleaned.split('}') {
        let Some((selectors, properties)) = rule.split_once('{') else { continue };
        if selectors.trim_start().starts_with('@') { continue }
        let declarations = Rc::new(declarations(properties));
        for selector in selectors.split(',').filter_map(Selector::parse) {
            rules.push(Rule { selector, declarations: declarations.clone() });
        }
    }
}

pub(super) struct Document {
    pub title: Option<String>,
    // RcDom clears descendant lists when the root is dropped, even for retained handles.
    _root: Handle,
    pub body: Handle,
    pub images: Vec<super::Raster>,
    rules: Vec<Rule>,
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
                    "style" => stylesheet(&text(), &mut rules),
                    _ => {}
                }
            }
            pending.extend(node.children.borrow().iter().rev().cloned());
        }
        rules.sort_by_key(|rule| rule.selector.specificity());
        Self { title, body: body.unwrap_or_else(|| dom.document.clone()), _root: dom.document, rules, images: Vec::new() }
    }

    pub fn image(&self, node: &Handle) -> Option<(usize, &super::Raster)> {
        let index = attribute(node, "data-varco-image").parse::<usize>().ok()?;
        let image = self.images.get(index)?;
        image.valid().then_some((index, image))
    }

    pub fn root_style(&self) -> Style {
        selectors::parent(&self.body).map(|root| self.style(&root, "html", Style::default())).unwrap_or_default()
    }

    pub fn style(&self, node: &Handle, tag: &str, parent: Style) -> Style {
        let mut style = Style::inherited(parent, tag);
        if tag == "img" {
            // Presentation hints precede even a universal author selector.
            style.width = Length::html_dimension(&attribute(node, "width"));
            style.height = Length::html_dimension(&attribute(node, "height"));
        }
        let rules: Vec<_> = self.rules.iter().filter(|rule| rule.selector.matches(node)).collect();
        let inline = declarations(&attribute(node, "style"));
        // Specificity and source order are stable inside each importance level.
        for important in [false, true] {
            for property in rules.iter().flat_map(|rule| rule.declarations.iter()).chain(&inline) {
                if important == property.important {
                    style.apply(&property.name, &property.value, parent);
                }
            }
        }
        style.compute_units(parent);
        // Older built-in pages use sized anchors and spans as block controls.
        if style.display == Display::Auto {
            style.display = if style.width != Length::Auto || style.height != Length::Auto || style.padding != [Length::ZERO; 4] {
                Display::Block
            } else {
                Display::Inline
            };
        }
        style
    }
}
