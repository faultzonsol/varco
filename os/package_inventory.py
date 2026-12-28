"""Construct the live guest's dpkg inventory from its verified Debian archives.

The builder extracts payloads, with no package scripts or trigger processing.
APT sees their versions and dependencies, but configuration is still pending.
Only use this on a fresh image, before editing any packaged configuration.
"""

from concurrent.futures import ThreadPoolExecutor
import hashlib
import io
from pathlib import Path, PurePosixPath
import re
import subprocess
import tarfile
import tempfile


def _control(deb, name, package):
    # Read the control archive as data. Never extract control paths or invoke
    # maintainer scripts on the builder.
    data = subprocess.check_output(["dpkg-deb", "--ctrl-tarfile", deb])
    files = {}
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for member in archive:
            if member.isdir() and member.name == ".":
                continue
            key = member.name.removeprefix("./")
            if (not member.isfile() or not re.fullmatch(r"[a-z0-9][a-z0-9+.-]*", key)
                    or key in files or key == "list"):
                raise ValueError(f"{name}: invalid control member {member.name!r}")
            files[key] = archive.extractfile(member).read()
    control = files.pop("control").decode().rstrip("\n")
    fields = {}
    for line in control.split("\n"):
        if line.startswith((" ", "\t")) and fields:
            continue
        key, sep, value = line.partition(":")
        key = key.lower()
        if not sep or not key or key in fields or key in ("status", "conffiles"):
            raise ValueError(f"{name}: invalid control field {key!r}")
        fields[key] = value.strip()
    arch = fields.get("architecture")
    if (fields.get("package") != name or fields.get("version") != package["version"]
            or arch != package["architecture"] or arch not in ("amd64", "all")):
        raise ValueError(f"{name}: package identity does not match the manifest")
    prefix = f"{name}:{arch}" if fields.get("multi-arch") == "same" else name
    return prefix, control, files


def _payload(deb, conffiles):
    # Hash the original file in the tar stream. Looking up conffiles in the
    # guest filesystem here could follow an absolute symlink into the host.
    pending = set()
    for entry in conffiles.decode().splitlines():
        if entry.startswith("remove-on-upgrade "):
            # Keep the directive in .conffiles. There is no old version in a fresh image.
            continue
        if not entry.startswith("/") or ".." in PurePosixPath(entry).parts:
            raise ValueError(f"Invalid conffile path: {entry!r}")
        pending.add(entry)
    paths = []
    hashes = []
    with subprocess.Popen(["dpkg-deb", "--fsys-tarfile", deb], stdout=subprocess.PIPE) as process:
        with tarfile.open(fileobj=process.stdout, mode="r|", bufsize=128 * 1024) as archive:
            for member in archive:
                path = PurePosixPath(member.name)
                if path.is_absolute() or ".." in path.parts or "\n" in member.name or "\r" in member.name:
                    raise ValueError(f"Invalid payload path: {member.name!r}")
                guest = f"/{path}"
                paths.append(guest)
                if guest in pending:
                    if not member.isfile():
                        raise ValueError(f"Expected regular conffile: {guest}")
                    # This checksum is the dpkg Conffiles field, not archive authentication.
                    with archive.extractfile(member) as original:
                        digest = hashlib.file_digest(original, lambda: hashlib.md5(usedforsecurity=False))
                    hashes.append(f" {guest} {digest.hexdigest()}")
                    pending.remove(guest)
        # tarfile stops at the end marker. Drain any tar padding before waiting.
        while process.stdout.read(65536):
            pass
    if process.returncode:
        raise subprocess.CalledProcessError(process.returncode, process.args)
    if pending:
        raise ValueError(f"Missing conffiles: {sorted(pending)}")
    return ("\n".join(paths) + "\n").encode(errors="surrogateescape"), hashes


def _record(info, cache, name, package):
    digest = package["sha256"]
    if not re.fullmatch(r"[a-z0-9][a-z0-9+.-]+", name) or not re.fullmatch(r"[0-9a-f]{64}", digest):
        raise ValueError("Invalid manifest entry")
    deb = cache / f"{digest}.deb"
    with deb.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
            raise ValueError(f"{name}: archive checksum mismatch")
    prefix, control, files = _control(deb, name, package)
    files["list"], hashes = _payload(deb, files.get("conffiles", b""))
    for suffix, data in files.items():
        dest = info / f"{prefix}.{suffix}"
        with dest.open("xb") as output:
            output.write(data)
        dest.chmod(0o755 if suffix in ("config", "preinst", "postinst", "prerm", "postrm") else 0o644)
    fields = [control, "Status: install ok unpacked"]
    if hashes:
        fields.extend(["Conffiles:", *hashes])
    return "\n".join(fields) + "\n\n"


def write_inventory(root: Path, manifest: dict, cache: Path) -> None:
    """Populate only root/var/lib/dpkg. A nonempty database is never replaced."""
    if root.is_symlink() or root.resolve() == Path("/"):
        raise ValueError("Expected a fresh guest root")
    db = root
    for part in ("var", "lib", "dpkg"):
        db = db / part
        if db.is_symlink():
            raise ValueError(f"Refusing a symlink in the dpkg database path: {db}")
        db.mkdir(exist_ok=True)
    for name in ("status", "info"):
        path = db / name
        if path.is_symlink() or path.exists() and (name == "status" or any(path.iterdir())):
            raise ValueError(f"Refusing to overwrite dpkg data: {path}")
    for directory in ("updates", "parts", "triggers"):
        (db / directory).mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=db) as tmp:
        stage = Path(tmp)
        info = stage / "info"
        info.mkdir()
        (info / "format").write_text("1\n")
        packages = manifest["packages"]
        with ThreadPoolExecutor(max_workers=4) as workers, (stage / "status").open("x", encoding="utf-8") as status:
            for record in workers.map(lambda name: _record(info, cache, name, packages[name]), sorted(packages)):
                status.write(record)
        info.replace(db / "info")
        (stage / "status").rename(db / "status")
