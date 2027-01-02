#!/usr/bin/env python3
"""Resolve the development session against Debian snapshots without installing anything."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from urllib.parse import unquote

HERE = Path(__file__).resolve().parent
SNAPSHOT = "20270102T000000Z"
# The signed InRelease files identify the exact indexes, even when a snapshot time
# falls between two archive imports.
ARCHIVES = {
    "trixie": ("debian", "bfacad4ca61899ce20d4a0d439f29339f66541561b67506364efb88e27dee870"),
    "trixie-security": ("debian-security", "fb70de162862060365f47d21249d77f61c7417b8e1fd528a681e16ee2683062f"),
    "trixie-backports": ("debian", "4708315f2579dc8dec8042c3984b00bca3cc6f94c3f9233a3003027a32b37e9a"),
}
# What a computer bought lately needs newer than the release: the kernel, its firmware and the graphics drivers.
# APT takes nothing else from the backports unless these ask for it.
NEWER = """Package: src:linux src:linux-signed-amd64 src:linux-base src:firmware-nonfree src:mesa src:libdrm
Pin: release n=trixie-backports
Pin-Priority: 990
"""


def mirror(archive):
    return f"https://snapshot.debian.org/archive/{archive}/{SNAPSHOT}/"


def requested_packages(text):
    names = text.split()
    if not names or any(not re.fullmatch(r"[a-z0-9][a-z0-9+.-]+", name) for name in names):
        raise ValueError("Expected plain package names in varco.list.chroot")
    return names


def parse_packages(output, requested):
    packages = {}
    prefixes = tuple(mirror(archive) + "pool/" for archive, _ in ARCHIVES.values())
    for line in output.splitlines():
        # APT's destination name carries the epoch, which the pool URL omits.
        uri, filename, size, digest = line.split()
        url = uri.strip("'")
        name, version, arch = unquote(filename).split("_")
        if (not url.startswith(prefixes) or arch not in ("amd64.deb", "all.deb")
                or not re.fullmatch(r"SHA256:[0-9a-f]{64}", digest)
                or name in packages or not version or int(size) <= 0):
            raise ValueError(f"Unexpected APT package record: {line}")
        packages[name] = dict(version=version, architecture=arch[:-4], url=url,
                              bytes=int(size), sha256=digest.split(":")[1])
    missing = set(requested) - packages.keys()
    if missing:
        raise ValueError(f"Missing packages: {', '.join(sorted(missing))}")
    return packages


def resolve(root, keyring, requested):
    # Start with empty dpkg state, no host mirrors, hooks, pins or cached archives.
    for directory in ("etc/apt/apt.conf.d", "etc/apt/sources.list.d", "etc/apt/preferences.d",
                      "var/lib/apt/lists/partial", "var/cache/apt/archives/partial", "var/log/apt"):
        (root / directory).mkdir(parents=True)
    (root / "status").touch()
    shutil.copyfile(keyring, root / "debian.gpg")
    config = root / "apt.conf"
    config.write_text(f'''Dir "{root}/";
Dir::Etc "{root}/etc/apt/";
Dir::State::status "{root}/status";
Dir::Bin::methods "/usr/lib/apt/methods";
APT::Architecture "amd64";
APT::Architectures {{ "amd64"; }};
Acquire::Languages "none";
''')
    (root / "etc/apt/sources.list").write_text("".join(
        f"deb [signed-by={root}/debian.gpg check-valid-until=no] {mirror(archive)} {suite} main non-free-firmware\n"
        for suite, (archive, _) in ARCHIVES.items()))
    (root / "etc/apt/preferences.d/newer").write_text(NEWER)
    env = dict(os.environ, APT_CONFIG=str(config), LC_ALL="4708315f2579dc8dec8042c3984b00bca3cc6f94c3f9233a3003027a32b37e9a")
    subprocess.run(["apt-get", "--error-on=any", "update"], env=env, stdout=sys.stderr, check=True)
    for suite, (_, digest) in ARCHIVES.items():
        release, = (root / "var/lib/apt/lists").glob(f"*_dists_{suite}_InRelease")
        if hashlib.sha256(release.read_bytes()).hexdigest() != digest:
            raise ValueError(f"Unexpected InRelease for {suite} at {SNAPSHOT}")
    output = subprocess.check_output([
        "apt-get", "--print-uris", "--download-only", "-qq", "-o", "Acquire::ForceHash=sha256",
        "--no-install-recommends", "install", *requested,
    ], env=env, text=True)
    return {
        "architecture": "amd64",
        "sources": {suite: dict(url=mirror(archive), inrelease_sha256=digest)
                    for suite, (archive, digest) in ARCHIVES.items()},
        "requested": requested,
        "packages": parse_packages(output, requested),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--keyring", type=Path, default=Path("/usr/share/keyrings/debian-archive-keyring.gpg"))
    args = parser.parse_args()
    try:
        requested = requested_packages((HERE / "varco.list.chroot").read_text())
        with tempfile.TemporaryDirectory() as work:
            manifest = resolve(Path(work), args.keyring, requested)
        print(json.dumps(manifest, indent=2, sort_keys=True))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"Cannot resolve the session packages: {error}")


if __name__ == "__main__":
    main()
