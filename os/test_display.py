"""Check the QEMU display choices without requiring a graphics card."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
import runpy
import subprocess
import unittest
from unittest.mock import patch

runner = runpy.run_path(str(Path(__file__).with_name("run-live")))


class Display(unittest.TestCase):
    def options(self, *argv):
        args = runner["parse_args"](argv)
        with redirect_stdout(StringIO()):
            return runner["display_options"](args.graphics, args.headless)

    @patch.object(Path, "glob", return_value=[Path("/dev/dri/renderD128")])
    @patch("os.access", return_value=True)
    @patch("subprocess.check_output", return_value=b"none\ngtk\negl-headless\n")
    @patch("subprocess.run")
    def test_auto_checks_a_paused_device_without_disks(self, run, displays, access, nodes):
        run.return_value.returncode = 0
        for argv in [(), ("--persistent",)]:
            self.assertEqual(self.options(*argv), ["-vga", "none", "-device", "virtio-vga-gl", "-display", "gtk,gl=on"])
        cmd = run.call_args.args[0]
        self.assertIn("-S", cmd)
        self.assertIn("egl-headless", cmd)
        self.assertNotIn("-drive", cmd)
        run.return_value.returncode = 1
        self.assertEqual(self.options(), ["-vga", "virtio"])
        run.side_effect = subprocess.TimeoutExpired(cmd, 5)
        self.assertEqual(self.options(), ["-vga", "virtio"])
        displays.return_value = b"none\nsdl\n"
        run.reset_mock()
        self.assertEqual(self.options(), ["-vga", "virtio"])
        run.assert_not_called()

    @patch("subprocess.check_output")
    def test_no_device_or_explicit_choice_skips_the_probe(self, probe):
        with patch.object(Path, "glob", return_value=[]):
            self.assertEqual(self.options(), ["-vga", "virtio"])
        self.assertEqual(self.options("--graphics", "software"), ["-vga", "virtio"])
        self.assertIn("virtio-vga-gl", self.options("--graphics", "virgl"))
        for mode in ("--test", "--test-home", "--test-network", "--test-packages"):
            self.assertEqual(self.options(mode), ["-vga", "virtio", "-display", "none"])
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                self.options(mode, "--graphics", "virgl")
        probe.assert_not_called()


if __name__ == "__main__":
    unittest.main()
