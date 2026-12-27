/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: what an origin shares between its pages and keeps on the disk without a thread of
//! Servo's to look after it: the caches, the service workers' registrations, the Web Locks. It is
//! in the app's process, and the pages, which are in several and have no files, ask for it.

#![allow(missing_docs)]

use http::header::{HeaderMap, VARY};
use net_traits::CustomResponseHead;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{GenericSender, GenericSharedMemory};
use servo_base::id::{PipelineId, WorkerId};
use servo_url::{ImmutableOrigin, ServoUrl};

/// Whose something is: an origin's, on private pages (`true`) or on the others.
pub type Keeper = (bool, ImmutableOrigin);

/// What a page asks. Those with a sender are answered there.
#[derive(Debug, Deserialize, Serialize)]
pub enum Ask {
    Caches(Keeper, AskCaches),
    Locks(Keeper, AskLocks),
    /// The page or the worker is gone, or sleeps behind another: its locks go to who waits.
    LocksGone(LockClient),
    /// The registrations of an origin's service workers, as [`Ask::KeepWorkers`] left them.
    ReadWorkers(Keeper, GenericSender<Option<Vec<u8>>>),
    /// Without any, `None`.
    KeepWorkers(Keeper, Option<Vec<u8>>),
}

/// The Cache API. A cache that is open has a number, which is of the process that opened it.
#[derive(Debug, Deserialize, Serialize)]
pub enum AskCaches {
    Names(GenericSender<Vec<String>>),
    /// Makes it, when there is none with this name.
    Open(String, GenericSender<u64>),
    /// Who has it open goes on with it.
    Delete(String, GenericSender<bool>),
    /// The first response for a request, in one of the caches or in the first that has it.
    Find(Option<String>, Query, GenericSender<Option<Item>>),
    /// Those for a request, or all, one after the other and `None` at the end; at most so many.
    Items(u64, Option<Query>, usize, GenericSender<Option<Item>>),
    /// The requests of those.
    Keys(u64, Option<Query>, GenericSender<Vec<Key>>),
    /// `false` when it is too much for an origin.
    Put(u64, Item, GenericSender<bool>),
    /// Whether there were any.
    Remove(u64, Query, GenericSender<bool>),
    Close(u64),
}

/// The request of an item: a GET, without its fragment.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Key {
    pub url: ServoUrl,
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    pub headers: HeaderMap,
}

/// An item of a <https://w3c.github.io/ServiceWorker/#dfn-request-response-list>
#[derive(Debug, Deserialize, Serialize)]
pub struct Item {
    pub key: Key,
    /// All of it, even when the page may not see it.
    pub head: CustomResponseHead,
    pub body: Body,
}

#[derive(Debug, Deserialize, Serialize)]
pub enum Body {
    /// The response has none.
    None,
    Whole(GenericSharedMemory),
    /// It could not be read.
    Lost,
}

/// What a request asks of the items.
#[derive(Debug, Deserialize, Serialize)]
pub struct Query {
    pub is_get: bool,
    pub key: Key,
    pub ignore_search: bool,
    pub ignore_vary: bool,
}

impl Query {
    /// <https://w3c.github.io/ServiceWorker/#request-matches-cached-item>
    pub fn matches(&self, key: &Key, head: &CustomResponseHead) -> bool {
        let (mut wanted, mut known) = (self.key.url.as_url().clone(), key.url.as_url().clone());
        if self.ignore_search {
            wanted.set_query(None);
            known.set_query(None);
        }
        if !self.is_get || wanted != known {
            return false;
        }
        self.ignore_vary ||
            head.headers
                .get_all(VARY)
                .iter()
                .filter_map(|value| value.to_str().ok())
                .flat_map(|value| value.split(','))
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .all(|name| {
                    name != "*" &&
                        self.key
                            .headers
                            .get_all(name)
                            .iter()
                            .eq(key.headers.get_all(name).iter())
                })
    }
}

/// The Web Locks.
#[derive(Debug, Deserialize, Serialize)]
pub enum AskLocks {
    /// It is answered with [`crate::apart::ToPages::LockAnswer`].
    Request {
        name: String,
        /// Of the process that asks.
        id: u64,
        client: LockClient,
        is_shared: bool,
        if_available: bool,
        steal: bool,
    },
    /// It is given back, or no longer wanted.
    Release(String, u64),
    /// <https://w3c.github.io/web-locks/#snapshot-the-lock-state>: held, then waiting.
    Snapshot(GenericSender<(Vec<LockInfo>, Vec<LockInfo>)>),
}

/// The page, or the worker of a page, that asks for a lock.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct LockClient {
    pub pipeline: PipelineId,
    pub worker: Option<WorkerId>,
}

/// A lock, held or waited for.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LockInfo {
    pub name: String,
    pub is_shared: bool,
    pub client: LockClient,
}

/// What the one who asked for a lock is told.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum LockAnswer {
    Granted,
    /// `ifAvailable`, and it is not.
    NotAvailable,
    /// Another took it with `steal`.
    Stolen,
}
