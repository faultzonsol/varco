"""Offline inventory tests using tiny, locally built .deb archives."""

import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from package_inventory import write_inventory


@unittest.skipUnless(shutil.which("dpkg-deb") and shutil.which("dpkg-query"), "requires Debian package tools")
class Inventory(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)
        self.root = self.work / "guest"
        self.db = self.root / "var/lib/dpkg"
        self.cache = self.work / "cache"
        self.marker = self.work / "script-ran"
        self.root.mkdir()
        self.cache.mkdir()
        self.manifest = {"architecture": "amd64", "packages": {}}

    def package(self, name="varco-runtime", arch="amd64", fields="Multi-Arch: same", symlink=False):
        root = self.work / name
        control = root / "DEBIAN"
        control.mkdir(parents=True)
        (control / "control").write_text(f"""Package: {name}
Version: 2:1.0-1
Architecture: {arch}
Maintainer: Test <test@example.org>
{fields}
Description: Synthetic package
 A second line.
""")
        (control / "postinst").write_text(f"#!/bin/sh\ntouch '{self.marker}'\n")
        (control / "postinst").chmod(0o755)
        (control / "conffiles").write_text(f"/etc/{name}.conf\nremove-on-upgrade /etc/old-{name}.conf\n")
        (root / "etc").mkdir()
        config = root / f"etc/{name}.conf"
        if symlink:
            config.symlink_to("/etc/hosts")
        else:
            config.write_bytes(b"original\n")
        folder = root / f"usr/share/{name}"
        folder.mkdir(parents=True)
        (folder / "example file").write_text("hello")
        (folder / "alias").symlink_to("example file")
        deb = self.work / f"{name}.deb"
        subprocess.run(["dpkg-deb", "--build", "--root-owner-group", root, deb], check=True, capture_output=True)
        digest = hashlib.sha256(deb.read_bytes()).hexdigest()
        self.manifest["packages"][name] = dict(version="2:1.0-1", architecture=arch,
                                               bytes=deb.stat().st_size, sha256=digest)
        return deb.rename(self.cache / f"{digest}.deb")

    def test_query_and_file_ownership_without_running_package_code(self):
        self.package()
        self.package("varco-app", "all", "Depends: varco-runtime")
        (self.db / "info").mkdir(parents=True)
        # A local edit in the staged guest must never become the archive checksum.
        (self.root / "etc").mkdir()
        (self.root / "etc/varco-runtime.conf").write_bytes(b"edited\n")
        write_inventory(self.root, self.manifest, self.cache)
        state = subprocess.check_output([
            "dpkg-query", f"--admindir={self.db}", "-W",
            "-f", "${binary:Package} ${Version} ${Status} ${Depends}\n${Conffiles}\n",
        ], text=True)
        self.assertIn("varco-runtime:amd64 2:1.0-1 install ok unpacked", state)
        self.assertIn("varco-app 2:1.0-1 install ok unpacked varco-runtime", state)
        digest = hashlib.md5(b"original\n", usedforsecurity=False).hexdigest()
        self.assertIn(f"/etc/varco-runtime.conf {digest}", state)
        self.assertNotIn("/etc/old-", state)
        script = self.db / "info/varco-runtime:amd64.postinst"
        self.assertTrue(script.stat().st_mode & 0o111)
        self.assertFalse(self.marker.exists())
        files = subprocess.check_output(["dpkg", f"--admindir={self.db}", "-L", "varco-app"], text=True).splitlines()
        self.assertIn("/usr/share/varco-app/example file", files)
        self.assertIn("/usr/share/varco-app/alias", files)
        self.assertIn("/etc/varco-app.conf", files)

    @unittest.skipUnless(Path("/usr/bin/apt-get").is_file(), "requires APT")
    def test_apt_resolves_a_local_app_without_downloading_the_base(self):
        self.package()
        write_inventory(self.root, self.manifest, self.cache)
        app = self.package("varco-app", "all", "Depends: varco-runtime (>= 2:1.0)")
        for directory in ("etc/apt/apt.conf.d", "etc/apt/sources.list.d", "etc/apt/preferences.d",
                          "var/lib/apt/lists/partial", "var/cache/apt/archives/partial", "var/log/apt"):
            (self.root / directory).mkdir(parents=True)
        config = self.work / "apt.conf"
        config.write_text(f'''Dir "{self.root}/";
Dir::Etc "{self.root}/etc/apt/";
Dir::State::status "{self.db}/status";
APT::Architecture "amd64";
APT::Architectures {{ "amd64"; }};
''')
        plan = subprocess.check_output(
            ["/usr/bin/apt-get", "--simulate", "--no-download", "install", app],
            env=dict(os.environ, APT_CONFIG=str(config), LC_ALL="C"), text=True)
        self.assertIn("Inst varco-app ", plan)
        self.assertNotIn("Inst varco-runtime ", plan)
        self.assertIn("Conf varco-runtime ", plan)
        self.assertFalse(self.marker.exists())

    def test_manifest_mismatch_does_not_publish_an_inventory(self):
        archive = self.package()
        self.manifest["packages"]["varco-runtime"]["version"] = "9"
        with self.assertRaisesRegex(ValueError, "identity"):
            write_inventory(self.root, self.manifest, self.cache)
        archive.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "checksum"):
            write_inventory(self.root, self.manifest, self.cache)
        self.assertFalse((self.db / "status").exists())
        self.assertFalse((self.db / "info").exists())

    def test_refuse_nonregular_conffiles(self):
        self.package(symlink=True)
        with self.assertRaisesRegex(ValueError, "regular conffile"):
            write_inventory(self.root, self.manifest, self.cache)
        self.assertFalse((self.db / "status").exists())

    def test_never_overwrite_an_inventory_or_follow_a_guest_directory_link(self):
        self.package()
        outside = self.work / "outside"
        outside.mkdir()
        (self.root / "var").symlink_to(outside)
        with self.assertRaisesRegex(ValueError, "symlink"):
            write_inventory(self.root, self.manifest, self.cache)
        self.assertEqual(list(outside.iterdir()), [])
        (self.root / "var").unlink()
        write_inventory(self.root, self.manifest, self.cache)
        status = self.db / "status"
        before = status.read_bytes()
        with self.assertRaisesRegex(ValueError, "overwrite"):
            write_inventory(self.root, self.manifest, self.cache)
        self.assertEqual(status.read_bytes(), before)


if __name__ == "__main__":
    unittest.main()
