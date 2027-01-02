//! Run a non-interactive command in the live guest. No unsandboxed fallback.
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("varco-isolate requires the Varco Linux guest");
    std::process::exit(125);
}

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    match linux::run() {
        Ok(code) => code.into(),
        Err(error) => {
            eprintln!("varco-isolate: {error}");
            125.into()
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::env;
    use std::fs::{self, File};
    use std::io::{self, Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;
    use std::process::{Command, Stdio};

    const USAGE: &str = "Usage: varco-isolate [--input FILE] -- COMMAND [ARG ...]";
    const OUTPUT_LIMIT: usize = 1024 * 1024;

    fn input(path: &std::ffi::OsStr) -> io::Result<File> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
            return Err(io::Error::other("expected a regular file up to 64 MiB"));
        }
        Ok(file)
    }

    // Treat stdout and stderr as untrusted text, even when redirected to a log.
    fn printable(data: &mut [u8]) {
        for byte in data {
            if !matches!(*byte, b'\n' | b'\t' | b' '..=b'~') {
                *byte = b'?';
            }
        }
    }

    pub(super) fn run() -> io::Result<u8> {
        let mut args = env::args_os().skip(1).peekable();
        if args.peek().is_some_and(|s| s == "--help") {
            println!("{USAGE}\nOnly the optional file is shared, read-only at /input.");
            return Ok(0);
        }
        let file = if args.peek().is_some_and(|s| s == "--input") {
            args.next();
            Some(args.next().ok_or_else(|| io::Error::other(USAGE))?)
        } else {
            None
        };
        if args.next().is_none_or(|s| s != "--") || args.peek().is_none() {
            return Err(io::Error::other(USAGE));
        }
        // Made for the session by os/live/app-groups.
        let groups = env::var_os("VARCO_APP_GROUPS")
            .ok_or_else(|| io::Error::other("run it inside the Varco session"))?;
        fs::write(Path::new(&groups).join("isolated/cgroup.procs"), "0")?;
        // SAFETY: integer-only Linux calls in this single-threaded launcher.
        // Leave the caller's descriptors open here but close them on exec.
        unsafe {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::syscall(
                    libc::SYS_close_range,
                    3u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        let (reader, writer) = io::pipe()?;
        let mut command = Command::new("/usr/bin/bwrap");
        command
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(writer.try_clone()?)
            .stderr(writer);
        #[rustfmt::skip]
        command.args([
            "--unshare-user", "--unshare-pid", "--unshare-net", "--unshare-ipc",
            "--unshare-uts", "--unshare-cgroup", "--disable-userns",
            "--die-with-parent", "--new-session", "--cap-drop", "ALL",
            "--clearenv", "--setenv", "PATH", "/usr/bin",
            "--setenv", "LANG", "C.UTF-8", "--setenv", "HOME", "/home/sandbox",
            "--ro-bind", "/usr", "/usr",
            "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib",
            "--symlink", "usr/lib64", "/lib64",
            "--proc", "/proc", "--dev", "/dev",
            "--size", "16777216", "--tmpfs", "/dev/shm", "--remount-ro", "/dev",
            "--size", "67108864", "--tmpfs", "/tmp",
            "--size", "67108864", "--tmpfs", "/home",
            "--dir", "/home/sandbox", "--chdir", "/home/sandbox",
        ]);
        if let Some(path) = file {
            // bwrap consumes and closes the fd while making its private copy.
            command
                .stdin(input(&path)?)
                .args(["--perms", "0500", "--ro-bind-data", "0", "/input"]);
        }
        command.args(["--remount-ro", "/", "--"]).args(args);
        let mut child = command.spawn()?;
        drop(command);
        let mut output = Vec::new();
        let result = reader
            .take(OUTPUT_LIMIT as u64 + 1)
            .read_to_end(&mut output);
        if result.is_err() || output.len() > OUTPUT_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            result?;
            return Err(io::Error::other("output exceeded 1 MiB"));
        }
        let status = child.wait()?;
        printable(&mut output);
        io::stdout().write_all(&output)?;
        Ok(status.code().unwrap_or(125) as u8)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reject_special_files_and_symlinks() {
            let dir = tempfile::tempdir().unwrap();
            let f = dir.path().join("sample");
            fs::write(&f, "safe").unwrap();
            assert!(input(f.as_os_str()).is_ok());
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&f, &link).unwrap();
            for path in [
                link.as_os_str(),
                dir.path().as_os_str(),
                "/dev/null".as_ref(),
            ] {
                assert!(input(path).is_err());
            }
        }

        #[test]
        fn strips_terminal_controls() {
            let mut out = *b"hello\n\x1b[31m\r\x07\x9b";
            printable(&mut out);
            assert_eq!(&out, b"hello\n?[31m???");
        }
    }
}
