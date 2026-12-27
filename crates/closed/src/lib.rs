//! A page runs in a process of its own, and what it could do there if it took it over is what this
//! leaves to the process: compute, and talk with the app. It opens no file, reaches no network,
//! starts no program and touches no other process. All of that it asks of the app, which knows
//! which site the page is of.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{close, let_go};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Process;

/// On Windows the app starts the process closed ([`Process`]). On macOS nothing closes it yet.
#[cfg(not(target_os = "linux"))]
pub fn close() -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn let_go() {}

/// Ends this process at once. Leaving it in the usual way takes apart, on the way out, what its
/// other threads still work with, and it crashes.
pub fn end() -> ! {
    // SAFETY: neither runs anything more in this process.
    #[cfg(unix)]
    unsafe {
        libc::_exit(0)
    }
    #[cfg(windows)]
    unsafe {
        use ::windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = TerminateProcess(GetCurrentProcess(), 0);
        unreachable!("a process that has ended")
    }
}
