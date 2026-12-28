//! Fragment navigation keeps the live DOM, form values and script realm. Each
//! history entry retains its own scroll offset, even after leaving the document.

use std::rc::Rc;
use url::Url;

use super::{Event, Incoming, Layout, Page, Picture, Sources, TabId};

pub(super) struct Visit {
    pub url: String,
    pub scroll: f32,
    // Comparing URLs alone would also reuse the wrong DOM after A -> B -> A.
    document: Rc<()>,
    // Resolve only after layout is available. A hidden tab or a frame awaiting
    // acknowledgement can defer this until after the load completes.
    seek: bool,
}

impl Visit {
    pub fn new(url: String) -> Self {
        Self { seek: url.contains('#'), url, scroll: 0., document: Rc::new(()) }
    }

    pub fn resource(&self) -> &str {
        self.url.split_once('#').map_or(&self.url, |(url, _)| url)
    }

    pub fn arrived(&mut self, mut final_url: String) {
        if !final_url.contains('#') && let Some((_, fragment)) = self.url.split_once('#') {
            final_url.push('#');
            final_url.push_str(fragment);
        }
        if final_url != self.url {
            *self = Self::new(final_url);
        }
    }

    pub fn position(&mut self, layout: &Layout, viewport_height: f32) {
        if std::mem::take(&mut self.seek) {
            let fragment = self.url.split_once('#').map_or("", |(_, fragment)| fragment);
            if let Some(y) = layout.fragment_y(fragment) { self.scroll = y }
        }
        self.scroll = self.scroll.clamp(0., (layout.height - viewport_height).max(0.));
    }
}

fn same_resource(a: &str, b: &str) -> bool {
    if a == b { return true }
    // A relative HTTP link can normalize an empty path to a slash or omit
    // a default port. Other schemes can be opaque host-defined resource keys.
    matches!((Url::parse(a), Url::parse(b)), (Ok(a), Ok(b)) if matches!(a.scheme(), "http" | "https") && a == b)
}

impl Page {
    pub(super) fn jump(&mut self, tab: TabId, url: &str, out: &impl Fn(Incoming)) -> bool {
        let current = &self.history[self.at];
        if self.doc.is_none() || (!url.contains('#') && !current.url.contains('#')) {
            return false;
        }
        let resource = url.split_once('#').map_or(url, |(resource, _)| resource);
        if !same_resource(current.resource(), resource) { return false }
        if current.url == url {
            // Clicking the same anchor again realigns it after manual scrolling.
            self.history[self.at].seek = true;
        } else {
            let next = Visit { url: url.into(), scroll: current.scroll, document: current.document.clone(), seek: true };
            self.history.truncate(self.at + 1);
            self.history.push(next);
            self.at += 1;
        }
        self.show_visit(tab, out);
        true
    }

    fn show_visit(&mut self, tab: TabId, out: &impl Fn(Incoming)) {
        self.reset_pointer(tab, out);
        #[cfg(feature = "scripting")]
        if let Some(runtime) = &self.runtime {
            runtime.set_url(&self.history[self.at].url);
        }
        if self.input.focused() {
            self.input.clear();
            self.reflow = true;
            self.report_field(tab, out);
        }
        self.last = Picture::default();
        self.dirty = true;
        out(Incoming::Event(Event::Url { tab, url: self.history[self.at].url.clone() }));
        out(Incoming::Event(Event::History { tab, back: self.at > 0, forward: self.at + 1 < self.history.len() }));
    }

    pub(super) fn go(&mut self, tab: TabId, delta: i32, sources: &Sources<'_>, out: &impl Fn(Incoming)) {
        // Match the default backend: zero reloads, a large step stops at either end.
        let at = self.at.saturating_add_signed(delta as isize).min(self.history.len() - 1);
        if at != self.at {
            let same = Rc::ptr_eq(&self.history[at].document, &self.history[self.at].document);
            self.at = at;
            if same && self.doc.is_some() {
                self.show_visit(tab, out);
                return;
            }
            self.last = Picture::default();
        } else if delta != 0 {
            return;
        }
        self.load(tab, sources, out);
    }
}
