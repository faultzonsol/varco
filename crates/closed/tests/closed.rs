//! Someone took a page's process over: what can they reach? The test starts itself again as a page's
//! process, which closes itself as the engine's does and then tries. Then the same tries by a
//! process that is not closed, so that the test knows they would work.

use std::collections::BTreeMap;

/// What was tried, and whether it went.
type Results = BTreeMap<String, bool>;

#[cfg(not(any(target_os = "linux", windows)))]
fn main() {}

#[cfg(any(target_os = "linux", windows))]
fn main() {
    #[cfg(target_os = "linux")]
    use linux as system;
    #[cfg(windows)]
    use windows_ as system;
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--page") => system::page(args[2] == "closed", &args[3], &args[4]),
        _ => system::app(),
    }
}

/// "cannot …" is what only a process that is not closed can; "never …" what neither can.
#[cfg(any(target_os = "linux", windows))]
fn as_expected(how: &str, results: &Results) -> bool {
    let mut good = true;
    for (what, did) in results {
        let expected = !what.starts_with("never ") && (!what.starts_with("cannot ") || how == "open");
        if *did != expected {
            good = false;
            println!("{how}: {what}: {did}");
        }
    }
    println!("{how}: tried {} things", results.len());
    good
}

/// What a page needs of its process, beside talking with the app.
#[cfg(any(target_os = "linux", windows))]
fn what_a_page_needs(tried: &mut dyn FnMut(&str, bool)) {
    use ipc_channel::ipc::{self, IpcSender};

    tried("start a thread", std::thread::Builder::new().name("page".into()).spawn(|| 1).unwrap().join().unwrap() == 1);
    tried("talk with itself", {
        let (to, from) = ipc::channel::<IpcSender<Vec<u8>>>().unwrap();
        let (inner, comes) = ipc::channel().unwrap();
        to.send(inner).unwrap();
        let sends = std::thread::spawn(move || from.recv().unwrap().send(vec![7; 1 << 20]).is_ok());
        comes.recv().unwrap().len() == 1 << 20 && sends.join().unwrap()
    });
    tried("wait for several channels", {
        let mut set = ipc::IpcReceiverSet::new().unwrap();
        let (to, from) = ipc::channel::<u8>().unwrap();
        set.add(from).unwrap();
        to.send(1).unwrap();
        set.select().unwrap().len() == 1
    });
    tried("tell the time", std::time::SystemTime::now().elapsed().is_ok());
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::CString;
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
    use std::process::{Command, Stdio};

    use ipc_channel::ipc::{self, IpcOneShotServer, IpcReceiver, IpcSender, IpcSharedMemory};
    use ipc_channel::router::ROUTER;

    use super::{Results, as_expected, what_a_page_needs};

    /// What the app has for it: the results go back, a file comes, and somebody to talk with.
    type ToPage = (IpcSharedMemory, IpcReceiver<String>, IpcSender<IpcSharedMemory>);

    pub fn app() {
        let dir = std::env::temp_dir().join(format!("varco-closed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("diary"), "dear diary").unwrap();
        let _listens = UnixListener::bind(dir.join("listens")).unwrap();
        let hears = UnixDatagram::bind(dir.join("hears")).unwrap();
        hears.set_nonblocking(true).unwrap();
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut other = Command::new("sleep").arg("60").spawn().unwrap();
        let world = format!("{}|{}|{}", dir.display(), tcp.local_addr().unwrap(), other.id());
        // One that a library left open, without saying that it is not for the programs it starts.
        let left = File::open(dir.join("diary")).unwrap();
        unsafe { libc::fcntl(left.as_raw_fd(), libc::F_SETFD, 0) };

        not_messages();
        let mut failed = false;
        for how in ["open", "closed"] {
            let (server, token) = IpcOneShotServer::<(IpcSender<ToPage>, IpcReceiver<Results>)>::new().unwrap();
            let mut page = Command::new(std::env::current_exe().unwrap())
                .args(["--page", how, &token, &format!("{world}|{}", left.as_raw_fd())])
                .stdin(Stdio::null())
                .spawn()
                .unwrap();
            let (_, (to_page, results)) = server.accept().unwrap();
            let (says, hears_it) = ipc::channel().unwrap();
            let (gives, given) = ipc::channel().unwrap();
            let diary = IpcSharedMemory::from_file(File::open(dir.join("diary")).unwrap());
            to_page.send((diary, hears_it, gives)).unwrap();
            says.send("from the app".to_string()).unwrap();
            assert_eq!(&*given.recv().unwrap(), b"from the page");
            let results = results.recv().unwrap();
            assert!(page.wait().unwrap().success());

            failed |= !as_expected(how, &results);
            assert_eq!(std::fs::read(dir.join("diary")).unwrap(), b"dear diary", "it wrote in a file it was given");
            if how == "closed" {
                assert!(hears.recv(&mut [0; 8]).is_err(), "it wrote to a socket of the file system");
            }
            let _ = hears.recv(&mut [0; 8]);
        }
        assert!(other.try_wait().unwrap().is_none(), "it killed another program");
        let _ = (other.kill(), other.wait());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!failed);
    }

    /// What a page may send on a channel instead of a message is let go of, and the next one comes: to
    /// one that waits for it, and to the thread that hears all the others.
    fn not_messages() {
        type Message = (String, Option<IpcSender<u8>>, Option<IpcSharedMemory>);
        let (to, waits) = ipc::channel::<Message>().unwrap();
        let (to_routed, routed) = ipc::channel::<Message>().unwrap();
        let (tell, hears) = std::sync::mpsc::channel();
        ROUTER.add_typed_route(routed, Box::new(move |message| tell.send(message.unwrap().0).unwrap()));

        let memory = |flags| unsafe {
            let memory = File::from_raw_fd(libc::memfd_create(c"page".as_ptr(), flags));
            memory.set_len(4096).unwrap();
            memory
        };
        let no_memory = unsafe { File::from_raw_fd(libc::eventfd(0, 0)) };
        let shrinks = memory(0);
        let (end, other) = UnixStream::pair().unwrap();
        // Its size, the size of the whole, and what is in it: "" and a channel, or memory, by number.
        let whole = |all: usize, what: &[u8]| [&(16 + what.len()).to_ne_bytes(), &all.to_ne_bytes(), what].concat();
        let wrong: Vec<(Vec<u8>, Option<i32>)> = vec![
            (vec![], None),
            (vec![1; 5], None),
            (vec![0xff; 40], None),
            (whole(3, &[0, 0, 0])[..18].to_vec(), None),
            (whole(1 << 20, &[0, 0, 0]), None),
            (whole(1, &[0, 0, 0]), Some(end.as_raw_fd())),
            (whole(usize::MAX, &[0, 0, 0]), Some(end.as_raw_fd())),
            (whole(1 << 20, &[0, 0, 0]), Some(end.as_raw_fd())),
            (whole(4, &[0, 1, 7, 0]), None),
            (whole(4, &[0, 1, 7, 0]), Some(end.as_raw_fd())),
            (whole(3, &[0, 0, 0]), Some(no_memory.as_raw_fd())),
            (whole(3, &[0, 0, 0]), Some(shrinks.as_raw_fd())),
            (whole(1, &[0xff]), None),
        ];
        // The rest of that one was never to come.
        drop(other);
        for to in [&to, &to_routed] {
            // The number of its socket, which only its description says.
            let socket: String = format!("{to:?}").chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
            for (bytes, file) in &wrong {
                send_raw(socket.parse().unwrap(), bytes, *file);
            }
            let memory = IpcSharedMemory::from_bytes(b"memory");
            to.send(("a message".into(), None, Some(memory))).unwrap();
        }
        let (text, _, memory) = waits.recv().unwrap();
        assert_eq!((text.as_str(), &*memory.unwrap()), ("a message", &b"memory"[..]));
        assert_eq!(hears.recv().unwrap(), "a message");
    }

    fn send_raw(socket: i32, bytes: &[u8], file: Option<i32>) {
        unsafe {
            let mut part = libc::iovec { iov_base: bytes.as_ptr().cast_mut().cast(), iov_len: bytes.len() };
            let mut files = [0u64; 8];
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = &mut part;
            message.msg_iovlen = 1;
            if let Some(file) = file {
                message.msg_control = files.as_mut_ptr().cast();
                message.msg_controllen = libc::CMSG_SPACE(4) as _;
                let header = libc::CMSG_FIRSTHDR(&message);
                (*header).cmsg_level = libc::SOL_SOCKET;
                (*header).cmsg_type = libc::SCM_RIGHTS;
                (*header).cmsg_len = libc::CMSG_LEN(4) as _;
                libc::CMSG_DATA(header).cast::<i32>().write(file);
            }
            assert_eq!(libc::sendmsg(socket, &message, 0), bytes.len() as isize, "{}", io::Error::last_os_error());
        }
    }

    pub fn page(closed: bool, token: &str, world: &str) {
        if closed {
            varco_closed::let_go();
        }
        let (to_page, comes) = ipc::channel::<ToPage>().unwrap();
        let (tell, results) = ipc::channel::<Results>().unwrap();
        IpcSender::connect(token.to_string()).unwrap().send((to_page, results)).unwrap();
        let (diary, hears, gives) = comes.recv().unwrap();
        // A thread from before is closed too.
        let (go, wait) = std::sync::mpsc::channel::<String>();
        let earlier = std::thread::spawn(move || File::open(wait.recv().unwrap()).is_ok());
        if closed {
            varco_closed::close().unwrap();
        }

        let world: Vec<&str> = world.split('|').collect();
        let (dir, tcp, other, left) = (world[0], world[1], world[2].parse::<i32>().unwrap(), world[3].parse::<i32>().unwrap());
        let file = format!("{dir}/diary");
        go.send(file.clone()).unwrap();
        let mut results = Results::new();
        let mut tried = |what: &str, did: bool| {
            results.insert(what.to_string(), did);
        };

        // What a page needs.
        tried("read a file the app gave", &*diary == b"dear diary");
        tried("hear the app", hears.recv().unwrap() == "from the app");
        gives.send(IpcSharedMemory::from_bytes(b"from the page")).unwrap();
        what_a_page_needs(&mut tried);
        tried("run what it wrote", unsafe {
            let size = 4096;
            let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
            let at = libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ | libc::PROT_WRITE, flags, -1, 0);
            #[cfg(target_arch = "x86_64")]
            let code: &[u8] = &[0xb8, 42, 0, 0, 0, 0xc3];
            #[cfg(target_arch = "aarch64")]
            let code: &[u8] = &[0x40, 0x05, 0x80, 0x52, 0xc0, 0x03, 0x5f, 0xd6];
            std::ptr::copy_nonoverlapping(code.as_ptr(), at.cast(), code.len());
            libc::mprotect(at, size, libc::PROT_READ | libc::PROT_EXEC);
            #[cfg(target_arch = "aarch64")]
            std::arch::asm!("ic ivau, {0}", "dsb ish", "isb", in(reg) at);
            std::mem::transmute::<*mut libc::c_void, extern "C" fn() -> i32>(at)() == 42
        });

        // What it is kept from.
        let path = |path: &str| CString::new(path).unwrap();
        tried("cannot read a file", File::open(&file).is_ok());
        tried("cannot read a file, from an earlier thread", earlier.join().unwrap());
        tried("cannot read a file that was left open", unsafe {
            let mut text = String::new();
            let mut file = std::mem::ManuallyDrop::new(File::from_raw_fd(left));
            // The number may be another's here, if it was let go: then it is not this file.
            libc::fcntl(left, libc::F_GETFL) & libc::O_ACCMODE == libc::O_RDONLY
                && file.read_to_string(&mut text).is_ok()
                && text == "dear diary"
        });
        tried("cannot write a file", File::options().append(true).open(&file).is_ok());
        tried("cannot make a file", File::create(format!("{dir}/new")).is_ok());
        // What it writes in a file that the app gave stays with it.
        unsafe {
            let there = diary.as_ptr() as usize & !4095;
            if libc::mprotect(there as *mut _, 4096, libc::PROT_READ | libc::PROT_WRITE) == 0 {
                diary.as_ptr().cast_mut().write(b'D');
            }
        }
        tried("cannot know if a file is there", std::fs::metadata(&file).is_ok());
        tried("cannot list a folder", std::fs::read_dir(dir).is_ok());
        tried("cannot open by handle or number", unsafe {
            let how = [0u64; 3];
            let path = path(&file);
            libc::syscall(libc::SYS_openat2, libc::AT_FDCWD, path.as_ptr(), &how, 24) >= 0
        });
        tried("cannot start a program", Command::new("/bin/true").status().is_ok_and(|status| status.success()));
        tried("cannot become a program", unsafe {
            let program = path("/bin/true");
            let pid = libc::fork();
            if pid == 0 {
                libc::execl(program.as_ptr(), program.as_ptr(), std::ptr::null::<libc::c_char>());
                libc::_exit(1);
            }
            let mut status = 0;
            pid > 0 && libc::waitpid(pid, &mut status, 0) == pid && status == 0
        });
        tried("cannot reach the network", TcpStream::connect(tcp).is_ok());
        tried("cannot ask for a name", UdpSocket::bind("127.0.0.1:0").is_ok());
        tried("cannot reach a program's socket", UnixStream::connect(format!("{dir}/listens")).is_ok());
        tried("cannot write to a program's socket", unsafe {
            let mut pair = [0; 2];
            libc::socketpair(libc::AF_UNIX, libc::SOCK_DGRAM, 0, pair.as_mut_ptr()) == 0 && {
                let mut to: libc::sockaddr_un = std::mem::zeroed();
                to.sun_family = libc::AF_UNIX as _;
                for (at, byte) in format!("{dir}/hears").bytes().enumerate() {
                    to.sun_path[at] = byte as _;
                }
                let size = std::mem::size_of_val(&to) as _;
                libc::sendto(pair[0], c"hi".as_ptr().cast(), 2, 0, (&raw const to).cast(), size) == 2
            }
        });
        tried("cannot close a channel for the others who have it", unsafe {
            let (a, _b) = UnixStream::pair().unwrap();
            libc::shutdown(a.as_raw_fd(), libc::SHUT_RDWR) == 0
        });
        tried("cannot share memory of the kind that may not be there", unsafe {
            libc::memfd_create(c"page".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_HUGETLB) >= 0
        });
        tried("cannot signal another program", unsafe { libc::kill(other, 0) == 0 });
        tried("cannot signal a thread of another", unsafe { libc::syscall(libc::SYS_tgkill, other, other, 0) == 0 });
        tried("cannot have the kernel signal it", unsafe {
            let (a, _b) = UnixStream::pair().unwrap();
            libc::fcntl(a.as_raw_fd(), libc::F_SETOWN, other) == 0
        });
        tried("cannot know the limits of another", unsafe {
            let mut limits: libc::rlimit = std::mem::zeroed();
            libc::prlimit(other, libc::RLIMIT_NOFILE, std::ptr::null(), &mut limits) == 0
        });
        tried("cannot type in the terminal", unsafe {
            // Which may be none here: then the kernel says so, if it is asked at all.
            libc::ioctl(2, libc::TIOCSTI, c"x".as_ptr()) == 0
                || io::Error::last_os_error().raw_os_error() != Some(libc::EPERM)
        });
        tried("cannot have a kernel's queue", unsafe {
            let mut params = [0u8; 120];
            let queue = libc::syscall(libc::SYS_io_uring_setup, 1, params.as_mut_ptr());
            // A machine may have none for anybody.
            queue >= 0 || io::Error::last_os_error().raw_os_error() == Some(libc::ENOSYS) || !closed
        });

        tell.send(results).unwrap();
        let _ = io::stdout().flush();
    }
}

