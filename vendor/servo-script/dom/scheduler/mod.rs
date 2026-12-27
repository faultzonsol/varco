/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: `scheduler.postTask()` and `scheduler.yield()`.
//! <https://wicg.github.io/scheduling-apis/>

#[allow(clippy::module_inception, reason = "The interface name is Scheduler")]
pub(crate) mod scheduler;
pub(crate) mod taskcontroller;
pub(crate) mod taskprioritychangeevent;
pub(crate) mod tasksignal;

pub(crate) use self::scheduler::Scheduler;
