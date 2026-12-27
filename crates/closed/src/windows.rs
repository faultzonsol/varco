//! A process in an AppContainer, the sandbox of the apps of the Store. It is one of its own for each
//! process, that nothing on the computer knows: what it may open is what is there for every such
//! app, the system's programs and fonts, and not one file of the person's. It has no capability, so
//! no network, not even to this computer. It is alone in a job: it starts no program, and ends when
//! the app does.

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::Path;
use std::sync::Mutex;

use uuid::Uuid;
use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation};
use windows::Win32::Security::Isolation::DeriveAppContainerSidFromAppContainerName;
use windows::Win32::Security::{FreeSid, PSID, SECURITY_CAPABILITIES};
use windows::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WindowsProgramming::PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;
use windows::core::{BOOL, PCWSTR, PWSTR};

// PROCESS_CREATION_MITIGATION_POLICY_…, which are macros in winbase.h.
const EXTENSION_POINT_DISABLE_ALWAYS_ON: u64 = 1 << 32;
const IMAGE_LOAD_NO_REMOTE_ALWAYS_ON: u64 = 1 << 52;

/// A closed process that was started. It ends when this is dropped.
pub struct Process {
    process: OwnedHandle,
    id: u32,
    _job: OwnedHandle,
}

impl Process {
    /// Starts a program with these arguments, and these handles at the same numbers: nothing else
    /// that is open here is open there. `environment` is all of its environment, but for where the
    /// system is.
    pub fn start(
        program: &Path,
        args: &[&OsStr],
        environment: impl IntoIterator<Item = (OsString, OsString)>,
        handles: &[RawHandle],
    ) -> io::Result<Self> {
        let job = job()?;
        let container = Container::new()?;
        let token = container.token()?;
        let jobs = [HANDLE(job.as_raw_handle())];
        let alone: u32 = PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;
        // No library of another program's comes in by the old ways of Windows, or from the network.
        let policy: u64 = EXTENSION_POINT_DISABLE_ALWAYS_ON | IMAGE_LOAD_NO_REMOTE_ALWAYS_ON;

        // What it says goes where the app says it, if anywhere.
        let says = |which| unsafe { GetStdHandle(which) }.ok().filter(|handle| !handle.is_invalid() && *handle != INVALID_HANDLE_VALUE);
        let (out, error) = (says(STD_OUTPUT_HANDLE), says(STD_ERROR_HANDLE));
        let mut open: Vec<HANDLE> = handles.iter().map(|handle| HANDLE(*handle)).chain(out).chain(error).collect();
        open.sort_by_key(|handle| handle.0);
        open.dedup();
        // One at a time: they are marked, and then not any more.
        static MARKED: Mutex<()> = Mutex::new(());
        let _marked = MARKED.lock();
        for handle in &open {
            unsafe { SetHandleInformation(*handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)? };
        }

        let mut with = Attributes::new(4)?;
        // SAFETY: each is of the kind its name asks for, and is there until the process has started.
        unsafe {
            with.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
            with.set(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &alone)?;
            with.set(PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, &policy)?;
            with.set_all(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &open)?;
        }
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                dwFlags: STARTF_USESTDHANDLES,
                hStdOutput: out.unwrap_or_default(),
                hStdError: error.unwrap_or_default(),
                ..Default::default()
            },
            lpAttributeList: with.list(),
        };

        let mut line = command_line(program, args)?;
        let environment = block(environment)?;
        let folder = wide(&std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))?;
        let mut started = PROCESS_INFORMATION::default();
        let result = unsafe {
            CreateProcessAsUserW(
                Some(HANDLE(token.as_raw_handle())),
                PCWSTR(wide(program.as_os_str())?.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                true,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | DETACHED_PROCESS,
                Some(environment.as_ptr().cast()),
                PCWSTR(folder.as_ptr()),
                (&raw const startup).cast(),
                &mut started,
            )
        };
        for handle in &open {
            let _ = unsafe { SetHandleInformation(*handle, HANDLE_FLAG_INHERIT.0, Default::default()) };
        }
        result?;
        // SAFETY: they are new, and nobody else's.
        let process = unsafe {
            drop(OwnedHandle::from_raw_handle(started.hThread.0));
            OwnedHandle::from_raw_handle(started.hProcess.0)
        };
        Ok(Self { process, id: started.dwProcessId, _job: job })
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    /// Another handle of it.
    pub fn handle(&self) -> io::Result<OwnedHandle> {
        self.process.try_clone()
    }

    /// Waits for its end, and says how it ended.
    pub fn wait(&self) -> io::Result<u32> {
        let process = HANDLE(self.process.as_raw_handle());
        let mut code = 0;
        unsafe {
            WaitForSingleObject(process, INFINITE);
            GetExitCodeProcess(process, &mut code)?;
        }
        Ok(code)
    }
}

