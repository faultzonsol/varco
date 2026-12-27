/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Starts the processes that the pages run in.
//! local patch: upstream closes them with `gaol`, on Linux and macOS for x86 alone, waits for
//! each to answer before it does anything else, and brings the browser down when one does not
//! start.

#[cfg(windows)]
use std::ffi::OsStr;
use std::ffi::OsString;
use std::path::PathBuf;
#[cfg(not(windows))]
use std::process;
use std::sync::{Arc, OnceLock};
use std::{env, io, thread};

use crossbeam_channel::{Receiver, Sender, bounded};
#[cfg(windows)]
use ipc_channel::broker;
#[cfg(not(windows))]
use ipc_channel::ipc::IpcOneShotServer;
use ipc_channel::ipc::IpcSender;
use log::warn;
use net_traits::page_process::PageProcess;
use script_traits::apart::PageEnd;
use serde::{Deserialize, Serialize};
use servo_config::opts::Opts;
use servo_config::prefs::Preferences;

use crate::event_loop::NewScriptEventLoopProcessInfo;
use crate::serviceworker::ServiceWorkerUnprivilegedContent;

/// The argument that says to a program that it is to run pages; the next one says for whom.
pub const CONTENT_PROCESS: &str = "--content-process";

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// The program that runs the pages, when it is not the one that is running.
pub fn set_content_program(program: PathBuf) {
    let _ = PROGRAM.set(program);
}

/// What a process is started with.
#[derive(Deserialize, Serialize)]
pub struct UnprivilegedContent {
    pub opts: Opts,
    pub prefs: Box<Preferences>,
    pub app: PageEnd,
    pub runs: Runs,
}

#[derive(Deserialize, Serialize)]
#[expect(clippy::large_enum_variant)]
pub enum Runs {
    Pages(NewScriptEventLoopProcessInfo),
    ServiceWorkers(ServiceWorkerUnprivilegedContent),
}

impl UnprivilegedContent {
    pub(crate) fn new(runs: Runs, process: Arc<PageProcess>) -> Self {
        Self {
            opts: (*servo_config::opts::get()).clone(),
            prefs: Box::new(servo_config::prefs::get().clone()),
            app: script_traits::apart::begin(process),
            runs,
        }
    }
}

/// A process that was started.
pub(crate) struct Process {
    pub(crate) pid: u32,
    /// Closed when it is over, however it ended.
    pub(crate) over: Receiver<()>,
}

/// Starts a process for `content`, and does not wait for it.
pub(crate) fn spawn(content: UnprivilegedContent) -> io::Result<Process> {
    // On Linux the program of this very process, also when a new version took its place since.
    let program = match PROGRAM.get() {
        Some(program) => program.clone(),
        None if cfg!(target_os = "linux") => PathBuf::from("/proc/self/exe"),
        None => env::current_exe()?,
    };
    let (pid, hello, end) = start(program)?;

    let number = content.app.number;
    // It says when it is ready, or never.
    thread::Builder::new()
        .name("StartsContent".into())
        .spawn(move || {
            let told = hello().map(|sender| sender.send(content));
            if !matches!(told, Ok(Ok(()))) {
                warn!("A content process did not start");
            }
        })?;
    let (ends, over): (Sender<()>, _) = bounded(0);
    thread::Builder::new()
        .name("WaitsForContent".into())
        .spawn(move || {
            let _ends = ends;
            let how = end();
            script_traits::apart::over(number);
            if let Some(how) = how {
                warn!("The content process {pid} ended: {how}");
            }
        })?;
    Ok(Process { pid, over })
}

/// Of the app's environment, what a page's process may know: not a token, or where a key is.
fn environment() -> impl Iterator<Item = (OsString, OsString)> {
    env::vars_os().filter(|(name, _)| {
        let name = name.to_str().unwrap_or_default();
        ["LANG", "LC_", "TZ", "RUST_", "LD_LIBRARY_PATH"]
            .iter()
            .any(|wanted| name.starts_with(wanted))
    })
}

/// The process, how to wait for its first word, and how to wait for its end: what went wrong, if
/// it did. It closes itself in before it runs a page.
#[cfg(not(windows))]
fn start(
    program: PathBuf,
) -> io::Result<(
    u32,
    impl FnOnce() -> io::Result<IpcSender<UnprivilegedContent>> + Send,
    impl FnOnce() -> Option<String> + Send,
)> {
    let (server, token) = IpcOneShotServer::<IpcSender<UnprivilegedContent>>::new()?;
    let mut command = process::Command::new(program);
    command
        .args([CONTENT_PROCESS, &token])
        .env_clear()
        .envs(environment())
        .stdin(process::Stdio::null());
    // A script asks what the time is here, and the process can't read where the system says it.
    #[cfg(target_os = "linux")]
    if env::var_os("TZ").is_none() &&
        let Ok(zone) = iana_time_zone::get_timezone()
    {
        command.env("TZ", zone);
    }
    let mut child = command.spawn()?;
    let hello = move || match server.accept() {
        Ok((_, sender)) => Ok(sender),
        Err(error) => Err(io::Error::other(error)),
    };
    let pid = child.id();
    let end = move || match child.wait() {
        Ok(status) if status.success() => None,
        ended => Some(format!("{ended:?}")),
    };
    Ok((pid, hello, end))
}

/// The same. This one is closed as it starts, and has its handles from `ipc_channel::broker`.
#[cfg(windows)]
fn start(
    program: PathBuf,
) -> io::Result<(
    u32,
    impl FnOnce() -> io::Result<IpcSender<UnprivilegedContent>> + Send,
    impl FnOnce() -> Option<String> + Send,
)> {
    let line = broker::Line::new()?;
    let token = line.token();
    let args = [CONTENT_PROCESS, &token].map(OsStr::new);
    let process = varco_closed::Process::start(&program, &args, environment(), &line.handles())?;
    let pid = process.id();
    let hello = line.serve(process.handle()?, pid)?;
    let hello = move || hello.recv().map_err(io::Error::other);
    let end = move || {
        let ended = process.wait();
        broker::over(pid);
        match ended {
            Ok(0) => None,
            Ok(code) => Some(format!("{code:#x}")),
            Err(error) => Some(error.to_string()),
        }
    };
    Ok((pid, hello, end))
}
