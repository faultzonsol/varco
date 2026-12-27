// How varco-video closes itself in (varco-video.c).
#include <errno.h>
#include <fcntl.h>
#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <unistd.h>

// What is left to it: its memory, its threads, the files that are open, and the card's own calls.
// No other file, no network, no other program or process. Everything not named here answers EPERM.
// 0, or why not.
static int lock_in(void) {
#if defined(__x86_64__)
    enum { ARCH = AUDIT_ARCH_X86_64 };
#elif defined(__aarch64__)
    enum { ARCH = AUDIT_ARCH_AARCH64 };
#endif
#define LOAD(field) BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, field))
#define ANSWER(what) BPF_STMT(BPF_RET | BPF_K, what)
#define ALLOW(call) BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_##call, 0, 1), ANSWER(SECCOMP_RET_ALLOW)
// Skips what follows for the other calls.
#define ON(call, lines) BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_##call, 0, lines)
    const uint32_t us = (uint32_t)getpid();
    struct sock_filter rules[] = {
        LOAD(arch),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, ARCH, 1, 0),
        ANSWER(SECCOMP_RET_KILL_PROCESS),
        LOAD(nr),
        ALLOW(read), ALLOW(readv), ALLOW(pread64), ALLOW(write), ALLOW(writev), ALLOW(lseek),
        ALLOW(close), ALLOW(dup), ALLOW(fstat), ALLOW(ppoll),
        ALLOW(sendmsg), ALLOW(sendto), ALLOW(recvfrom), ALLOW(recvmsg), ALLOW(shutdown),
        ALLOW(mmap), ALLOW(munmap), ALLOW(mremap), ALLOW(mprotect), ALLOW(madvise), ALLOW(brk),
        ALLOW(futex), ALLOW(set_robust_list), ALLOW(rseq), ALLOW(membarrier),
        ALLOW(rt_sigaction), ALLOW(rt_sigprocmask), ALLOW(rt_sigreturn), ALLOW(sigaltstack),
        ALLOW(restart_syscall), ALLOW(exit), ALLOW(exit_group),
        ALLOW(clock_gettime), ALLOW(clock_getres), ALLOW(clock_nanosleep), ALLOW(nanosleep), ALLOW(gettimeofday),
        ALLOW(sched_yield), ALLOW(sched_getaffinity), ALLOW(getcpu), ALLOW(getrandom),
        ALLOW(getpid), ALLOW(gettid), ALLOW(sysinfo), ALLOW(uname),
#ifdef SYS_poll
        ALLOW(poll),
#endif
        // Another number for an open file, and its flags. Not whom to tell that there is something
        // to read, or with what signal: the kernel would kill any program for it.
        ON(fcntl, 5), LOAD(args[1]), BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, F_DUPFD_CLOEXEC, 1, 0),
        BPF_JUMP(BPF_JMP | BPF_JGT | BPF_K, F_SETFL, 1, 0), ANSWER(SECCOMP_RET_ALLOW), ANSWER(SECCOMP_RET_ERRNO | EPERM),
        // fstat alone says how large an open file is (glibc's own since 2.39, the oldest one
        // this runs with): newfstatat follows a name whatever its flags are, AT_EMPTY_PATH too.
        // Threads, and no processes. Its newer form hides what it asks behind a pointer: without
        // it, glibc uses this one.
        ON(clone3, 1), ANSWER(SECCOMP_RET_ERRNO | ENOSYS),
        ON(clone, 4), LOAD(args[0]), BPF_JUMP(BPF_JMP | BPF_JSET | BPF_K, 0x00010000 /* CLONE_THREAD */, 0, 1),
        ANSWER(SECCOMP_RET_ALLOW), ANSWER(SECCOMP_RET_ERRNO | EPERM),
        // abort() tells the process itself.
        ON(tgkill, 4), LOAD(args[0]), BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, us, 0, 1),
        ANSWER(SECCOMP_RET_ALLOW), ANSWER(SECCOMP_RET_ERRNO | EPERM),
        // A thread's name.
        ON(prctl, 4), LOAD(args[0]), BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, PR_SET_NAME, 0, 1),
        ANSWER(SECCOMP_RET_ALLOW), ANSWER(SECCOMP_RET_ERRNO | EPERM),
        // The card ('d'), its memory as files ('b') and when they are ready ('>').
        ON(ioctl, 7), LOAD(args[1]), BPF_STMT(BPF_ALU | BPF_AND | BPF_K, 0xff00),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, 'd' << 8, 3, 0), BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, 'b' << 8, 2, 0),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, '>' << 8, 1, 0), ANSWER(SECCOMP_RET_ERRNO | EPERM), ANSWER(SECCOMP_RET_ALLOW),
        ANSWER(SECCOMP_RET_ERRNO | EPERM),
    };
    struct sock_fprog all = { .len = sizeof rules / sizeof *rules, .filter = rules };
    // The driver has threads already: they are locked in too.
    if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 || prctl(PR_SET_DUMPABLE, 0, 0, 0, 0) != 0 ||
        syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, SECCOMP_FILTER_FLAG_TSYNC, &all) != 0)
        return errno;
    return 0;
}
