/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The locks that the pages of this process ask for. Who holds which, and who waits for it, is
//! known in the app's process (`kept/locks.rs`): the pages of an origin are in several.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use script_traits::apart;
use script_traits::kept::{Ask, AskLocks, Keeper, LockAnswer, LockClient, LockInfo};

/// Queues a task where the lock was asked for: it runs none of the page's code itself.
type Answer = Box<dyn Fn(LockAnswer) + Send>;

fn asked() -> MutexGuard<'static, HashMap<u64, (LockClient, Answer)>> {
    static ASKED: LazyLock<Mutex<HashMap<u64, (LockClient, Answer)>>> =
        LazyLock::new(Default::default);
    ASKED.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) struct Request {
    pub(crate) name: String,
    pub(crate) id: u64,
    pub(crate) client: LockClient,
    pub(crate) is_shared: bool,
    pub(crate) if_available: bool,
    pub(crate) steal: bool,
}

/// <https://w3c.github.io/web-locks/#request-a-lock>
pub(crate) fn request(origin: Keeper, request: Request, answer: Answer) {
    asked().insert(request.id, (request.client, answer));
    let ask = AskLocks::Request {
        name: request.name,
        id: request.id,
        client: request.client,
        is_shared: request.is_shared,
        if_available: request.if_available,
        steal: request.steal,
    };
    apart::ask(Ask::Locks(origin, ask));
}

/// The app says what came of it.
pub(crate) fn answered(id: u64, answer: LockAnswer) {
    let mut asked = asked();
    if let Some((_, tell)) = asked.get(&id) {
        tell(answer);
    }
    // One that is granted can still be stolen.
    if !matches!(answer, LockAnswer::Granted) {
        asked.remove(&id);
    }
}

/// The lock is given back, or no longer wanted.
pub(crate) fn release(origin: Keeper, name: String, id: u64) {
    if asked().remove(&id).is_some() {
        apart::ask(Ask::Locks(origin, AskLocks::Release(name, id)));
    }
}

/// The page or the worker is gone, or sleeps behind another.
pub(crate) fn client_gone(client: LockClient) {
    let had_any = {
        let mut asked = asked();
        let before = asked.len();
        asked.retain(|_, (of, _)| *of != client);
        asked.len() < before
    };
    if had_any {
        apart::ask(Ask::LocksGone(client));
    }
}

/// Held, then waiting.
pub(crate) fn snapshot(origin: Keeper) -> (Vec<LockInfo>, Vec<LockInfo>) {
    apart::answer(|to| Ask::Locks(origin, AskLocks::Snapshot(to))).unwrap_or_default()
}
