//! The page owns its focus. A layout can be replaced while a field is being edited.
use std::rc::Rc;

use html5ever::{Attribute, QualName};
use markup5ever_rcdom::{Handle, NodeData};
use url::Url;

use super::document::attribute;
use super::layout::{Control, Layout};
use crate::{Element, Modifiers};

pub(super) fn tag(node: &Handle) -> &str {
    match &node.data {
        NodeData::Element { name, .. } => &name.local,
        _ => "",
    }
}

pub(super) fn has(node: &Handle, key: &str) -> bool {
    let NodeData::Element { attrs, .. } = &node.data else { return false };
    attrs.borrow().iter().any(|a| &*a.name.local == key)
}

pub(super) fn set(node: &Handle, key: &str, value: Option<&str>) {
    let NodeData::Element { attrs, .. } = &node.data else { return };
    let mut attrs = attrs.borrow_mut();
    attrs.retain(|a| &*a.name.local != key);
    if let Some(value) = value {
        attrs.push(Attribute { name: QualName::new(None, Default::default(), key.into()), value: value.into() });
    }
}

fn parent(node: &Handle) -> Option<Handle> {
    let weak = node.parent.take()?;
    let parent = weak.upgrade();
    node.parent.set(Some(weak));
    parent
}

pub(super) fn form(node: &Handle) -> Option<Handle> {
    if has(node, "form") {
        return None;
    }
    std::iter::successors(parent(node), parent).find(|p| tag(p) == "form")
}

pub fn editable(node: &Handle) -> bool {
    tag(node) == "input" && matches!(attribute(node, "type").to_ascii_lowercase().as_str(), "" | "text" | "search")
}

fn button(node: &Handle) -> bool {
    let kind = attribute(node, "type");
    match tag(node) {
        "button" => kind.is_empty() || kind.eq_ignore_ascii_case("submit"),
        "input" => kind.eq_ignore_ascii_case("submit"),
        _ => false,
    }
}

fn enabled(node: &Handle) -> bool {
    (editable(node) || button(node))
        && !has(node, "readonly")
        && !std::iter::successors(Some(node.clone()), parent).any(|p| {
            has(&p, "hidden") || has(&p, "inert") || has(&p, "disabled")
        })
}

fn available(field: &Control) -> bool {
    field.bounds.width > 0.0 && field.bounds.height > 0.0 && enabled(&field.node)
}

pub fn link(base: &str, href: &str) -> Option<String> {
    // Preserve the host's exact keys for absolute addresses, including about:.
    if Url::parse(href).is_ok() {
        Some(href.to_owned())
    } else {
        Some(Url::parse(base).ok()?.join(href).ok()?.into())
    }
}

/// Called only on explicit activation. Never turn a POST or an overriding submit
/// button into a GET, or include invisible fields in a user-visible address.
fn submit(layout: &Layout, active: &Handle, page: &str) -> Option<String> {
    let owner = form(active)?;
    let method = attribute(&owner, "method");
    if (!method.is_empty() && !method.eq_ignore_ascii_case("get")) || has(&owner, "target") {
        return None;
    }
    let mut nodes = vec![owner.clone()];
    while let Some(node) = nodes.pop() {
        if tag(&node) == "input" && attribute(&node, "type").eq_ignore_ascii_case("password") {
            return None;
        }
        nodes.extend(node.children.borrow().iter().cloned());
    }

    let fields = layout.controls.iter().filter(|c| {
        available(c) && form(&c.node).is_some_and(|f| Rc::ptr_eq(&f, &owner))
    });
    let pressed = if button(active) {
        Some(active)
    } else {
        fields.clone().find(|c| button(&c.node)).map(|c| &c.node)
    };
    if pressed.is_some_and(|n| ["formaction", "formmethod", "formtarget", "formenctype"].iter().any(|k| has(n, k))) {
        return None;
    }
    let action = attribute(&owner, "action");
    let mut url = if action.trim().is_empty() {
        Url::parse(page).ok()?
    } else {
        Url::parse(&link(page, action.trim())?).ok()?
    };
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.set_query(None);
    for field in fields {
        let node = &field.node;
        if !editable(node) && !pressed.is_some_and(|p| Rc::ptr_eq(p, node)) {
            continue;
        }
        let name = attribute(node, "name");
        let value = attribute(node, "value");
        if has(node, "required") && value.is_empty() {
            return None;
        }
        if !name.is_empty() {
            url.query_pairs_mut().append_pair(&name, &value);
            if url.as_str().len() > 2048 {
                return None;
            }
        }
    }
    (url.as_str().len() <= 2048).then(|| url.into())
}

