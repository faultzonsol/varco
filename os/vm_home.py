"""Private, optional VM data disk. Only a brand new temporary file is formatted."""

from contextlib import contextmanager
import fcntl
import os
from pathlib import Path
import stat
import subprocess
import tempfile

SIZE = 1 << 30
LABEL = "VarcoHome"
# Reserve this filesystem identity for version 1 of the development home.
UUID = "75e01e15-593b-4ce8-92d3-03695b347bd0"


def data_directory():
    # Keep user files outside the build tree so cargo clean cannot erase them.
    base = Path(os.environ.get("XDG_DATA_HOME", ""))
    if not base.is_absolute():
        base = Path.home() / ".local/share"
    return base / "varco-os" / "development"


@contextmanager
def exclusive(directory):
    lock = os.open(directory, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit("Another Varco VM or disk publisher is using this directory")
        yield
    finally:
        os.close(lock)


def create_home(path):
    # Publish only a completed filesystem. link() refuses an existing name,
    # including a dangling symlink or a file created while mkfs was running.
    with tempfile.NamedTemporaryFile(dir=path.parent) as disk:
        disk.truncate(SIZE)
        fd = disk.fileno()
        subprocess.run(["mkfs.ext4", "-q", "-L", LABEL, "-U", UUID, "-E", "root_owner=1000:1000",
                        f"/proc/self/fd/{fd}"], pass_fds=(fd,), check=True)
        os.fsync(fd)
        os.link(disk.name, path)


def verify_home(fd):
    # Never follow a substituted path between a check and starting QEMU.
    # All tools get the exact same regular file via an inherited descriptor.
    info = os.fstat(fd)
    if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid() or info.st_nlink != 1
            or info.st_size != SIZE or stat.S_IMODE(info.st_mode) != 0o600):
        raise SystemExit("Expected a private 1 GiB Varco home file owned by the current user")
    path = f"/proc/self/fd/{fd}"
    header = subprocess.check_output(["dumpe2fs", "-h", path], pass_fds=(fd,), text=True,
                                     env=dict(os.environ, LC_ALL="C"), stderr=subprocess.DEVNULL)
    fields = {}
    for line in header.splitlines():
        key, _, value = line.partition(":")
        fields[key] = value.strip()
    features = fields.get("Filesystem features", "").split()
    if (fields.get("Filesystem volume name") != LABEL or fields.get("Filesystem UUID") != UUID
            or fields.get("Filesystem state") != "clean"
            or "needs_recovery" in features or not {"has_journal", "extent"}.issubset(features)):
        raise SystemExit("Unexpected or unclean Varco home. Back it up and inspect it offline")
    subprocess.run(["e2fsck", "-fn", path], pass_fds=(fd,), check=True, stdout=subprocess.DEVNULL)


@contextmanager
def home_disk(directory):
    path = Path(directory) / "home.img"
    try:
        path.lstat()
    except FileNotFoundError:
        create_home(path)
    fd = os.open(path, os.O_PATH | os.O_NOFOLLOW)
    try:
        verify_home(fd)
        yield fd
    finally:
        os.close(fd)