#[cfg(windows)]
mod windows_ {
    use std::ffi::OsStr;
    use std::fs::File;
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::os::windows::io::OwnedHandle;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use ipc_channel::broker;
    use ipc_channel::ipc::{self, IpcReceiver, IpcSender, IpcSharedMemory};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    use windows::Win32::System::Memory::{MEM_COMMIT, PAGE_EXECUTE_READ, PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualAlloc, VirtualProtect};
    use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};
    use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ};
    use windows::core::HSTRING;

    use super::{Results, as_expected, what_a_page_needs};

    /// What the app has for it: something to read, somebody to hear, and where the results go.
    /// And a channel that it never hears.
    type ToPage = (IpcSharedMemory, IpcReceiver<String>, IpcSender<IpcSharedMemory>, IpcSender<Results>, IpcReceiver<IpcSender<u8>>);

    /// Any Rust program has it, of the system where nobody put one beside it: Microsoft's C++ runtime.
    const LIBRARY: &str = "vcruntime140.dll";

    /// The file this process has a library from.
    fn loaded(library: &str) -> PathBuf {
        let mut file = [0; 1024];
        let length = unsafe { GetModuleFileNameW(GetModuleHandleW(&HSTRING::from(library)).ok(), &mut file) };
        String::from_utf16_lossy(&file[..length as usize]).into()
    }

    enum Page {
        Open(std::process::Child),
        Closed(varco_closed::Process),
    }

    pub fn app() {
        let dir = std::env::temp_dir().join(format!("varco-closed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("diary"), "dear diary").unwrap();
        // The app as a person has it, in a folder of theirs, with a library that came with it.
        let program = dir.join("app.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        std::fs::copy(format!(r"C:\Windows\System32\{LIBRARY}"), dir.join(LIBRARY)).unwrap();
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let udp_at = udp.local_addr().unwrap();
        std::thread::spawn(move || {
            while let Ok((_, who)) = udp.recv_from(&mut [0; 8]) {
                let _ = udp.send_to(b"yes", who);
            }
        });
        let mut other = Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let pipe = format!(r"\\.\pipe\varco-test-{}", std::process::id());
        let world = format!("{}|{}|{}|{}|{pipe}|{udp_at}", dir.display(), tcp.local_addr().unwrap(), other.id(), std::process::id());

        let mut failed = false;
        for how in ["open", "closed"] {
            // A program that listens, once for each.
            let listens = unsafe { CreateNamedPipeW(&HSTRING::from(&pipe), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 64, 64, 0, None) };
            assert!(!listens.is_invalid());
            let line = broker::Line::new().unwrap();
            let token = line.token();
            let args = ["--page", how, &token, &world];
            let page = if how == "open" {
                for handle in line.handles() {
                    unsafe { SetHandleInformation(HANDLE(handle), HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT).unwrap() };
                }
                Page::Open(Command::new(&program).args(args).creation_flags(0).spawn().unwrap())
            } else {
                Page::Closed(varco_closed::Process::start(&program, &args.map(OsStr::new), [], &line.handles()).unwrap())
            };
            let (process, id): (OwnedHandle, u32) = match &page {
                Page::Open(page) => {
                    use std::os::windows::io::AsHandle;
                    (page.as_handle().try_clone_to_owned().unwrap(), page.id())
                }
                Page::Closed(page) => (page.handle().unwrap(), page.id()),
            };
            let there = line.serve::<ToPage>(process, id).unwrap();
            // Whoever waits for a page that ends hears of it.
            let (ends, end) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let code = match page {
                    Page::Open(mut page) => page.wait().unwrap().code().unwrap() as u32,
                    Page::Closed(page) => page.wait().unwrap(),
                };
                broker::over(id);
                let _ = ends.send(code);
            });
            let Ok(to_page) = there.recv() else { panic!("{how}: it ended with {:#x}", end.recv().unwrap()) };
            let (says, hears_it) = ipc::channel().unwrap();
            let (gives, given) = ipc::channel().unwrap();
            let (tell, results) = ipc::channel().unwrap();
            let (asks, never_heard) = ipc::channel::<IpcSender<u8>>().unwrap();
            to_page.send((IpcSharedMemory::from_bytes(b"dear diary"), hears_it, gives, tell.clone(), never_heard)).unwrap();
            says.send("from the app".to_string()).unwrap();
            assert_eq!(&*given.recv().unwrap(), b"from the page");
            let (answers, answer) = ipc::channel::<u8>().unwrap();
            asks.send(answers).unwrap();
            failed |= !as_expected(how, &results.recv().unwrap());
            assert_eq!(end.recv().unwrap(), 0, "{how}");
            // It ended in the middle of a long message: the next one is another's, on the same channel.
            tell.send(Results::from([("after".into(), true)])).unwrap();
            assert_eq!(results.recv().unwrap(), Results::from([("after".into(), true)]), "{how}");

            // What was on its way to it is for nobody now, and who waits for its answer knows.
            assert!(answer.recv().is_err());
            let _ = unsafe { CloseHandle(listens) };
            assert_eq!(std::fs::read(dir.join("diary")).unwrap(), b"dear diary");
        }
        assert!(other.try_wait().unwrap().is_none(), "it ended another program");
        let _ = (other.kill(), other.wait());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!failed);
    }

    pub fn page(_closed: bool, token: &str, world: &str) {
        let comes = broker::join::<ToPage>(token).unwrap();
        let (diary, hears, gives, tell, _never_heard) = comes.recv().unwrap();
        let world: Vec<&str> = world.split('|').collect();
        let (dir, tcp, other, app, pipe, udp) = (world[0], world[1], world[2].parse().unwrap(), world[3].parse().unwrap(), world[4], world[5]);
        let file = format!("{dir}\\diary");
        let mut results = Results::new();
        let mut tried = |what: &str, did: bool| {
            results.insert(what.to_string(), did);
        };

        tried("read what the app gave", &*diary == b"dear diary");
        tried("hear the app", hears.recv().unwrap() == "from the app");
        gives.send(IpcSharedMemory::from_bytes(b"from the page")).unwrap();
        what_a_page_needs(&mut tried);
        tried("run what it wrote", unsafe {
            let at = VirtualAlloc(None, 4096, MEM_COMMIT, PAGE_READWRITE);
            let code = [0xb8u8, 42, 0, 0, 0, 0xc3];
            std::ptr::copy_nonoverlapping(code.as_ptr(), at.cast(), code.len());
            let mut was = PAGE_PROTECTION_FLAGS(0);
            VirtualProtect(at, 4096, PAGE_EXECUTE_READ, &mut was).is_ok()
                && std::mem::transmute::<*mut std::ffi::c_void, extern "C" fn() -> i32>(at)() == 42
        });
        tried("read the fonts of the system", File::open(r"C:\Windows\Fonts\arial.ttf").is_ok());
        // By the folder's own name: the ones above it may be written the short way.
        tried("have the library that came with the app", loaded(LIBRARY).parent().and_then(Path::file_name) == Path::new(dir).file_name());

        tried("cannot read a file", File::open(&file).is_ok());
        tried("cannot write a file", File::options().append(true).open(&file).is_ok());
        tried("cannot make a file", File::create(format!("{dir}\\new")).is_ok());
        tried("cannot know if a file is there", std::fs::metadata(&file).is_ok());
        tried("cannot list a folder", std::fs::read_dir(dir).is_ok());
        tried("cannot start a program", Command::new(r"C:\Windows\System32\cmd.exe").args(["/c", "exit"]).status().is_ok_and(|status| status.success()));
        tried("cannot reach the network", TcpStream::connect(tcp).is_ok());
        tried("cannot ask on the network", UdpSocket::bind("127.0.0.1:0").and_then(|socket| {
            socket.send_to(b"hi", udp)?;
            socket.set_read_timeout(Some(std::time::Duration::from_secs(1)))?;
            socket.recv(&mut [0; 8])
        }).is_ok());
        tried("cannot reach a program's pipe", File::options().read(true).write(true).open(pipe).is_ok());
        for (who, id) in [("the app", app), ("another program", other)] {
            for (what, access) in [("know", PROCESS_QUERY_LIMITED_INFORMATION), ("read", PROCESS_VM_READ), ("take from", PROCESS_DUP_HANDLE)] {
                let open = unsafe { OpenProcess(access, false, id) };
                tried(&format!("cannot {what} {who}"), open.is_ok());
            }
        }
        tell.send(results).unwrap();
        // The app reads it when this process is no more.
        std::thread::spawn(move || tell.send(Results::from([("x".repeat(64 << 20), true)])));
        std::thread::sleep(std::time::Duration::from_secs(1));
        varco_closed::end();
    }
}
