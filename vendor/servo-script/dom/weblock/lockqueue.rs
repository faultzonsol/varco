/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Who holds which lock and who waits for it, for every page and worker: the pages of an
//! origin share its locks, whatever tab they are in, and here they all run in one process.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard};

use servo_base::id::{PipelineId, WorkerId};
use servo_url::ImmutableOrigin;

use crate::dom::bindings::codegen::Bindings::LockManagerBinding::LockMode;

/// What the one who asked for a lock is told.
#[derive(Clone, Copy)]
pub(crate) enum Answer {
    Granted,
    /// `ifAvailable`, and it is not.
    NotAvailable,
    /// Another took it with `steal`.
    Stolen,
}

/// The page, or the worker of a page, that asks.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Client {
    pub(crate) pipeline: PipelineId,
    pub(crate) worker: Option<WorkerId>,
}

pub(crate) struct Request {
    pub(crate) id: u64,
    pub(crate) client: Client,
    pub(crate) mode: LockMode,
    /// Queues a task where the lock was asked for: it runs none of the page's code here.
    pub(crate) answer: Box<dyn Fn(Answer) + Send>,
}

/// The requests for one name: those granted, and those that wait in order.
#[derive(Default)]
struct Name {
    held: Vec<Request>,
    waiting: VecDeque<Request>,
}

type Names = HashMap<(ImmutableOrigin, String), Name>;

fn names() -> MutexGuard<'static, Names> {
    static NAMES: LazyLock<Mutex<Names>> = LazyLock::new(Default::default);
    NAMES.lock().unwrap_or_else(|error| error.into_inner())
}

impl Name {
    /// <https://w3c.github.io/web-locks/#grantable>, for the first in the queue.
    fn can_grant(&self, mode: LockMode) -> bool {
        match mode {
            LockMode::Exclusive => self.held.is_empty(),
            LockMode::Shared => self.held.iter().all(|held| held.mode == LockMode::Shared),
        }
    }

    /// <https://w3c.github.io/web-locks/#process-the-lock-request-queue>
    fn process(&mut self) {
        while let Some(request) = self.waiting.pop_front() {
            if !self.can_grant(request.mode) {
                self.waiting.push_front(request);
                break;
            }
            (request.answer)(Answer::Granted);
            self.held.push(request);
        }
    }
}

/// <https://w3c.github.io/web-locks/#request-a-lock>
pub(crate) fn request(
    origin: ImmutableOrigin,
    name: String,
    request: Request,
    if_available: bool,
    steal: bool,
) {
    let mut names = names();
    let name = names.entry((origin, name)).or_default();
    if steal {
        for held in name.held.drain(..) {
            (held.answer)(Answer::Stolen);
        }
        name.waiting.push_front(request);
    } else if if_available && !(name.waiting.is_empty() && name.can_grant(request.mode)) {
        return (request.answer)(Answer::NotAvailable);
    } else {
        name.waiting.push_back(request);
    }
    name.process();
}

/// The lock is given back, or no longer wanted.
pub(crate) fn release(origin: ImmutableOrigin, name: String, id: u64) {
    forget(|key, request| request.id == id && key.0 == origin && key.1 == name);
}

/// The page or the worker is gone, or sleeps behind another: its locks go to who waits.
/// A page brought back does not get them again.
pub(crate) fn client_gone(client: Client) {
    forget(|_, request| request.client == client);
}

fn forget(gone: impl Fn(&(ImmutableOrigin, String), &Request) -> bool) {
    names().retain(|key, name| {
        let before = name.held.len() + name.waiting.len();
        name.held.retain(|request| !gone(key, request));
        name.waiting.retain(|request| !gone(key, request));
        if name.held.len() + name.waiting.len() != before {
            name.process();
        }
        !name.held.is_empty()
    });
}

/// A lock, held or waited for: its name, its mode and whose it is.
pub(crate) type Info = (String, LockMode, String);

/// <https://w3c.github.io/web-locks/#snapshot-the-lock-state>: held, then waiting.
pub(crate) fn snapshot(origin: &ImmutableOrigin) -> (Vec<Info>, Vec<Info>) {
    let (mut held, mut waiting) = (Vec::new(), Vec::new());
    for ((its_origin, its_name), name) in names().iter() {
        if its_origin != origin {
            continue;
        }
        let info = |request: &Request| {
            let client = request.client;
            let id = match client.worker {
                Some(worker) => format!("{}/{worker}", client.pipeline),
                None => client.pipeline.to_string(),
            };
            (its_name.clone(), request.mode, id)
        };
        held.extend(name.held.iter().map(info));
        waiting.extend(name.waiting.iter().map(info));
    }
    (held, waiting)
}
