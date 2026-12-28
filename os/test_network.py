"""Offline checks for QEMU network modes and the guest's CA bundle."""

from contextlib import redirect_stderr
from io import StringIO
from pathlib import Path
import runpy
import tempfile
import unittest

HERE = Path(__file__).parent
runner = runpy.run_path(str(HERE / "run-live"))
configure_network = runpy.run_path(str(HERE / "build-live"))["configure_network"]


class Network(unittest.TestCase):
    def test_only_interactive_sessions_and_online_tests_enable_nat(self):
        for argv in ([], ["--persistent"], ["--test-network"], ["--test-packages"]):
            with self.subTest(argv=argv):
                args = runner["parse_args"](argv)
                self.assertEqual(runner["network_options"](args), ["-nic", "user,model=virtio-net-pci,ipv4=on,ipv6=off"])
        for argv in (["--offline"], ["--persistent", "--offline"], ["--test"], ["--test-home"]):
            with self.subTest(argv=argv):
                args = runner["parse_args"](argv)
                self.assertEqual(runner["network_options"](args), ["-nic", "none"])

    def test_conflicting_network_test_modes_are_rejected(self):
        for test in ("--test-network", "--test-packages"):
            for option in ("--offline", "--persistent", "--test", "--test-home", "--test-packages"):
                if test == option:
                    continue
                with self.subTest(test=test, option=option), redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                    runner["parse_args"]([test, option])

    def test_only_debian_mozilla_roots_in_the_bundle(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            mozilla = root / "usr/share/ca-certificates/mozilla"
            mozilla.mkdir(parents=True)
            (mozilla / "z.crt").write_bytes(b"second\n")
            (mozilla / "a.crt").write_bytes(b"first")
            (mozilla.parent / "other.crt").write_bytes(b"unexpected")
            configure_network(root)
            self.assertEqual((root / "etc/ssl/certs/ca-certificates.crt").read_bytes(), b"first\nsecond\n")
            self.assertEqual((root / "etc/resolv.conf").read_text(), "nameserver 10.0.2.3\n")
            config = (root / "etc/systemd/network/10-varco.network").read_text()
            self.assertIn("Driver=virtio_net", config)
            self.assertIn("DHCP=ipv4", config)

    def test_missing_ca_roots_stop_the_build(self):
        with tempfile.TemporaryDirectory() as work, self.assertRaisesRegex(ValueError, "Mozilla"):
            root = Path(work)
            configure_network(root)


if __name__ == "__main__":
    unittest.main()
