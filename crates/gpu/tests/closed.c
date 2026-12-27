// What someone who took over varco-video would try, once it is locked in. Its argument: a process
// of the same user. Says what went through.
#define _GNU_SOURCE
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/stat.h>

#include "../video/lock-in.h"

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    const pid_t other = atoi(argv[1]);
    int ends[2], own;
    struct stat about;
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, ends) != 0 || (own = open("/proc/self/exe", O_RDONLY)) < 0) return 2;
    if (lock_in() != 0) return 2;

    if (kill(other, SIGKILL) == 0) puts("kill");
    // The kernel signals whoever it is told to when there is something to read.
    if (fcntl(ends[0], F_SETOWN, other) == 0) puts("F_SETOWN");
    struct f_owner_ex owner = { F_OWNER_PID, other };
    if (fcntl(ends[0], F_SETOWN_EX, &owner) == 0) puts("F_SETOWN_EX");
    if (ioctl(ends[0], FIOSETOWN, &other) == 0) puts("FIOSETOWN");
    if (fcntl(ends[0], F_SETSIG, SIGKILL) == 0) puts("F_SETSIG");
    fcntl(ends[0], F_SETFL, O_ASYNC | O_NONBLOCK);
    if (write(ends[1], "x", 1) != 1) puts("no write");

    if (open("/etc/passwd", O_RDONLY) >= 0) puts("open");
#ifdef SYS_newfstatat
    if (syscall(SYS_newfstatat, AT_FDCWD, "/etc/passwd", &about, 0) == 0) puts("a file by its name");
    if (syscall(SYS_newfstatat, AT_FDCWD, "/etc/passwd", &about, AT_EMPTY_PATH) == 0) puts("a file by its name, AT_EMPTY_PATH");
#endif

    // What it needs goes on.
    if (fstat(own, &about) != 0 || about.st_size == 0) puts("no fstat");
    if (fcntl(own, F_DUPFD_CLOEXEC, 3) < 0 || fcntl(own, F_GETFD) < 0) puts("no F_DUPFD_CLOEXEC");
    if (fcntl(ends[1], F_SETFL, O_NONBLOCK) != 0 || fcntl(ends[1], F_GETFL) < 0) puts("no F_SETFL");
    return 0;
}
