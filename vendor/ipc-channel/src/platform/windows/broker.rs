//! local patch: how a handle goes from one process to another, when one of them is closed.
//!
//! A channel or a piece of shared memory is sent as a handle, and a handle means something in one
//! process alone. Upstream the process that sends opens the one that receives, and puts the handle
//! there. A closed process can open no other, and must not be able to: who can put a handle in a
//! process can take any other out of it.
//!
//! Here the app's process does it for all. A handle is left with it for a ticket, a number nobody
//! can guess, which goes through the channel in its place; whoever reads the ticket there gets the
//! handle for it, once. A closed process asks over a line of its own, two pipes that it was started
//! with; the app takes a handle out of it, or puts one in, and no process does so to the app.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::sync::{mpsc, LazyLock, Mutex, OnceLock};
use std::{fs::File, mem, thread};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windows::Win32::Foundation::{
    DuplicateHandle, DUPLICATE_CLOSE_SOURCE, DUPLICATE_HANDLE_OPTIONS, DUPLICATE_SAME_ACCESS,
    HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    FileNameInfo, GetFileInformationByHandleEx, GetFileType, FILE_TYPE_PIPE,
};
use windows::Win32::System::Memory::{MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ};
use windows::Win32::System::Pipes::{
    CreatePipe, GetNamedPipeInfo, GetNamedPipeServerProcessId, NAMED_PIPE_MODE, PIPE_SERVER_END,
};
use windows::Win32::System::Threading::GetCurrentProcess;

use super::{OsIpcSender, WinHandle};
use crate::ipc::{IpcReceiver, IpcSender};

/// What stands for a handle in a message.
pub(super) type Ticket = [u8; 16];

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub(super) enum Kind {
    /// The end of a channel that speaks. It moves: who sends it does not have it any more. And it
    /// can't be asked anything while somebody who has the same end waits to write: so it is not.
    Speaks,
    /// The end that hears. It moves too.
    Hears,
    /// Shared memory. Who sends it keeps it.
    Memory,
}

/// The channel that a ticket goes through.
pub(super) struct Way {
    name: String,
    /// The process that made the channel.
    maker: u32,
}

impl Way {
    pub(super) fn of(sender: &WinHandle) -> io::Result<Self> {
        let mut maker = 0;
        unsafe { GetNamedPipeServerProcessId(sender.as_raw(), &mut maker)? };
        Ok(Way { name: name_of(sender)?, maker })
    }
}

/// The name of a pipe. Both of its ends have the same.
fn name_of(pipe: &WinHandle) -> io::Result<String> {
    // FILE_NAME_INFO: how many bytes, and the letters.
    let mut info = [0u32; 256];
    unsafe {
        GetFileInformationByHandleEx(
            pipe.as_raw(),
            FileNameInfo,
            info.as_mut_ptr().cast(),
            mem::size_of_val(&info) as u32,
        )?;
        let letters = std::slice::from_raw_parts(info.as_ptr().add(1).cast::<u16>(), 510);
        Ok(String::from_utf16_lossy(&letters[..(info[0] as usize / 2).min(510)]))
    }
}

/// Leaves handles with the app's process, for tickets that go through this channel.
pub(super) fn leave(handles: Vec<(WinHandle, Kind)>, way: Way) -> io::Result<Vec<Ticket>> {
    if handles.is_empty() {
        return Ok(Vec::new());
    }
    let Some(line) = LINE.get() else {
        return Ok(leave_here(handles, way));
    };
    let asked = handles
        .iter()
        .map(|(handle, kind)| (handle.as_raw().0 as i64, *kind))
        .collect();
    let answer = line.lock().unwrap().ask(&Ask::Leave(asked, way.name, way.maker));
    // The app closed them here as it took them.
    handles.into_iter().for_each(|(handle, _)| mem::forget(handle));
    match answer? {
        Answer::Tickets(tickets) => Ok(tickets),
        _ => Err(refused()),
    }
}

/// The handles for these tickets, now this process's.
pub(super) fn take(tickets: &[Ticket]) -> io::Result<Vec<WinHandle>> {
    if tickets.is_empty() {
        return Ok(Vec::new());
    }
    let Some(line) = LINE.get() else {
        return DESK.lock().unwrap().take(tickets, std::process::id()).ok_or_else(refused);
    };
    match line.lock().unwrap().ask(&Ask::Take(tickets.to_vec()))? {
        Answer::Handles(handles) if handles.len() == tickets.len() => Ok(handles
            .into_iter()
            .map(|handle| WinHandle::new(HANDLE(handle as _)))
            .collect()),
        _ => Err(refused()),
    }
}

fn refused() -> io::Error {
    io::Error::other("a handle that was not given")
}

/// Whether this process is a closed one.
pub(super) fn is_closed() -> bool {
    LINE.get().is_some()
}

// What the app's process keeps.

static DESK: LazyLock<Mutex<Desk>> = LazyLock::new(Default::default);

#[derive(Default)]
struct Desk {
    left: HashMap<Ticket, Left>,
    /// Who has the end of a channel that hears, since it moved; and who made the channel, who has
    /// it otherwise.
    hears: HashMap<String, (u32, u32)>,
}

