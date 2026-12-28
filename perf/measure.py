"""One Linux/X11 sample, using a fresh profile and Varco's ordinary window."""

import contextlib
import math
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

DEFAULT_CASES = ("startup", "tabs", "layout", "canvas")
CASES = (*DEFAULT_CASES, "canvas_frames")
PAGES = Path(__file__).resolve().with_name("pages")


def pids(root: int) -> list[int]:
    """The browser and its children share a new process group for each sample."""
    group = []
    for path in Path("/proc").glob("[0-9]*"):
        with contextlib.suppress(ProcessLookupError):
            if os.getpgid(int(path.name)) == root:
                group.append(int(path.name))
    if root not in group:
        raise RuntimeError("Varco exited during measurement")
    return group


def _kib(path, field):
    for line in path.read_text().splitlines():
        if line.startswith(field + ":"):
            return int(line.split()[1])
    raise RuntimeError(f"No {field} in {path}")


def _memory(group):
    # Closed page processes can deny access to smaps_rollup. Never report
    # a partial PSS or substitute RSS (which counts shared mappings many times).
    result = {}
    paths = [Path("/proc") / str(pid) for pid in group]
    result["tabs_rss_anon_mib"] = sum(_kib(p / "status", "RssAnon") for p in paths) / 1024
    with contextlib.suppress(PermissionError):
        result["tabs_pss_mib"] = sum(_kib(p / "smaps_rollup", "Pss") for p in paths) / 1024
    return result


def _xdotool(*args):
    cmd = ["xdotool", *args]
    run = subprocess.run(cmd, capture_output=True, text=True, timeout=3)
    if run.returncode:
        if args[0] == "search" and run.returncode == 1 and not run.stderr:
            return ""
        raise RuntimeError(f"{cmd} failed: {run.stderr}")
    return run.stdout.strip()


def _wait(process, read, matches, what, delay=0.03):
    deadline = time.monotonic() + 30
    while True:
        if process.poll() is not None:
            raise RuntimeError(f"Varco exited ({process.returncode}) waiting for {what}")
        value = read()
        if value.startswith(("VARCO_ERROR", "Error loading page")):
            raise RuntimeError(value)
        if matches(value):
            return value
        if time.monotonic() >= deadline:
            raise RuntimeError(f"Timed out waiting for {what}, last value {value!r}")
        time.sleep(delay)


def _sample(process, case, start, inspect):
    def search():
        return _xdotool("search", "--all", "--onlyvisible", "--pid", str(process.pid),
                        "--name", "(^| - )Varco$")

    window = _wait(process, search, bool, "mapped window", delay=0.002)
    if case == "startup":
        return {"startup_ms": (time.monotonic() - start) * 1000}

    def title():
        return _xdotool("getwindowname", window).removesuffix(" - Varco")

    if case == "tabs":
        # Only the last CLI tab loads initially. Visit the others in order.
        for index in (10, *range(1, 10)):
            if index != 10:
                _xdotool("key", "--window", window, "ctrl+Tab")
            expected = f"VARCO_TAB_{index}"
            _wait(process, title, lambda value: value == expected, expected)
        time.sleep(1)  # let the final tab settle
        return _memory(pids(process.pid))

    if inspect:
        _wait(process, title, lambda value: value == "VARCO_READY", "warmup")
        inspect(process.pid)
        _xdotool("key", "--window", window, "Return")
    result = _wait(process, title, lambda value: value.startswith("VARCO_RESULT "), case)
    elapsed = float(result.removeprefix("VARCO_RESULT "))
    if not math.isfinite(elapsed) or elapsed <= 0:
        raise RuntimeError(f"Bad {case} result: {result}")
    if inspect:
        inspect(process.pid)
    return {f"{case}_ms": elapsed}


def measure(executable: Path, case: str, *, inspect=None) -> dict[str, float]:
    if case not in CASES:
        raise ValueError(f"Unknown case: {case}")
    args = [executable.resolve(strict=True)]
    if case == "tabs":
        page = (PAGES / "tab.html").resolve(strict=True).as_uri()
        args.extend(f"{page}#{index}" for index in range(1, 11))
    elif case != "startup":
        page = (PAGES / f"{case}.html").resolve(strict=True).as_uri()
        args.append(page + ("#profile" if inspect else ""))

    with tempfile.TemporaryDirectory() as folder, tempfile.TemporaryFile() as log:
        env = dict(os.environ, VARCO_PROFILE=folder, TMPDIR=folder, XDG_SESSION_TYPE="x11")
        env.pop("WAYLAND_DISPLAY", None)
        env.pop("WAYLAND_SOCKET", None)
        start = time.monotonic()
        process = subprocess.Popen(args, env=env, stdout=log, stderr=log, start_new_session=True)
        try:
            return _sample(process, case, start, inspect)
        except RuntimeError as error:
            log.seek(max(0, log.tell() - 1500))
            raise RuntimeError(f"{error}\n{log.read().decode(errors='replace')}") from error
        finally:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(process.pid, signal.SIGKILL)
            process.wait()
