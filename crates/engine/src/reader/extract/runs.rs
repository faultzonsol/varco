//! Normalize a paragraph just once. Link boundaries are UTF-8 byte offsets
//! into that text, so punctuation and spaces stay exactly where they occur.
use std::ops::Range;

use super::{Anchor, Block, Kind, MAX_LABEL, MAX_LINKS, Meta, Reader, Run, append};

pub(super) struct Span {
    range: Range<usize>,
    url: String,
    meta: Option<Meta>,
}

impl Reader<'_> {
    pub(super) fn finish_link(&mut self) {
        let Some(Anchor { start, fallback, image_alt, url, meta }) = self.anchor.take() else { return };
        if self.text[start..].trim().is_empty() && image_alt.is_none() {
            let limit = self.text_limit();
            append(&mut self.text, &fallback, limit);
        }
        let label = &self.text[start..];
        let first = self.text.len() - label.trim_start().len();
        let end = start + label.trim_end().len();
        if first >= end { return }
        if image_alt.as_deref() == Some(&self.text[first..end]) {
            self.text.truncate(start);
            return;
        }
        if self.link_count == MAX_LINKS {
            self.outside_link = true;
            return;
        }
        // The link label has a tighter budget than its paragraph. Any
        // remaining characters stay in place as ordinary, unlinked text.
        let end = if end - first > MAX_LABEL {
            self.outside_link = true;
            let boundary = self.text.floor_char_boundary(first + MAX_LABEL);
            first + self.text[first..boundary].trim_end().len()
        } else {
            end
        };
        self.links.push(Span { range: first..end, url, meta });
        self.link_count += 1;
    }

    pub(super) fn flush(&mut self) {
        // An anchor can wrap an entire heading or image. Carry an empty
        // opening tag across the boundary, but never carry a stale offset.
        if let Some(a) = &mut self.anchor && self.text[a.start..].trim().is_empty() {
            a.start = 0;
        } else {
            self.finish_link();
        }
        let mut text = std::mem::take(&mut self.text);
        if text.ends_with(' ') { text.pop(); }
        let kind = std::mem::replace(&mut self.kind, Kind::Text);
        let mut meta = self.meta.take();
        let links = std::mem::take(&mut self.links);
        let mixed = std::mem::take(&mut self.outside_link);
        if text.is_empty() && meta.as_ref().is_none_or(|m| m.id.is_empty()) {
            if self.anchor.is_some() { return }
            let Some(id) = self.pending_ids.first() else { return };
            meta = Some(Meta { tag: "p".into(), id: id.clone(), ..Default::default() });
        }

        let first = self.blocks.len();
        if links.is_empty() {
            let block = if let Some(meta) = meta {
                meta.element(Some(text), None)
            } else {
                match kind {
                    Kind::Title => Block::Title(text),
                    Kind::Heading(_) => Block::Heading(text),
                    Kind::Text => Block::Text(text),
                }
            };
            self.push(block);
        } else if !mixed && matches!(kind, Kind::Text) && meta.as_ref().is_none_or(|m| m.id.is_empty()) {
            // Menus and bare links keep their own attributes and hit targets.
            for link in links {
                let label = text[link.range].to_owned();
                self.push(if let Some(meta) = link.meta {
                    meta.element(Some(label), Some(link.url))
                } else {
                    Block::Link { label, url: link.url }
                });
            }
        } else {
            let mut meta = meta.unwrap_or_default();
            if meta.tag.is_empty() {
                meta.tag = match kind {
                    Kind::Heading(name) => name.to_string(),
                    _ => "p".into(),
                };
            }
            self.paragraph(meta, &text, links);
        }
        self.remember_targets(first);
    }

    fn paragraph(&mut self, meta: Meta, text: &str, links: Vec<Span>) {
        let Meta { tag, mut id, class, style } = meta;
        let mut runs = Vec::new();
        let mut at = 0;
        let mut bytes = tag.len() + id.len() + class.len() + style.len() + text.len();
        for link in links {
            // Keep the readable text even when the addresses exceed the byte budget.
            if !self.accepts(1, bytes + link.url.len()) { continue }
            bytes += link.url.len();
            if id.is_empty() && let Some(meta) = link.meta && self.accepts(1, bytes + meta.id.len()) {
                id = meta.id;
                bytes += id.len();
            }
            if at < link.range.start {
                runs.push(Run { text: text[at..link.range.start].to_owned(), url: None });
            }
            at = link.range.end;
            runs.push(Run { text: text[link.range].to_owned(), url: Some(link.url) });
        }
        if at < text.len() {
            runs.push(Run { text: text[at..].to_owned(), url: None });
        }
        self.push(Block::Rich { tag, id, class, style, runs });
    }
}
