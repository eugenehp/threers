#!/usr/bin/env python3
"""Run the CAD bindings of the wasm package in a real Chrome.

Builds the `studio-js` bindings for a page, serves them, and drives Chrome over
WebDriver: the page makes a part step by step, mates two, draws them, bends
and unfolds sheet metal, makes a mould, mills and paints, with the checks of
tests/wasm_studio/cad.cjs. Chrome and a matching chromedriver are fetched the
way scripts/wasm-browser-test.sh fetches them.

    python3 scripts/wasm-studio-browser-test.py [safari]

With `safari` it drives Safari through safaridriver instead, which has to be
allowed once (`safaridriver --enable`).

Builds into CARGO_TARGET_DIR, or target-wasm-studio; with STUDIO_BUILT set it
takes what scripts/wasm-studio-test.sh built there.
"""
import functools
import http.server
import json
import os
import pathlib
import socket
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target-wasm-studio"))
CACHE = pathlib.Path(os.environ.get("BROWSER_CACHE", pathlib.Path(tempfile.gettempdir()) / "threers-browsers"))

PAGE = """<!doctype html><title>studio</title>
<script src="./cad.js"></script>
<script type="module">
import init, * as t from "./pkg/threers.js";
try {
  await init();
  const started = performance.now();
  const checks = run(t);
  const part = t.Solid.cuboid([40, 30, 5]).subtract(t.Solid.cylinder([0, 0, -5], [0, 0, 1], 6, 10));
  window.studioResult = { checks, volume: part.volume(), ms: performance.now() - started,
                          agent: navigator.userAgent };
} catch (e) {
  window.studioResult = { error: String(e && e.stack || e) };
}
</script>"""


def run(*args, **kw):
    print("$", " ".join(map(str, args)), flush=True)
    return subprocess.run(args, check=True, **kw)


def build(out):
    if os.environ.get("STUDIO_BUILT"):
        # What scripts/wasm-studio-test.sh has just built.
        wasm = TARGET / "wasm32-unknown-unknown/release/threers.wasm"
        return pack(out, wasm)
    env = {**os.environ, "CARGO_TARGET_DIR": str(TARGET)}
    run("cargo", "build", "--release", "--target", "wasm32-unknown-unknown", "--lib",
        "--no-default-features", "--features", "studio-js", cwd=ROOT, env=env)
    pack(out, TARGET / "wasm32-unknown-unknown/release/threers.wasm")


def pack(out, wasm):
    run("wasm-bindgen", wasm, "--target", "web", "--out-dir", out / "pkg", "--no-typescript")
    (out / "index.html").write_text(PAGE)
    (out / "cad.js").write_text((ROOT / "tests/wasm_studio/cad.cjs").read_text())


def fetch_browsers():
    CACHE.mkdir(parents=True, exist_ok=True)

    def install(what):
        done = subprocess.run(["npx", "--yes", "@puppeteer/browsers", "install", f"{what}@stable",
                               "--path", str(CACHE)], check=True, capture_output=True, text=True)
        return done.stdout.strip().splitlines()[-1].split(" ", 1)[1]

    try:
        driver, chrome = install("chromedriver"), install("chrome")
    except subprocess.CalledProcessError:
        # No way out to fetch them: the newest pair that was fetched before.
        for found in sorted(CACHE.glob("chromedriver/*/*/chromedriver"), reverse=True):
            version = found.parent.parent.name
            inside = "Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"
            for chrome in [*CACHE.glob(f"chrome/{version}/*/{inside}"),
                           *CACHE.glob(f"chrome/{version}/*/chrome")]:
                return str(found), str(chrome)
        raise
    # A quarantined chromedriver is killed the moment it runs.
    subprocess.run(["xattr", "-dr", "com.apple.quarantine", str(CACHE)], check=False)
    return driver, chrome


class Quiet(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map,
                      ".wasm": "application/wasm", ".js": "text/javascript"}

    def log_message(self, *args):
        pass


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def call(base, method, path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(base + path, data=data, method=method,
                                     headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(request, timeout=120) as response:
            return json.load(response)["value"]
    except urllib.error.HTTPError as e:
        # The driver says why in the body.
        raise RuntimeError(f"{method} {path}: {e.read().decode(errors='replace')[:600]}") from e


def main():
    with tempfile.TemporaryDirectory() as tmp:
        out = pathlib.Path(tmp)
        build(out)
        safari = "safari" in sys.argv[1:]
        driver_bin, chrome = ("safaridriver", None) if safari else fetch_browsers()
        server = Server(("127.0.0.1", 0), functools.partial(Quiet, directory=str(out)))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        port = free_port()
        process = subprocess.Popen([driver_bin, *(["-p", str(port)] if safari else [f"--port={port}"])], stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL)
        base = f"http://127.0.0.1:{port}"
        try:
            for _ in range(100):
                try:
                    call(base, "GET", "/status")
                    break
                except OSError:
                    time.sleep(0.1)
            options = {"binary": chrome, "args": ["--headless=new", "--no-sandbox"]}
            capabilities = {"browserName": "chrome", "goog:chromeOptions": options}
            if safari:
                capabilities = {"browserName": "safari"}
            session = call(base, "POST", "/session", {"capabilities": {"alwaysMatch": capabilities}})
            session = session["sessionId"]
            try:
                url = f"http://127.0.0.1:{server.server_address[1]}/index.html"
                call(base, "POST", f"/session/{session}/url", {"url": url})
                result, deadline = None, time.time() + 300
                while result is None and time.time() < deadline:
                    time.sleep(0.5)
                    result = call(base, "POST", f"/session/{session}/execute/sync",
                                  {"script": "return window.studioResult || null", "args": []})
            finally:
                call(base, "DELETE", f"/session/{session}")
        finally:
            process.terminate()
    if result is None:
        sys.exit("the page did not finish")
    if "error" in result:
        sys.exit(f"the page failed: {result['error']}")
    want = 6000 - 3.141592653589793 * 36 * 5
    assert result["checks"] >= 38 and abs(result["volume"] - want) < 1, result
    print(f"wasm studio ok in a page: {result['checks']} checks of CAD in {result['ms']:.0f} ms")
    print(result["agent"])


if __name__ == "__main__":
    main()
