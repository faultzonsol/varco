//! A track's coded frames, by time.
//!
//! They are kept in groups that each start with a key frame, since that is
//! what can be decoded: a frame that goes takes with it the rest of its
//! group.

use std::ops::Range;
use std::sync::Arc;

use crate::{Config, Data, Micros, SECOND};

#[derive(Clone, Debug)]
pub struct Frame {
    pub pts: Micros,
    pub duration: Micros,
    pub key: bool,
    pub data: Data,
    pub config: Arc<Config>,
}

impl Frame {
    pub fn end(&self) -> Micros {
        self.pts + self.duration
    }
}

#[derive(Debug)]
struct Group {
    id: u64,
    /// In decoding order; the first is the key frame.
    frames: Vec<Frame>,
    start: Micros,
    end: Micros,
    bytes: usize,
}

impl Group {
    fn measure(&mut self) {
        self.start = self.frames.iter().map(|f| f.pts).min().unwrap_or(0);
        self.end = self.frames.iter().map(Frame::end).max().unwrap_or(0);
        self.bytes = self.frames.iter().map(|f| f.data.size()).sum();
    }

    /// Without the frames shown in `gone`, and the ones after them.
    fn cut(&mut self, gone: &Range<Micros>) -> bool {
        if self.start >= gone.end || self.end <= gone.start {
            return false;
        }
        let Some(first) = self.frames.iter().position(|f| gone.contains(&f.pts)) else {
            return false;
        };
        self.frames.truncate(first);
        self.measure();
        true
    }
}

/// Where a reader is: what it was last given.
#[derive(Clone, Debug)]
pub struct Cursor {
    group: u64,
    next: usize,
    /// Up to here it has everything.
    pub end: Micros,
}

pub enum Next {
    Frame(Frame),
    /// The same time is now in other frames, from another key frame on.
    Moved,
    /// Not there (yet).
    Nothing,
}

#[derive(Debug, Default)]
pub struct Buffer {
    /// By start time, not overlapping but for frames cut short.
    groups: Vec<Group>,
    /// The group being appended.
    open: Option<u64>,
    last_id: u64,
    /// The longest frame seen: how large a hole is no hole.
    longest: Micros,
}

impl Buffer {
    /// Two frames this far apart are still one after the other.
    fn slack(&self) -> Micros {
        (self.longest * 2).clamp(2_000, SECOND / 4)
    }

    fn drop_empty(&mut self) {
        let open = self.open;
        self.groups.retain(|g| !g.frames.is_empty());
        if open.is_some_and(|id| !self.groups.iter().any(|g| g.id == id)) {
            self.open = None;
        }
    }

    /// The frames shown in `gone` go, with those that need them. What is cut
    /// can no longer grow.
    pub fn remove(&mut self, gone: Range<Micros>) {
        for g in &mut self.groups {
            if g.cut(&gone) && self.open == Some(g.id) {
                self.open = None;
            }
        }
        self.drop_empty();
    }

    /// The next frame in decoding order. False when it needs a key frame
    /// that is not there.
    pub fn push(&mut self, frame: Frame) -> bool {
        self.longest = self.longest.max(frame.duration.min(SECOND));
        if !frame.key {
            let Some(at) = self.open.and_then(|id| self.groups.iter().rposition(|g| g.id == id)) else {
                return false;
            };
            let g = &mut self.groups[at];
            g.start = g.start.min(frame.pts);
            g.end = g.end.max(frame.end());
            g.bytes += frame.data.size();
            g.frames.push(frame);
            return true;
        }
        self.last_id += 1;
        let group =
            Group { id: self.last_id, start: frame.pts, end: frame.end(), bytes: frame.data.size(), frames: vec![frame] };
        self.open = Some(group.id);
        let at = self.groups.partition_point(|g| g.start <= group.start);
        self.groups.insert(at, group);
        true
    }

    /// The next frame starts a group of its own.
    pub fn close(&mut self) {
        self.open = None;
    }

    pub fn clear(&mut self) {
        self.groups.clear();
        self.open = None;
    }

    pub fn bytes(&self) -> usize {
        self.groups.iter().map(|g| g.bytes).sum()
    }

    pub fn end(&self) -> Option<Micros> {
        self.groups.iter().map(|g| g.end).max()
    }

    /// The highest time a frame is shown at.
    pub fn last_start(&self) -> Option<Micros> {
        self.groups.iter().flat_map(|g| g.frames.iter().map(|f| f.pts)).max()
    }

    pub fn ranges(&self) -> Vec<Range<Micros>> {
        let slack = self.slack();
        let mut out: Vec<Range<Micros>> = Vec::new();
        for g in &self.groups {
            match out.last_mut() {
                Some(last) if g.start <= last.end + slack => last.end = last.end.max(g.end),
                _ => out.push(g.start..g.end),
            }
        }
        out
    }

    /// Where to start decoding for a picture (or sound) at `at`: a little
    /// hole before what is there is stepped over.
    pub fn seek(&self, at: Micros) -> Option<Cursor> {
        // The first frames of a stream are often not at zero.
        let ahead = if at < SECOND { SECOND } else { self.slack().max(SECOND / 10) };
        let after = self.groups.partition_point(|g| g.start <= at);
        let here = self.groups[..after].iter().rev().find(|g| g.end > at);
        let group = here.or_else(|| self.groups.get(after).filter(|g| g.start <= at + ahead))?;
        Some(Cursor { group: group.id, next: 0, end: group.start.min(at) })
    }

    pub fn next(&self, cursor: &mut Cursor) -> Next {
        let at = self.groups.iter().position(|g| g.id == cursor.group);
        let Some(at) = at.filter(|at| cursor.next <= self.groups[*at].frames.len()) else {
            // Replaced or gone.
            return if self.seek(cursor.end).is_some() { Next::Moved } else { Next::Nothing };
        };
        let group = &self.groups[at];
        if let Some(frame) = group.frames.get(cursor.next) {
            cursor.next += 1;
            cursor.end = cursor.end.max(frame.end());
            return Next::Frame(frame.clone());
        }
        let Some(next) = self.groups[at + 1..].iter().find(|g| g.end > cursor.end) else {
            return Next::Nothing;
        };
        if next.start > cursor.end + self.slack() {
            return Next::Nothing;
        }
        // It takes over before the end of what was read: from there on only.
        if next.start + self.slack() < cursor.end {
            return Next::Moved;
        }
        let frame = &next.frames[0];
        *cursor = Cursor { group: next.id, next: 1, end: cursor.end.max(frame.end()) };
        Next::Frame(frame.clone())
    }

    /// Frees `bytes` or more where it is missed least: what was played, up to
    /// `keep` (whole groups), then what is furthest ahead of it.
    pub fn evict(&mut self, bytes: usize, keep: Range<Micros>) -> usize {
        let mut freed = 0;
        while freed < bytes && self.groups.len() > 1 && self.groups[0].end <= keep.start {
            freed += self.groups.remove(0).bytes;
        }
        while freed < bytes && self.groups.last().is_some_and(|g| g.start >= keep.end && Some(g.id) != self.open) {
            freed += self.groups.pop().map_or(0, |g| g.bytes);
        }
        self.drop_empty();
        freed
    }
}
