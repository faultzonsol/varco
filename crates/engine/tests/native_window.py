"""Follow both local links and use browser history inside a dedicated Xvfb display."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def xdo(*args):
    return subprocess.check_output(["xdotool", *args], text=True, timeout=10).strip()


def check(browser, interactive):
    def wait_for(title):
        end = time.monotonic() + 20
        while browser.poll() is None and time.monotonic() < end:
            try:
                window = xdo("search", "--onlyvisible", "--all", "--pid", str(browser.pid),
                             "--name", f"^{title} - Varco$")
                if window:
                    return window
            except subprocess.CalledProcessError:
                pass
            time.sleep(0.1)
        raise AssertionError(f"Missing browser window: {title}")

    if interactive:
        window = wait_for("Interactive demo")
        xdo("windowmove", window, "0", "0", "windowsize", window, "1000", "700", "windowfocus", window)
        for title in ("1 click", "2 clicks"):
            time.sleep(0.5)
            xdo("mousemove", "--window", window, "172", "220", "click", "1")
            wait_for(title)
        print("The embedded script updated the live browser after two clicks")
        return

    window = wait_for("Varco Engine")
    xdo("windowmove", window, "0", "0", "windowsize", window, "1000", "700", "windowfocus", window)

    def follow_link(title):
        # Both demos put a link at the same spot. Give the new frame time to
        # reach the display after the title event and any pending resize.
        time.sleep(0.5)
        xdo("mousemove", "--window", window, "172", "262", "click", "1")
        wait_for(title)

    follow_link("Inside the page")
    xdo("key", "alt+Left")
    wait_for("Varco Engine")
    xdo("key", "alt+Right")
    wait_for("Inside the page")
    follow_link("Varco Engine")
    print("Both native links and Back/Forward passed in the browser")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as profile:
        env = dict(os.environ, VARCO_PROFILE=profile, XDG_SESSION_TYPE="x11", LIBGL_ALWAYS_SOFTWARE="1")
        env.pop("WAYLAND_DISPLAY", None)
        env.pop("WAYLAND_SOCKET", None)
        interactive = sys.argv[2:] == ["--interactive"]
        args = [Path(sys.argv[1]).resolve()]
        if interactive:
            args.append("about:interactive")
        with subprocess.Popen(args, env=env) as browser:
            try:
                check(browser, interactive)
            finally:
                browser.terminate()
