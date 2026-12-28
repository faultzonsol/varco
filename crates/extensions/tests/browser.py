"""Exercise the actual browser with a loopback server and temporary profiles."""

import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

# The server records what reached the wire. The page reports which scripts
# ran and whether the built-in user stylesheet hid only the ad slot.
PAGE = b"""<!doctype html>
<meta name=referrer content=no-referrer>
<ins class="adsbygoogle">Ad</ins><p>Article</p>
<script>window.loaded = []</script>
<script src="/normal.js"></script>
<script src="/adsbygoogle.js"></script>
<script src="/redirect"></script>
<script src="/local.js"></script>
<script>
const ad = getComputedStyle(document.querySelector("ins")).display;
const text = getComputedStyle(document.querySelector("p")).display;
fetch("/result/" + [ad, text, ...loaded].join(","));
</script>"""


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        self.server.visits.add(self.path)
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/prebid.js")
            self.end_headers()
            return
        if self.path == "/":
            content, body = "text/html", PAGE
        elif self.path.endswith(".js"):
            content, body = "application/javascript", f"loaded.push('{self.path[1:-3]}')".encode()
        else:
            if self.path.startswith("/result/"):
                self.server.result = self.path.removeprefix("/result/")
            content, body = "text/plain", b""
        self.send_response(200)
        self.send_header("Content-Type", content)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def check(browser, settings, expected, private=False):
    with tempfile.TemporaryDirectory() as folder, HTTPServer(("127.0.0.1", 0), Handler) as server:
        profile = Path(folder)
        local = profile / "extensions" / "test"
        local.mkdir(parents=True)
        (profile / "settings.json").write_text(json.dumps({"extensions": settings}))
        (local / "manifest.json").write_text(json.dumps({
            "name": "Test", "manifest_version": 1, "permissions": ["networkFilter"], "filters": "rules.txt"
        }))
        # Even with no Referer header the request origin is known. The
        # exception cancels one built-in block but leaves the redirect blocked.
        (local / "rules.txt").write_text("/local.js^$script,domain=127.0.0.1\n@@/adsbygoogle.js^$script\n")
        server.timeout = 0.2
        server.visits = set()
        server.result = None
        args = [browser] + (["--private"] if private else []) + [f"http://127.0.0.1:{server.server_port}/"]
        process = subprocess.Popen(args, env=dict(os.environ, VARCO_PROFILE=folder), start_new_session=True)
        try:
            until = time.monotonic() + 30
            while server.result is None and process.poll() is None and time.monotonic() < until:
                server.handle_request()
            scripts = {url for url in server.visits if url.endswith(".js")}
            wanted = {f"/{name}.js" for name in expected.split(",")[2:]}
            if server.result != expected or scripts != wanted or "/redirect" not in server.visits:
                raise AssertionError(f"{settings} expected {expected}, got {server.result}, requests {server.visits}")
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
            process.wait()


if __name__ == "__main__":
    check(sys.argv[1], {}, "none,block,normal,local")
    check(sys.argv[1], {"adblock": False}, "inline,block,normal,adsbygoogle,prebid,local")
    check(sys.argv[1], {"test": True}, "none,block,normal,adsbygoogle", private=True)
    print("AdBlock, disabling, redirects, local rules and exceptions passed.")
