"""Verify the QEMU command without starting a VM or touching the live disk."""

from contextlib import redirect_stderr, redirect_stdout
import hashlib
from io import StringIO
import json
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch

runner = runpy.run_path(str(Path(__file__).with_name("run-live")))


class Hardened(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.image = root / "varco.img"
        self.image.write_bytes(b"test")
        (root / "manifest.json").write_text(json.dumps({
            "disk_sha256": hashlib.sha256(b"test").hexdigest(),
            "staged_files_sha256": {},
        }))
        (root / "OVMF_VARS_4M.fd").touch()
        self.enterContext(patch.dict(runner["boot"].__globals__, OUTPUT=root))
        self.enterContext(redirect_stdout(StringIO()))
        self.call = self.enterContext(patch("subprocess.call", return_value=1))
        self.popen = self.enterContext(patch("subprocess.Popen"))
        self.kvm = self.enterContext(patch("os.access", return_value=True))
        self.uid = self.enterContext(patch("os.geteuid", return_value=1000))

    def boot(self, *argv):
        args = runner["parse_args"](["--ovmf", str(self.image.parent), *argv])
        runner["boot"](args, self.image)

    def test_incompatible_options_are_rejected(self):
        for option in ("--persistent", "--test-home", "--test-network", "--test-packages", "--graphics=virgl"):
            with self.subTest(option=option), redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                runner["parse_args"](["--hardened", option])

    def test_refuses_root_or_missing_kvm_before_start(self):
        self.uid.return_value = 0
        with self.assertRaisesRegex(SystemExit, "root"):
            self.boot("--hardened")
        self.uid.return_value = 1000
        self.kvm.return_value = False
        with self.assertRaisesRegex(SystemExit, "/dev/kvm"):
            self.boot("--hardened", "--test")
        self.call.assert_not_called()
        self.popen.assert_not_called()

    def assert_hardened(self, cmd):
        self.assertIn("-nodefaults", cmd)
        self.assertIn("-no-user-config", cmd)
        for key, value in {
            "-sandbox": "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny",
            "-accel": "kvm", "-vga": "virtio", "-nic": "none",
        }.items():
            self.assertEqual(cmd.count(key), 1)
            self.assertEqual(cmd[cmd.index(key) + 1], value)
        self.assertEqual(cmd.count("-drive"), 3)
        self.assertIn("if=none,id=os,format=raw,file=varco.img,readonly=on", cmd)
        self.assertNotIn("virtio-vga-gl", cmd)

    def test_interactive_never_probes_gl_or_retries_without_sandbox(self):
        with patch.dict(runner["boot"].__globals__, virgl_available=self.fail), self.assertRaises(SystemExit) as result:
            self.boot("--hardened")
        self.assertEqual(result.exception.code, 1)
        self.call.assert_called_once()
        cmd = self.call.call_args.args[0]
        self.assert_hardened(cmd)
        self.assertEqual(cmd[cmd.index("-serial") + 1], "null")
        self.assertNotIn("-monitor", cmd)

    def test_headless_keeps_sandbox_and_test_output(self):
        with patch.dict(runner["boot"].__globals__, check=lambda *args, **kwargs: None):
            self.boot("--test", "--hardened")
        self.popen.assert_called_once()
        cmd = self.popen.call_args.args[0]
        self.assert_hardened(cmd)
        self.assertEqual(cmd[cmd.index("-display") + 1], "none")
        self.assertEqual(cmd[cmd.index("-serial") + 1], "file:serial.log")

    def test_normal_boot_still_accepts_tcg_and_virgl(self):
        self.kvm.return_value = False
        with self.assertRaises(SystemExit):
            self.boot("--graphics", "virgl")
        cmd = self.call.call_args.args[0]
        self.assertEqual(cmd[cmd.index("-accel") + 1], "tcg")
        self.assertIn("virtio-vga-gl", cmd)
        self.assertIn("if=none,id=os,format=raw,file=varco.img,snapshot=on", cmd)


if __name__ == "__main__":
    unittest.main()
