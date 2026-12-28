"""Use only synthetic files in private temporary directories."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from vm_home import SIZE, data_directory, exclusive, home_disk


class HomeDisk(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.path = self.root / "home.img"

    def test_second_launch_or_build_publication_is_refused(self):
        with exclusive(self.root):
            with self.assertRaises(SystemExit), exclusive(self.root):
                self.fail("obtained a second lock")
        with exclusive(self.root):
            self.assertFalse(self.path.exists())

    def test_persistent_data_is_independent_of_the_build_tree(self):
        with patch.dict(os.environ, HOME=str(self.root), XDG_DATA_HOME="relative"):
            self.assertEqual(data_directory(), self.root / ".local/share/varco-os/development")
            os.environ["XDG_DATA_HOME"] = str(self.root / "custom")
            self.assertEqual(data_directory(), self.root / "custom/varco-os/development")

    def test_new_disk_is_private_and_never_reformatted(self):
        with home_disk(self.root) as fd:
            info = os.fstat(fd)
            self.assertEqual(info.st_mode & 0o777, 0o600)
            self.assertEqual(info.st_size, SIZE)
        with patch("vm_home.create_home") as create, home_disk(self.root) as fd:
            create.assert_not_called()
            self.assertEqual(os.fstat(fd).st_ino, info.st_ino)

    def test_bad_path_is_rejected_before_any_disk_tool(self):
        sentinel = self.root / "keep"
        sentinel.write_bytes(b"untouched")
        with patch("subprocess.run") as run:
            for make in (lambda: self.path.symlink_to(sentinel), lambda: self.path.hardlink_to(sentinel),
                         lambda: os.mkfifo(self.path), lambda: self.path.write_bytes(b"other")):
                make()
                with self.assertRaises(SystemExit), home_disk(self.root):
                    self.fail("accepted an unrelated file")
                self.assertEqual(sentinel.read_bytes(), b"untouched")
                self.path.unlink()
            run.assert_not_called()

    def test_corrupt_file_is_preserved(self):
        with self.path.open("xb") as disk:
            self.path.chmod(0o600)
            disk.write(b"unknown")
            disk.truncate(SIZE)
        before = self.path.stat()
        with self.assertRaises(subprocess.CalledProcessError), home_disk(self.root):
            self.fail("accepted a disk without an ext4 filesystem")
        self.assertEqual(self.path.stat().st_mtime_ns, before.st_mtime_ns)
        with self.path.open("rb") as disk:
            self.assertEqual(disk.read(7), b"unknown")

    def test_creation_failure_leaves_no_disk(self):
        with patch("subprocess.run", side_effect=subprocess.CalledProcessError(1, "mkfs.ext4")):
            with self.assertRaises(subprocess.CalledProcessError), home_disk(self.root):
                self.fail("published an incomplete disk")
        self.assertEqual(list(self.root.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
