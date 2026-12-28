"""Offline checks for the Debian package manifest."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import resolve_packages as packages


class SessionPackages(unittest.TestCase):
    def setUp(self):
        self.url = packages.mirror("debian") + "pool/main/f/foot/foot_1.2_amd64.deb"
        self.row = f"'{self.url}' foot_1%3a1.2_amd64.deb 100 SHA256:{'a' * 64}"

    def test_package_list(self):
        names = packages.requested_packages((packages.HERE / "varco.list.chroot").read_text())
        self.assertIn("libwayland-client0", names)
        self.assertTrue({"foot", "thunar", "swaybar", "swaybg"}.isdisjoint(names))
        niri = packages.requested_packages((packages.HERE / "compositor/niri.list").read_text())
        self.assertIn("libinput10", niri)
        self.assertNotIn("sway", names + niri)
        for text in ("", "sway --reinstall", "./local.deb", "foot:arm64"):
            with self.subTest(text=text), self.assertRaises(ValueError):
                packages.requested_packages(text)

    def test_versions_and_sources(self):
        dependency = packages.mirror("debian-security") + "pool/updates/main/d/data/data_2_all.deb"
        output = self.row + f"\n'{dependency}' data_2_all.deb 20 SHA256:{'b' * 64}\n"
        result = packages.parse_packages(output, ["foot"])
        self.assertEqual(result["foot"], dict(version="1:1.2", architecture="amd64",
                                              url=self.url, bytes=100, sha256="a" * 64))
        self.assertEqual(result["data"]["architecture"], "all")
        self.assertEqual(result["data"]["url"], dependency)

    def test_incomplete_or_unexpected_results(self):
        for output in ("", self.row + "\n" + self.row, self.row.replace("SHA256:", "MD5Sum:"),
                       self.row.replace("amd64", "arm64"), self.row.replace(packages.SNAPSHOT, "latest")):
            with self.subTest(output=output), self.assertRaises(ValueError):
                packages.parse_packages(output, ["foot"])

    def test_changed_release_stops_before_resolution(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)

            def update(*args, **kwargs):
                for suite in packages.ARCHIVES:
                    (root / f"var/lib/apt/lists/archive_dists_{suite}_InRelease").write_text("different")

            with patch("subprocess.run", side_effect=update), patch("subprocess.check_output") as solve:
                with self.assertRaisesRegex(ValueError, "Unexpected InRelease"):
                    packages.resolve(root, Path(__file__), ["foot"])
                solve.assert_not_called()


if __name__ == "__main__":
    unittest.main()