#[link(name = "kernelbase", kind = "raw-dylib")]
unsafe extern "system" {
    /// securityappcontainer.h
    fn CreateAppContainerToken(token: HANDLE, capabilities: *const SECURITY_CAPABILITIES, new: *mut HANDLE) -> BOOL;
}

/// The name of an AppContainer that nobody else has. Windows would start a process in one that has a
/// profile, which is a folder of the person's and a line in the registry: this has none, and is
/// gone with the process.
struct Container(PSID);

impl Container {
    fn new() -> io::Result<Self> {
        let name = wide(OsStr::new(&format!("varco.page.{}", Uuid::new_v4().simple())))?;
        Ok(Self(unsafe { DeriveAppContainerSidFromAppContainerName(PCWSTR(name.as_ptr()))? }))
    }

    /// This process's own rights, less all that an AppContainer has not.
    fn token(&self) -> io::Result<OwnedHandle> {
        let capabilities = SECURITY_CAPABILITIES { AppContainerSid: self.0, ..Default::default() };
        let mut token = HANDLE::default();
        unsafe {
            CreateAppContainerToken(HANDLE::default(), &capabilities, &mut token).ok()?;
            Ok(OwnedHandle::from_raw_handle(token.0))
        }
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        unsafe { FreeSid(self.0) };
    }
}

/// One process, that ends with the last handle of the job; and the desktop is not its own to touch.
fn job() -> io::Result<OwnedHandle> {
    unsafe {
        let handle = CreateJobObjectW(None, PCWSTR::null())?;
        let job = OwnedHandle::from_raw_handle(handle.0);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        let size = size_of_val(&limits) as u32;
        SetInformationJobObject(handle, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size)?;
        let desktop = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
                | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                | JOB_OBJECT_UILIMIT_EXITWINDOWS
                | JOB_OBJECT_UILIMIT_GLOBALATOMS
                | JOB_OBJECT_UILIMIT_HANDLES
                | JOB_OBJECT_UILIMIT_READCLIPBOARD
                | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        };
        let size = size_of_val(&desktop) as u32;
        SetInformationJobObject(handle, JobObjectBasicUIRestrictions, (&raw const desktop).cast(), size)?;
        Ok(job)
    }
}

/// What a process is started with, beside the usual.
struct Attributes(Vec<usize>);

impl Attributes {
    fn new(most: u32) -> io::Result<Self> {
        let mut size = 0;
        // It fails, and says how large the list is.
        let _ = unsafe { InitializeProcThreadAttributeList(None, most, None, &mut size) };
        let mut list = Self(vec![0; size.div_ceil(size_of::<usize>())]);
        unsafe { InitializeProcThreadAttributeList(Some(list.list()), most, None, &mut size)? };
        Ok(list)
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.0.as_mut_ptr().cast())
    }

    unsafe fn set<T>(&mut self, which: u32, value: &T) -> io::Result<()> {
        unsafe { self.set_all(which, std::slice::from_ref(value)) }
    }

    unsafe fn set_all<T>(&mut self, which: u32, values: &[T]) -> io::Result<()> {
        let at = Some(values.as_ptr().cast::<c_void>());
        unsafe { UpdateProcThreadAttribute(self.list(), 0, which as usize, at, size_of_val(values), None, None)? };
        Ok(())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

fn wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let text: Vec<u16> = text.encode_wide().collect();
    if text.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(text.into_iter().chain([0]).collect())
}

/// The arguments are the app's own words, and have no quotes.
fn command_line(program: &Path, args: &[&OsStr]) -> io::Result<Vec<u16>> {
    let mut line = OsString::from("\"");
    line.push(program);
    line.push("\"");
    for arg in args {
        line.push(" \"");
        line.push(arg);
        line.push("\"");
    }
    wide(&line)
}

/// `NAME=value`, each with a 0 at the end, in order, and one more.
fn block(environment: impl IntoIterator<Item = (OsString, OsString)>) -> io::Result<Vec<u16>> {
    let system = |(name, _): &(OsString, OsString)| {
        name.to_str().is_some_and(|name| {
            ["SystemRoot", "SystemDrive", "windir", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE"]
                .iter()
                .any(|wanted| wanted.eq_ignore_ascii_case(name))
        })
    };
    let mut all: Vec<_> = std::env::vars_os().filter(system).chain(environment).collect();
    all.sort_by_key(|(name, _)| name.to_ascii_uppercase());
    let mut block = Vec::new();
    for (name, value) in all {
        let mut line = name;
        line.push("=");
        line.push(value);
        block.extend(wide(&line)?);
    }
    block.push(0);
    Ok(block)
}