struct Left {
    handle: WinHandle,
    way: Way,
    /// The channel, when it is the end of it that hears.
    hears: Option<Way>,
}

/// What there is to ask of the handles is asked before the desk is locked: all wait for it.
fn leave_here(handles: Vec<(WinHandle, Kind)>, way: Way) -> Vec<Ticket> {
    let left: Vec<_> = handles
        .into_iter()
        .map(|(handle, kind)| {
            let hears = if kind == Kind::Hears { heard(&handle) } else { None };
            let way = Way { name: way.name.clone(), maker: way.maker };
            (Uuid::new_v4().into_bytes(), Left { handle, way, hears })
        })
        .collect();
    let tickets = left.iter().map(|(ticket, _)| *ticket).collect();
    DESK.lock().unwrap().left.extend(left);
    tickets
}

impl Desk {

    /// For the process `by`. All of them, or none.
    fn take(&mut self, tickets: &[Ticket], by: u32) -> Option<Vec<WinHandle>> {
        let left: Vec<_> = tickets.iter().map(|ticket| self.left.remove(ticket)).collect();
        let left = left.into_iter().collect::<Option<Vec<Left>>>()?;
        let handles = left.into_iter().map(|left| {
            if let Some(channel) = left.hears {
                self.hears.insert(channel.name, (by, channel.maker));
            }
            left.handle
        });
        Some(handles.collect())
    }

    /// A process is over: what was on its way to it is for nobody, and who waits at the other end
    /// of it is to know.
    fn over(&mut self, process: u32) {
        let hears = mem::take(&mut self.hears);
        self.left.retain(|_, left| {
            let by = hears.get(&left.way.name).map_or(left.way.maker, |(by, _)| *by);
            by != process
        });
        self.hears = hears;
        self.hears.retain(|_, (by, maker)| *by != process && *maker != process);
    }
}

/// The channel, if this is the end of one that hears.
fn heard(handle: &WinHandle) -> Option<Way> {
    unsafe {
        let mut what = NAMED_PIPE_MODE(0);
        GetNamedPipeInfo(handle.as_raw(), Some(&mut what), None, None, None).ok()?;
        if what.0 & PIPE_SERVER_END.0 == 0 {
            return None;
        }
        Way::of(handle).ok()
    }
}

/// What a closed process asks for.
#[derive(Deserialize, Serialize)]
enum Ask {
    /// These handles of its own, with what it says they are; the name of the channel and who made
    /// it.
    Leave(Vec<(i64, Kind)>, String, u32),
    Take(Vec<Ticket>),
    /// It is there: this ticket is for the end of a channel that speaks to it.
    Here(Ticket),
}

#[derive(Deserialize, Serialize)]
enum Answer {
    Tickets(Vec<Ticket>),
    Handles(Vec<i64>),
    Nothing,
}

/// Both ends of the line to a process that is about to start.
pub struct Line {
    app: Wire,
    process: (OwnedHandle, OwnedHandle),
}

impl Line {
    pub fn new() -> io::Result<Line> {
        let (from_app, to_process) = pipe()?;
        let (from_process, to_app) = pipe()?;
        Ok(Line {
            app: Wire { reads: from_process.into(), writes: to_process.into() },
            process: (from_app, to_app),
        })
    }

    /// The handles that the process is to be started with, at the same numbers.
    pub fn handles(&self) -> [RawHandle; 2] {
        [self.process.0.as_raw_handle(), self.process.1.as_raw_handle()]
    }

    /// What to tell the process, for [`join`].
    pub fn token(&self) -> String {
        let [reads, writes] = self.handles();
        format!("{}-{}", reads as usize, writes as usize)
    }

    /// Answers the process, now that it has started. Who asks for it hears from the process once,
    /// when it is there. [`over`] when it is not any more.
    pub fn serve<T: Serialize + Send + 'static>(
        self,
        process: OwnedHandle,
        id: u32,
    ) -> io::Result<mpsc::Receiver<IpcSender<T>>> {
        let (tell, there) = mpsc::channel();
        let Line { app: mut wire, process: its_ends } = self;
        drop(its_ends);
        thread::Builder::new().name("HandlesForContent".into()).spawn(move || {
            let process = HANDLE(process.as_raw_handle());
            let process = Closed { process, id };
            while let Ok(ask) = wire.read::<Ask>() {
                let answer = match ask {
                    Ask::Leave(handles, name, maker) => process
                        .leave(handles, Way { name, maker })
                        .map_or(Answer::Nothing, Answer::Tickets),
                    Ask::Take(tickets) => {
                        process.take(&tickets).map_or(Answer::Nothing, Answer::Handles)
                    },
                    Ask::Here(ticket) => {
                        let handles = DESK.lock().unwrap().take(&[ticket], std::process::id());
                        if let Some(sender) = handles.and_then(|mut handles| handles.pop()) {
                            let _ = tell.send(IpcSender::of(OsIpcSender::from_handle(sender)));
                        }
                        Answer::Nothing
                    },
                };
                if wire.write(&answer).is_err() {
                    break;
                }
            }
        })?;
        Ok(there)
    }
}

