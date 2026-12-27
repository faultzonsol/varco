//! What the page does to its [`Source`], for a second one in another process that is to hold the same: the page
//! keeps its own, which answers it at once, without the frames' bytes; the player reads the other.

use serde::{Deserialize, Serialize};

use crate::Source;
use crate::kind::Kind;

/// Each is the method of [`Source`] with its name. Buffers have the same numbers in both: they are counted.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum Change {
    Add(Kind),
    RemoveBuffer(u64),
    Append(u64, #[serde(with = "serde_bytes")] Vec<u8>),
    MakeRoom(u64, usize, f64),
    ResetParser(u64),
    ChangeType(u64, Kind),
    Remove(u64, f64, f64),
    SetOffset(u64, f64),
    SetSequence(u64, bool),
    SetWindow(u64, f64, f64),
    SetDuration(Option<f64>),
    SetEnded(bool),
    Close,
}

/// Where the changes of a source go.
#[derive(Default)]
pub(crate) enum Mirror {
    /// Nowhere: there is only this one.
    #[default]
    None,
    /// The other is not there yet.
    Waits(Vec<Change>),
    There(Box<dyn Fn(Change) + Send>),
}

impl Mirror {
    pub(crate) fn hear(&mut self, change: impl FnOnce() -> Change) {
        match self {
            Mirror::None => {}
            Mirror::Waits(changes) => changes.push(change()),
            Mirror::There(tell) => tell(change()),
        }
    }
}

impl Source {
    /// The page's, when its player is in another process ([`Source::mirror`]).
    pub fn apart() -> Self {
        Self::with_mirror(Mirror::Waits(Vec::new()))
    }

    /// `tell` hears all that was done to this one, from its beginning on. Only the first is heard.
    pub fn mirror(&self, tell: impl Fn(Change) + Send + 'static) {
        self.with_mirror_of(|mirror| {
            if let Mirror::Waits(changes) = mirror {
                std::mem::take(changes).into_iter().for_each(&tell);
                *mirror = Mirror::There(Box::new(tell));
            }
        });
    }

    /// What was done to the other. A page may say anything: what makes no sense changes nothing.
    pub fn apply(&self, change: Change) {
        match change {
            Change::Add(kind) => drop(self.add(kind)),
            Change::RemoveBuffer(buffer) => self.remove_buffer(buffer),
            Change::Append(buffer, bytes) => drop(self.append(buffer, bytes)),
            Change::MakeRoom(buffer, more, position) => drop(self.make_room(buffer, more, position)),
            Change::ResetParser(buffer) => self.reset_parser(buffer),
            Change::ChangeType(buffer, kind) => self.change_type(buffer, kind),
            Change::Remove(buffer, from, to) => self.remove(buffer, from, to),
            Change::SetOffset(buffer, offset) => self.set_offset(buffer, offset),
            Change::SetSequence(buffer, sequence) => self.set_sequence(buffer, sequence),
            Change::SetWindow(buffer, from, to) => self.set_window(buffer, from, to),
            Change::SetDuration(duration) => self.set_duration(duration),
            Change::SetEnded(ended) => self.set_ended(ended),
            Change::Close => self.close(),
        }
    }
}
