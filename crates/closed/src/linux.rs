//! A filter on the calls to the kernel (seccomp). The process keeps what is open, its memory and its
//! threads; every other call answers EPERM. It is a list of what is allowed: a call that is not
//! thought of here, or that a newer kernel brings, is not.

use std::io;
use std::mem::offset_of;

use libc::*;

#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xc000_003e; // AUDIT_ARCH_X86_64
#[cfg(target_arch = "aarch64")]
const ARCH: u32 = 0xc000_00b7; // AUDIT_ARCH_AARCH64

/// What a page's process does all day, whatever the arguments are: none of these reaches
/// anything that is not already open in it.
const ALLOWED: &[c_long] = &[
    // What is open: messages to and from the app, and memory shared with it.
    SYS_read, SYS_readv, SYS_pread64, SYS_write, SYS_writev, SYS_lseek, SYS_close, SYS_dup, SYS_dup3,
    // fstat alone says how large an open file is (glibc's own since 2.39, the oldest one this runs
    // with): newfstatat and statx follow a name whatever their flags are, AT_EMPTY_PATH too.
    SYS_fstat, SYS_ftruncate, SYS_pipe2, SYS_eventfd2,
    // (Not shutdown: the other end of a channel is everybody's.)
    SYS_sendmsg, SYS_sendto, SYS_recvmsg, SYS_recvfrom, SYS_getsockopt, SYS_setsockopt,
    SYS_ppoll, SYS_epoll_create1, SYS_epoll_ctl, SYS_epoll_pwait,
    #[cfg(target_arch = "x86_64")]
    SYS_poll,
    #[cfg(target_arch = "x86_64")]
    SYS_epoll_wait,
    // Its memory. A script becomes machine code there: it must be able to run what it wrote.
    SYS_mmap, SYS_munmap, SYS_mremap, SYS_mprotect, SYS_madvise, SYS_brk,
    // Its threads.
    SYS_futex, SYS_set_robust_list, SYS_rseq, SYS_membarrier, SYS_sched_yield, SYS_sched_getaffinity,
    SYS_getcpu, SYS_gettid, SYS_getpid, SYS_exit, SYS_exit_group,
    SYS_rt_sigaction, SYS_rt_sigprocmask, SYS_rt_sigreturn, SYS_sigaltstack, SYS_restart_syscall,
    // The time, chance, and what machine this is.
    SYS_clock_gettime, SYS_clock_getres, SYS_clock_nanosleep, SYS_nanosleep, SYS_gettimeofday,
    SYS_getrandom, SYS_getrusage, SYS_sysinfo, SYS_uname,
];