/// The process is over.
pub fn over(id: u32) {
    DESK.lock().unwrap().over(id);
}

/// A process that is closed, as the app's sees it.
struct Closed {
    process: HANDLE,
    id: u32,
}

impl Closed {
    fn leave(&self, handles: Vec<(i64, Kind)>, way: Way) -> Option<Vec<Ticket>> {
        let handles = handles
            .into_iter()
            .map(|(handle, kind)| Some((self.take_out(handle, kind)?, kind)))
            .collect::<Option<_>>()?;
        Some(leave_here(handles, way))
    }

    /// Takes a handle out of the process, whose number is what the process says.
    fn take_out(&self, handle: i64, kind: Kind) -> Option<WinHandle> {
        // Some numbers stand for whoever uses them, -1 for its process: here that is the app.
        if handle <= 0 || handle > i64::from(u32::MAX) {
            return None;
        }
        let handle = duplicate(self.process, HANDLE(handle as _), unsafe { GetCurrentProcess() })?;
        // And it may be of anything.
        let is_that = unsafe {
            match kind {
                // (This may wait for who writes there. Only this process's line does.)
                Kind::Speaks | Kind::Hears => GetFileType(handle.as_raw()) == FILE_TYPE_PIPE,
                Kind::Memory => {
                    let view = MapViewOfFile(handle.as_raw(), FILE_MAP_READ, 0, 0, 1);
                    !view.Value.is_null() && UnmapViewOfFile(view).is_ok()
                },
            }
        };
        is_that.then_some(handle)
    }

    fn take(&self, tickets: &[Ticket]) -> Option<Vec<i64>> {
        let handles = DESK.lock().unwrap().take(tickets, self.id)?;
        handles
            .into_iter()
            .map(|mut handle| {
                let there = duplicate(unsafe { GetCurrentProcess() }, handle.take_raw(), self.process)?;
                // It is not this process's to close.
                let number = there.as_raw().0 as i64;
                mem::forget(there);
                Some(number)
            })
            .collect()
    }
}

/// Moves a handle from a process to another.
fn duplicate(from: HANDLE, handle: HANDLE, to: HANDLE) -> Option<WinHandle> {
    let mut there = HANDLE::default();
    let how = DUPLICATE_HANDLE_OPTIONS(DUPLICATE_SAME_ACCESS.0 | DUPLICATE_CLOSE_SOURCE.0);
    unsafe { DuplicateHandle(from, handle, to, &mut there, 0, false, how).ok()? };
    Some(WinHandle::new(there))
}

// What a closed process has.

static LINE: OnceLock<Mutex<Wire>> = OnceLock::new();

/// Joins the app, with what it told ([`Line::token`]) when it started this process. Before any
/// other channel is made here.
pub fn join<T: DeserializeOwned + Serialize>(token: &str) -> io::Result<IpcReceiver<T>> {
    let ends = token.split_once('-').and_then(|(reads, writes)| {
        Some((reads.parse::<usize>().ok()?, writes.parse::<usize>().ok()?))
    });
    let (reads, writes) = ends.ok_or_else(refused)?;
    // The app started this process with them.
    let end = |end: usize| unsafe { File::from_raw_handle(end as RawHandle) };
    if LINE.set(Mutex::new(Wire { reads: end(reads), writes: end(writes) })).is_err() {
        return Err(io::Error::other("joined already"));
    }
    let (sender, receiver) = super::channel()?;
    let OsIpcSender { mut handle } = sender;
    let way = Way::of(&handle)?;
    let tickets = leave(vec![(handle.take(), Kind::Speaks)], way)?;
    LINE.get().unwrap().lock().unwrap().ask(&Ask::Here(tickets[0]))?;
    Ok(IpcReceiver::of(receiver))
}

/// An end of a line.
struct Wire {
    reads: File,
    writes: File,
}

impl Wire {
    fn ask(&mut self, ask: &Ask) -> io::Result<Answer> {
        self.write(ask)?;
        self.read()
    }

    fn write(&mut self, what: &impl Serialize) -> io::Result<()> {
        let bytes = postcard::to_allocvec(what).map_err(io::Error::other)?;
        self.writes.write_all(&(bytes.len() as u32).to_le_bytes())?;
        self.writes.write_all(&bytes)
    }

    fn read<T: DeserializeOwned>(&mut self) -> io::Result<T> {
        /// More than any message has handles.
        const MOST: usize = 1 << 20;
        let mut size = [0; 4];
        self.reads.read_exact(&mut size)?;
        let size = u32::from_le_bytes(size) as usize;
        if size > MOST {
            return Err(refused());
        }
        let mut bytes = vec![0; size];
        self.reads.read_exact(&mut bytes)?;
        postcard::from_bytes(&bytes).map_err(io::Error::other)
    }
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut reads, mut writes) = (HANDLE::default(), HANDLE::default());
    unsafe {
        CreatePipe(&mut reads, &mut writes, None, 0)?;
        Ok((OwnedHandle::from_raw_handle(reads.0), OwnedHandle::from_raw_handle(writes.0)))
    }
}
