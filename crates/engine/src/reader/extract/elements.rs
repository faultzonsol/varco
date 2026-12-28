//! A small structural vocabulary. The parent still validates every tag and
//! escapes all fields, including data returned by the isolated parser.
use super::{Block, Kind, MAX_BLOCKS, MAX_STYLE_BYTES, Reader, Tag, attr};
use html5ever::LocalName;

const DEPTH: usize = 8;

#[derive(Default)]
pub(super) struct Meta {
    pub(super) tag: String,
    pub(super) id: String,
    pub(super) class: String,
    pub(super) style: String,
}

impl Meta {
    pub(super) fn element(self, text: Option<String>, url: Option<String>) -> Block {
        Block::Element { tag: self.tag, id: self.id, class: self.class, style: self.style, text, url }
    }
}

#[derive(Default)]
pub(super) struct Containers {
    open: Vec<(LocalName, bool)>,
    extra: usize,
    pub(super) ends: usize,
}

impl Reader<'_> {
    pub(super) fn metadata(&self, tag: &Tag) -> Option<Meta> {
        let field = |key, max| attr(tag, key).map(str::trim).filter(|s| s.len() <= max).unwrap_or("").to_owned();
        let id = field("id", 64);
        let class = field("class", 256);
        let style = field("style", 1024.min(MAX_STYLE_BYTES - self.style_bytes));
        // A stylesheet may target the tag itself even in the absence of attributes.
        if self.sheets == 0 && self.style_bytes == 0 && id.is_empty() && class.is_empty() && style.is_empty() {
            return None;
        }
        Some(Meta { tag: tag.name.to_string(), id, class, style })
    }

    // Keep an inline id on the paragraph if possible. A linked anchor can
    // also get its own block, so wait for flush before deciding it needs an alias.
    pub(super) fn inline_target(&mut self, tag: &Tag) {
        let legacy = if &*tag.name == "a" { attr(tag, "name") } else { None };
        for id in [attr(tag, "id"), legacy].into_iter().flatten().map(str::trim) {
            if id.is_empty() || id.len() > 64 || matches!(self.kind, Kind::Title) { continue }
            if self.anchor.is_none() {
                let meta = self.meta.get_or_insert_with(|| Meta {
                    tag: match &self.kind {
                        Kind::Heading(name) => name.to_string(),
                        _ => "p".into(),
                    },
                    ..Default::default()
                });
                if meta.id.is_empty() {
                    meta.id = id.to_owned();
                }
                if meta.id == id { continue }
            }
            if self.pending_ids.len() + self.targets.len() < MAX_BLOCKS
                && !self.pending_ids.iter().any(|old| old == id) {
                self.pending_ids.push(id.to_owned());
            }
        }
    }

    pub(super) fn remember_targets(&mut self, first: usize) {
        let paragraph = &self.blocks[first..];
        for id in self.pending_ids.drain(..) {
            let present = paragraph.iter().any(|block| match block {
                Block::Element { id: used, .. } | Block::Rich { id: used, .. } => *used == id,
                _ => false,
            });
            if !paragraph.is_empty() && !present {
                self.targets.push((first, id));
            }
        }
    }

    // Reserve capacity for the entire document before spending any of the
    // remaining block or byte budget on extra fragment destinations.
    pub(super) fn insert_targets(&mut self) {
        let mut inserted = 0;
        for (index, id) in std::mem::take(&mut self.targets) {
            if self.accepts(1, id.len()) {
                self.bytes += id.len();
                self.blocks.insert(index + inserted, Block::Target(id));
                inserted += 1;
            }
        }
    }

    pub(super) fn open(&mut self, tag: &Tag) {
        if self.containers.open.len() >= DEPTH {
            self.containers.extra += 1;
            return;
        }
        let mut emitted = false;
        if let Some(meta) = self.metadata(tag) {
            let block = meta.element(None, None);
            // Reserve the matching end at the same time. Neither malformed
            // input nor an exhausted output budget can leave a container open.
            if self.accepts(2, block.bytes() + tag.name.len()) {
                self.push(block);
                self.containers.ends += 1;
                self.bytes += tag.name.len();
                emitted = true;
            }
        }
        self.containers.open.push((tag.name.clone(), emitted));
    }

    pub(super) fn close(&mut self, name: &LocalName) {
        if self.containers.extra > 0 {
            self.containers.extra -= 1;
        } else if let Some(depth) = self.containers.open.iter().rposition(|(tag, _)| tag == name) {
            self.close_to(depth);
        }
    }

    pub(super) fn close_to(&mut self, depth: usize) {
        while self.containers.open.len() > depth {
            let (tag, emitted) = self.containers.open.pop().unwrap();
            if emitted {
                self.containers.ends -= 1;
                self.blocks.push(Block::End(tag.to_string()));
            }
        }
    }
}