#[derive(Default)]
pub struct Input {
    active: Option<Handle>,
    caret: usize,
    selected: bool,
}

impl Input {
    pub fn clear(&mut self) {
        if let Some(node) = self.active.take() {
            for attr in ["data-varco-focus", "data-varco-selected", "data-varco-caret"] {
                set(&node, attr, None);
            }
        }
        self.selected = false;
    }

    fn mark(&self) {
        if let Some(node) = &self.active {
            set(node, "data-varco-focus", Some("true"));
            set(node, "data-varco-caret", Some(&self.caret.to_string()));
            set(node, "data-varco-selected", self.selected.then_some("true"));
        }
    }

    pub fn bounds<'a>(&self, layout: &'a Layout) -> Option<&'a Element> {
        let node = self.active.as_ref()?;
        layout.controls.iter().find(|c| Rc::ptr_eq(&c.node, node)).map(|c| &c.bounds)
    }

    #[cfg(feature = "scripting")]
    pub fn active(&self) -> Option<Handle> {
        self.active.clone()
    }

    pub fn focused(&self) -> bool {
        self.active.is_some()
    }

    pub fn editing(&self) -> bool {
        self.active.as_ref().is_some_and(editable)
    }

    pub fn focus(&mut self, node: Option<&Handle>) {
        self.clear();
        if let Some(node) = node.filter(|n| enabled(n)) {
            self.caret = attribute(node, "value").len();
            self.active = Some(node.clone());
            self.mark();
        }
    }

    pub fn tab(&mut self, layout: &Layout, reverse: bool) {
        let mut order: Vec<_> = layout.controls.iter()
            .filter(|c| available(c) && attribute(&c.node, "tabindex") != "-1").collect();
        if reverse {
            order.reverse();
        }
        let current = order.iter().position(|c| self.active.as_ref().is_some_and(|n| Rc::ptr_eq(n, &c.node)));
        let next = current.and_then(|i| order.get(i + 1)).or_else(|| order.first());
        self.focus(next.map(|c| &c.node));
    }

    pub fn submit(&self, layout: &Layout, page: &str) -> Option<String> {
        let node = self.active.as_ref()?;
        if !layout.controls.iter().any(|c| Rc::ptr_eq(&c.node, node) && available(c)) {
            return None;
        }
        submit(layout, node, page)
    }

    pub fn insert(&mut self, text: &str) -> bool {
        let Some(node) = self.active.as_ref().filter(|n| editable(n) && enabled(n)) else { return false };
        if text.is_empty() || text.chars().any(char::is_control) {
            return false;
        }
        let mut value = if self.selected { String::new() } else { attribute(node, "value") };
        let limit = attribute(node, "maxlength").parse::<usize>().unwrap_or(4096);
        if value.len() + text.len() > 16384 || value.encode_utf16().count() + text.encode_utf16().count() > limit {
            return false;
        }
        let at = if self.selected { 0 } else { self.caret };
        if !value.is_char_boundary(at) {
            return false;
        }
        value.insert_str(at, text);
        self.caret = at + text.len();
        self.selected = false;
        set(node, "value", Some(&value));
        self.mark();
        true
    }

    pub fn key(&mut self, key: &str, modifiers: Modifiers) -> bool {
        let Some(node) = self.active.as_ref().filter(|n| editable(n) && enabled(n)) else { return false };
        if modifiers.ctrl || modifiers.meta || modifiers.alt {
            if !modifiers.alt && key.eq_ignore_ascii_case("a") {
                self.selected = true;
                self.mark();
                return true;
            }
            return false;
        }
        let mut value = attribute(node, "value");
        if !value.is_char_boundary(self.caret) {
            self.caret = value.len();
        }
        let prev = value[..self.caret].char_indices().next_back().map_or(0, |(i, _)| i);
        let next = self.caret + value[self.caret..].chars().next().map_or(0, char::len_utf8);
        match key {
            "Home" => self.caret = 0,
            "End" => self.caret = value.len(),
            "ArrowLeft" => self.caret = if self.selected { 0 } else { prev },
            "ArrowRight" => self.caret = if self.selected { value.len() } else { next },
            "Delete" | "Backspace" => {
                let range = if self.selected { 0..value.len() }
                    else if key == "Delete" { self.caret..next }
                    else { prev..self.caret };
                self.caret = range.start;
                value.replace_range(range, "");
                set(node, "value", Some(&value));
            }
            _ => return key.chars().count() == 1 && self.insert(key),
        }
        self.selected = false;
        self.mark();
        true
    }
}
