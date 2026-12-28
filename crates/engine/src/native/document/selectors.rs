//! Compound selectors, descendant and child combinators. Reject an unsupported
//! selector in full so its declarations cannot accidentally match more nodes.

use markup5ever_rcdom::{Handle, NodeData};
use super::attribute;

#[derive(Default)]
struct Part {
    tag: String,
    ids: Vec<String>,
    classes: Vec<String>,
    attrs: Vec<(String, Option<String>)>,
    child: bool,
    has: Vec<Part>,
}

impl Part {
    fn parse(mut input: &str, child: bool) -> Option<Self> {
        let mut part = Part { child, ..Self::default() };
        while !input.is_empty() {
            if let Some(after) = input.strip_prefix(":has(") {
                let (query, tail) = after.split_once(')')?;
                let direct = query.trim().strip_prefix('>');
                let test = direct.unwrap_or(query).trim();
                if test.is_empty() || test.contains('(') { return None }
                part.has.push(Self::parse(test, direct.is_some())?);
                input = tail;
                continue;
            }
            if let Some(after) = input.strip_prefix('[') {
                let (test, tail) = after.split_once(']')?;
                let (key, value) = match test.split_once('=') {
                    Some((key, val)) => (key, Some(val.trim_matches(['\'', '"']).to_owned())),
                    None => (test, None),
                };
                if key.is_empty() || !key.chars().all(ident) { return None }
                part.attrs.push((key.to_ascii_lowercase(), value));
                input = tail;
                continue;
            }
            let prefix = input.as_bytes()[0];
            if prefix == b'*' {
                if !part.tag.is_empty() { return None }
                part.tag.push('*');
                input = &input[1..];
                continue;
            }
            if matches!(prefix, b'#' | b'.') { input = &input[1..] }
            let (word, rest) = input.split_at(input.find(|c| !ident(c)).unwrap_or(input.len()));
            if word.is_empty() { return None }
            match prefix {
                b'#' => part.ids.push(word.to_owned()),
                b'.' => part.classes.push(word.to_owned()),
                _ if part.tag.is_empty() => part.tag = word.to_ascii_lowercase(),
                _ => return None,
            }
            input = rest;
        }
        Some(part)
    }

    fn matches(&self, node: &Handle) -> bool {
        let NodeData::Element { name, attrs, .. } = &node.data else { return false };
        if !self.tag.is_empty() && self.tag != "*" && self.tag != *name.local { return false }
        if !self.ids.is_empty() {
            let id = attribute(node, "id");
            if self.ids.iter().any(|wanted| wanted != &id) { return false }
        }
        if !self.classes.is_empty() {
            let classes = attribute(node, "class");
            if !self.classes.iter().all(|wanted| classes.split_ascii_whitespace().any(|class| class == wanted)) { return false }
        }
        self.has.iter().all(|query| query.has_match_below(node))
            && self.attrs.iter().all(|(key, value)| attrs.borrow().iter().any(|a| {
                &*a.name.local == key && value.as_ref().is_none_or(|v| v == &*a.value)
            }))
    }

    fn has_match_below(&self, node: &Handle) -> bool {
        // Re-evaluate the live subtree after every mutation. The argument is
        // a single compound selector, never another relational pseudo-class.
        let mut pending = node.children.borrow().clone();
        while let Some(element) = pending.pop() {
            if self.matches(&element) { return true }
            if !self.child { pending.extend(element.children.borrow().iter().cloned()) }
        }
        false
    }
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

pub(super) fn parent(node: &Handle) -> Option<Handle> {
    let weak = node.parent.take()?;
    let handle = weak.upgrade();
    node.parent.set(Some(weak));
    handle
}

pub(crate) struct Selector(Vec<Part>);

impl Selector {
    pub fn parse(input: &str) -> Option<Self> {
        let mut parts = Vec::new();
        let mut child = false;
        let mut start = 0;
        let mut close = None;
        for (i, ch) in input.char_indices().chain(std::iter::once((input.len(), ' '))) {
            if let Some(end) = close {
                if ch == end { close = None }
                continue;
            }
            if ch == '(' { close = Some(')') }
            if ch == '[' { close = Some(']') }
            if ch != '>' && !ch.is_ascii_whitespace() { continue }
            if start != i {
                parts.push(Part::parse(&input[start..i], child)?);
                child = false;
            }
            if ch == '>' {
                if child || parts.is_empty() { return None }
                child = true;
            }
            start = i + 1;
        }
        if close.is_some() { return None }
        (!child && !parts.is_empty()).then_some(Self(parts))
    }

    pub fn specificity(&self) -> (usize, usize, usize) {
        self.0.iter().flat_map(|part| std::iter::once(part).chain(&part.has)).fold((0, 0, 0), |(ids, classes, tags), part| {
            let typed = !(part.tag.is_empty() || part.tag == "*");
            (ids + part.ids.len(), classes + part.classes.len() + part.attrs.len(), tags + usize::from(typed))
        })
    }

    pub fn matches(&self, node: &Handle) -> bool {
        if let [simple] = &self.0[..] { return simple.matches(node) }
        // Work from the subject towards the root. Remember every possible match
        // for the next part: a closer ancestor can fail a subsequent '>' test.
        let mut candidates = vec![node.clone()];
        for (i, part) in self.0.iter().enumerate().rev() {
            candidates.retain(|candidate| part.matches(candidate));
            if candidates.is_empty() { return false }
            if i == 0 { return true }
            if part.child {
                candidates = candidates.iter().filter_map(parent).collect();
            } else {
                let mut ancestor = parent(&candidates[0]);
                candidates.clear();
                while let Some(node) = ancestor {
                    ancestor = parent(&node);
                    candidates.push(node);
                }
            }
        }
        false
    }
}