/// Closes this process, all its threads, for good.
pub fn close() -> io::Result<()> {
    let mut rules = Rules::new();
    for call in ALLOWED {
        rules.on(*call, |rules| rules.answer(SECCOMP_RET_ALLOW));
    }
    // Another number for an open file, and its flags. Not whom to tell that there is something to
    // read, or with what signal: the kernel would kill any program for it.
    rules.on(SYS_fcntl, |rules| {
        rules.load_arg(1);
        rules.allow_if(BPF_JEQ, F_DUPFD_CLOEXEC as u32);
        // That memory it shares stays as long as it is, which the app asks for.
        rules.allow_if(BPF_JEQ, F_ADD_SEALS as u32);
        rules.allow_if(BPF_JEQ, F_GET_SEALS as u32);
        rules.allow_unless(BPF_JGT, F_SETFL as u32);
    });
    // Memory to share, but not of the kind that may not be there when it is read.
    rules.on(SYS_memfd_create, |rules| {
        rules.load_arg(1);
        rules.and(!(MFD_CLOEXEC | MFD_ALLOW_SEALING));
        rules.allow_if(BPF_JEQ, 0);
    });
    // A pair of sockets that know each other, and no other socket. One that takes datagrams would
    // send them to any address in the file system, the journal's and the desktop's too.
    rules.on(SYS_socketpair, |rules| {
        rules.load_arg(0);
        rules.refuse_unless(BPF_JEQ, AF_UNIX as u32);
        rules.load_arg(1);
        rules.and(0xf);
        rules.allow_if(BPF_JEQ, SOCK_SEQPACKET as u32);
        rules.allow_if(BPF_JEQ, SOCK_STREAM as u32);
    });
    // Threads, and no processes. The newer call hides what it asks behind a pointer: without it,
    // glibc makes the older one.
    rules.on(SYS_clone3, |rules| rules.answer(SECCOMP_RET_ERRNO | ENOSYS as u32));
    rules.on(SYS_clone, |rules| {
        rules.load_arg(0);
        rules.allow_if(BPF_JSET, CLONE_THREAD as u32);
    });
    // To its own threads, for one that hangs; and abort().
    let own = std::process::id();
    rules.on(SYS_tgkill, |rules| {
        rules.load_arg(0);
        rules.allow_if(BPF_JEQ, own);
    });
    // Its own limits, to read.
    rules.on(SYS_prlimit64, |rules| {
        rules.load_arg(0);
        rules.refuse_unless(BPF_JEQ, 0);
        rules.load_arg(2);
        rules.refuse_unless(BPF_JEQ, 0);
        rules.load_arg_high(2);
        rules.allow_if(BPF_JEQ, 0);
    });
    // The name of a thread.
    rules.on(SYS_prctl, |rules| {
        rules.load_arg(0);
        rules.allow_if(BPF_JEQ, PR_SET_NAME as u32);
    });
    rules.answer(REFUSED);

    let program = sock_fprog { len: rules.0.len() as u16, filter: rules.0.as_mut_ptr() };
    // SAFETY: the kernel copies the program, which is there until the call is over.
    unsafe {
        // No program it could start would have more rights than it, not even one of root's; and no
        // other process of the person's can look into it.
        if prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || prctl(PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
            // All the threads there are, or none.
            || syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, SECCOMP_FILTER_FLAG_TSYNC, &program) != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Lets go of what the app had open and did not mean to give: a library may open a file without
/// saying that it is not for the programs that are started. The first thing in the process.
pub fn let_go() {
    // SAFETY: nothing in this process has opened anything yet.
    unsafe { syscall(SYS_close_range, 3, u32::MAX, 0) };
}

const REFUSED: u32 = SECCOMP_RET_ERRNO | EPERM as u32;

/// The program the kernel runs before each call. It loads a number and jumps.
struct Rules(Vec<sock_filter>);

impl Rules {
    fn new() -> Self {
        let mut rules = Rules(Vec::new());
        // The calls of another architecture have other numbers. Those of x32, which is this one
        // to the kernel, have numbers that are not in the list.
        rules.load(offset_of!(seccomp_data, arch));
        rules.jump(BPF_JEQ, ARCH, 1, 0);
        rules.answer(SECCOMP_RET_KILL_PROCESS);
        rules.load(offset_of!(seccomp_data, nr));
        rules
    }

    fn step(&mut self, code: u32, k: u32) {
        self.0.push(sock_filter { code: code as u16, jt: 0, jf: 0, k });
    }

    fn load(&mut self, at: usize) {
        self.step(BPF_LD | BPF_W | BPF_ABS, at as u32);
    }

    /// The low half of an argument: all of it, for one that is an `int`.
    fn load_arg(&mut self, which: usize) {
        self.load(offset_of!(seccomp_data, args) + 8 * which);
    }

    fn load_arg_high(&mut self, which: usize) {
        self.load(offset_of!(seccomp_data, args) + 8 * which + 4);
    }

    fn and(&mut self, mask: u32) {
        self.step(BPF_ALU | BPF_AND | BPF_K, mask);
    }

    fn jump(&mut self, test: u32, k: u32, yes: u8, no: u8) {
        self.0.push(sock_filter { code: (BPF_JMP | test | BPF_K) as u16, jt: yes, jf: no, k });
    }

    fn answer(&mut self, answer: u32) {
        self.step(BPF_RET | BPF_K, answer);
    }

    fn allow_if(&mut self, test: u32, k: u32) {
        self.jump(test, k, 0, 1);
        self.answer(SECCOMP_RET_ALLOW);
    }

    fn allow_unless(&mut self, test: u32, k: u32) {
        self.jump(test, k, 1, 0);
        self.answer(SECCOMP_RET_ALLOW);
    }

    fn refuse_unless(&mut self, test: u32, k: u32) {
        self.jump(test, k, 1, 0);
        self.answer(REFUSED);
    }

    /// What to do on one call. If it comes to no answer, the call is refused.
    fn on(&mut self, call: c_long, then: impl FnOnce(&mut Self)) {
        let here = self.0.len();
        self.jump(BPF_JEQ, call as u32, 0, 0);
        then(self);
        self.answer(REFUSED);
        self.0[here].jf = (self.0.len() - here - 1) as u8;
    }
}
