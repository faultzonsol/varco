/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use crossbeam_channel::{Receiver, Select};
use log::debug;
use profile_traits::mem::{ProfilerChan, ProfilerMsg};
use servo_base::id::ScriptEventLoopId;
use servo_url::ImmutableOrigin;

use crate::sandboxing::Process;

/// What a process runs.
pub(crate) enum Runs {
    Pages(ScriptEventLoopId),
    ServiceWorkers(ImmutableOrigin),
}

pub(crate) struct ProcessManager {
    processes: Vec<(Process, Runs)>,
    mem_profiler_chan: ProfilerChan,
}

impl ProcessManager {
    pub fn new(mem_profiler_chan: ProfilerChan) -> Self {
        Self {
            processes: vec![],
            mem_profiler_chan,
        }
    }

    pub fn add(&mut self, process: Process, runs: Runs) {
        debug!("Adding process pid={}", process.pid);
        self.processes.push((process, runs));
    }

    pub fn register<'a>(&'a self, select: &mut Select<'a>) {
        for (process, _) in &self.processes {
            select.recv(&process.over);
        }
    }

    pub fn receiver_at(&self, index: usize) -> &Receiver<()> {
        &self.processes[index].0.over
    }

    /// The process is over: what went with it.
    #[servo_tracing::instrument(skip_all)]
    pub fn remove(&mut self, index: usize) -> Runs {
        let (process, runs) = self.processes.swap_remove(index);
        debug!("Removing process pid={}", process.pid);
        // Unregister this process system memory profiler
        self.mem_profiler_chan
            .send(ProfilerMsg::UnregisterReporter(format!(
                "system-content-{}",
                process.pid
            )));
        runs
    }
}
