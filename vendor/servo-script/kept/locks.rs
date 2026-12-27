/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Who holds which lock and who waits for it, for every page and worker: the pages of an origin
//! share its locks, whatever tab and process they are in.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard};

use script_traits::apart::{self, ToPages};
use script_traits::kept::{AskLocks, Keeper, LockAnswer, LockClient, LockInfo};

struct Request {
    /// The process that asks, and its number for this.
    process: u64,
    id: u64,
    client: LockClient,
    is_shared: bool,
}

impl Request {
    fn answer(&self, answer: LockAnswer) {
        apart::tell_process(self.process, ToPages::LockAnswer(self.id, answer));
    }
}

/// The requests for one name: those granted, and those that wait in order.
#[derive(Default)]
struct Name {
    held: Vec<Request>,
    waiting: VecDeque<Request>,
}

type Names = HashMap<(Keeper, String), Name>;

fn names() -> MutexGuard<'static, Names> {
    static NAMES: LazyLock<Mutex<Names>> = LazyLock::new(Default::default);
    NAMES.lock().unwrap_or_else(|error| error.into_inner())
}

impl Name {
    /// <https://w3c.github.io/web-locks/#grantable>, for the first in the queue.
    fn can_grant(&self, is_shared: bool) -> bool {
        self.held.is_empty() || (is_shared && self.held.iter().all(|held| held.is_shared))
    }

    /// <https://w3c.github.io/web-locks/#process-the-lock-request-queue>
    fn process(&mut self) {
        while let Some(request) = self.waiting.pop_front() {
            if !self.can_grant(request.is_shared) {
                self.waiting.push_front(request);
                break;
            }
            request.answer(LockAnswer::Granted);
            self.held.push(request);
        }
    }
}

pub(super) fn answer(process: u64, origin: Keeper, ask: AskLocks) {
    match ask {
        AskLocks::Request {
            name,
            id,
            client,
            is_shared,
            if_available,
            steal,
        } => {
            let request = Request {
                process,
                id,
                client,
                is_shared,
            };
            ask_for((origin, name), request, if_available, steal)
        },
        AskLocks::Release(name, id) => forget(|key, request| {
            request.process == process &&
                request.id == id &&
                key.0 == origin &&
                key.1 == name
        }),
        AskLocks::Snapshot(to) => {
            let _ = to.send(snapshot(&origin));
        },
    }
}

/// <https://w3c.github.io/web-locks/#request-a-lock>
fn ask_for(key: (Keeper, String), request: Request, if_available: bool, steal: bool) {
    let mut names = names();
    let name = names.entry(key).or_default();
    if steal {
        for held in name.held.drain(..) {
            held.answer(LockAnswer::Stolen);
        }
        name.waiting.push_front(request);
    } else if if_available && !(name.waiting.is_empty() && name.can_grant(request.is_shared)) {
        return request.answer(LockAnswer::NotAvailable);
    } else {
        name.waiting.push_back(request);
    }
    name.process();
}

/// A page brought back does not get its locks again.
pub(super) fn client_gone(process: u64, client: LockClient) {
    forget(|_, request| request.process == process && request.client == client);
}

/// It ended, and gave nothing back.
pub(super) fn process_gone(process: u64) {
    forget(|_, request| request.process == process);
}

fn forget(gone: impl Fn(&(Keeper, String), &Request) -> bool) {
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

/// <https://w3c.github.io/web-locks/#snapshot-the-lock-state>: held, then waiting.
fn snapshot(origin: &Keeper) -> (Vec<LockInfo>, Vec<LockInfo>) {
    let (mut held, mut waiting) = (vec![], vec![]);
    for ((its_origin, its_name), name) in names().iter() {
        if its_origin != origin {
            continue;
        }
        let info = |request: &Request| LockInfo {
            name: its_name.clone(),
            is_shared: request.is_shared,
            client: request.client,
        };
        held.extend(name.held.iter().map(info));
        waiting.extend(name.waiting.iter().map(info));
    }
    (held, waiting)
}
