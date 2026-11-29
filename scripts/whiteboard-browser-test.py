#!/usr/bin/env python3
"""The whiteboard's browser build in a real Chrome, at device scale 1 and 2.

Builds it with web/whiteboard/build.sh, serves web/, and drives the page over
WebDriver with real pointer and key events: draws, labels, picks a tool from
the toolbar, undoes, saves and exports (both caught as downloads), reloads to
check the autosave, and times a full-window render. Chrome and a matching
chromedriver are fetched the way scripts/wasm-browser-test.sh fetches them.

    python3 scripts/whiteboard-browser-test.py              # both scales
    python3 scripts/whiteboard-browser-test.py 2 --no-build

A frame over WHITEBOARD_FRAME_MS (default 100) fails the run: the board is
drawn on the CPU, so device scale 2 is four times the pixels of scale 1, and
this is where that cost shows. Under heavy load from other work, raise it
rather than trust the number.
"""
import base64
import functools
import http.server
import json
import os
import pathlib
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
CACHE = pathlib.Path(os.environ.get("BROWSER_CACHE", pathlib.Path(tempfile.gettempdir()) / "threers-browsers"))
PORT_DRIVER = 9518
FRAME_MS = float(os.environ.get("WHITEBOARD_FRAME_MS", "100"))
# WebDriver key codes.
CONTROL, ESCAPE = "", ""


def fetch_browsers():
    CACHE.mkdir(parents=True, exist_ok=True)

    def install(what):
        done = subprocess.run(["npx", "--yes", "@puppeteer/browsers", "install", f"{what}@stable",
                               "--path", str(CACHE)], check=True, capture_output=True, text=True)
        return done.stdout.strip().splitlines()[-1].split(" ", 1)[1]

    driver, chrome = install("chromedriver"), install("chrome")
    # A quarantined chromedriver is killed the moment it runs.
    subprocess.run(["xattr", "-dr", "com.apple.quarantine", str(CACHE)], check=False)
    return driver, chrome


class Quiet(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map,
                      ".wasm": "application/wasm", ".js": "text/javascript"}

    def log_message(self, *args):
        pass

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True


class Driver:
    def __init__(self, base):
        self.base, self.session = base, None

    def call(self, method, path, body=None):
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(self.base + path, data=data, method=method,
                                         headers={"Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=120) as response:
                return json.load(response)["value"]
        except urllib.error.HTTPError as error:
            raise AssertionError(f"{method} {path}: {error.read()[:400]!r}") from None

    def start(self, chrome, scale):
        options = {"binary": chrome, "args": [
            "--headless=new", "--no-sandbox", "--disable-dev-shm-usage",
            f"--force-device-scale-factor={scale}"]}
        value = self.call("POST", "/session", {"capabilities": {"alwaysMatch": {
            "browserName": "chrome", "goog:chromeOptions": options,
            "goog:loggingPrefs": {"browser": "ALL"}}}})
        self.session = value["sessionId"]
        # The window, not the viewport: this leaves a viewport of 1200×800.
        self.call("POST", f"/session/{self.session}/window/rect", {"width": 1200, "height": 1000})

    def go(self, url):
        self.call("POST", f"/session/{self.session}/url", {"url": url})

    def js(self, script):
        return self.call("POST", f"/session/{self.session}/execute/sync", {"script": script, "args": []})

    def actions(self, *sources):
        self.call("POST", f"/session/{self.session}/actions", {"actions": list(sources)})

    def mouse(self, *steps):
        self.actions({"type": "pointer", "id": "mouse", "parameters": {"pointerType": "mouse"},
                      "actions": list(steps)})

    def drag(self, start, end):
        steps = [{"type": "pointerMove", "x": start[0], "y": start[1], "duration": 0},
                 {"type": "pointerDown", "button": 0}]
        for i in range(1, 9):
            t = i / 8
            steps.append({"type": "pointerMove", "duration": 16,
                          "x": round(start[0] + (end[0] - start[0]) * t),
                          "y": round(start[1] + (end[1] - start[1]) * t)})
        self.mouse(*steps, {"type": "pointerUp", "button": 0})

    def click(self, x, y, times=1):
        steps = [{"type": "pointerMove", "x": x, "y": y, "duration": 0}]
        for _ in range(times):
            steps += [{"type": "pointerDown", "button": 0}, {"type": "pointerUp", "button": 0},
                      {"type": "pause", "duration": 50}]
        self.mouse(*steps)

    def type(self, *keys, held=None):
        steps = [{"type": "keyDown", "value": held}] if held else []
        for key in keys:
            steps += [{"type": "keyDown", "value": key}, {"type": "keyUp", "value": key}]
        if held:
            steps.append({"type": "keyUp", "value": held})
        self.actions({"type": "key", "id": "keyboard", "actions": steps})

    def console(self):
        return self.call("POST", f"/session/{self.session}/se/log", {"type": "browser"})

    def screenshot(self):
        return base64.b64decode(self.call("GET", f"/session/{self.session}/screenshot"))

    def stop(self):
        if self.session:
            self.call("DELETE", f"/session/{self.session}")


def elements(driver):
    """The board's live elements, as the fields of its file's lines."""
    text = driver.js("return window.board.board_text()")
    return [line.split("\t") for line in text.strip().split("\n")[1:]]


def newest(rows, kind):
    return [r for r in rows if r[1] == kind][-1]


def wait_for_board(driver):
    end = time.time() + 60
    while time.time() < end:
        if driver.js("return !!window.board"):
            # The first frame is queued on an animation frame after this.
            time.sleep(0.3)
            return
        time.sleep(0.1)
    raise AssertionError(f"the page never made a board: {driver.console()}")


def check(ok, what):
    if not ok:
        raise AssertionError(what)
    print("  ok:", what, flush=True)


def run(driver, url, scale):
    driver.go(url)
    driver.js("localStorage.clear()")
    driver.go(url)
    wait_for_board(driver)
    check(driver.js("return [innerWidth, innerHeight, devicePixelRatio]") == [1200, 800, scale],
          f"a 1200×800 viewport at device scale {scale}")
    check(driver.js("const c = document.getElementById('board'); return [c.width, c.height]")
          == [1200 * scale, 800 * scale], "the canvas is in device pixels")
    check(len(elements(driver)) == 14, "the demo board")
    # Downloads, caught at the link the page clicks.
    driver.js("""
        window.downloads = [];
        const make = URL.createObjectURL;
        URL.createObjectURL = (blob) => { window.lastBlob = blob.size; return make(blob); };
        HTMLAnchorElement.prototype.click = function () { downloads.push([this.download, lastBlob]); };
    """)

    # A rectangle from the R key and a drag, measured in points whatever the scale.
    driver.type("r")
    driver.drag((300, 480), (470, 600))
    rect = newest(elements(driver), "rectangle")
    check([float(v) for v in rect[4:6]] == [170.0, 120.0], f"a 170×120 rectangle (got {rect[4:6]})")

    # An arrow let go inside it attaches.
    driver.type("a")
    driver.drag((620, 640), (420, 540))
    arrow = newest(elements(driver), "arrow")
    check(arrow[14] == rect[0], "the arrow attaches to the rectangle")

    # Double-click its edge and type a label.
    driver.click(300, 540, times=2)
    driver.type(*"Web!")
    driver.type(ESCAPE)
    labels = [r for r in elements(driver) if r[1] == "text" and r[15] == rect[0]]
    check([r[18] for r in labels] == ["Web!"], "a double-click labels it")

    # The ellipse tool from the toolbar: nine 36-point buttons, 4 apart,
    # centred, 6 in from the bar's edge, the bar 12 from the top.
    bar = 9 * 36 + 8 * 4 + 12
    x = (1200 - bar) / 2 + 6 + 3 * 40 + 18
    before = len(elements(driver))
    driver.click(round(x), 36)
    driver.drag((700, 660), (820, 740))
    rows = elements(driver)
    check(len(rows) == before + 1 and rows[-1][1] == "ellipse", "the toolbar picks the ellipse tool")

    driver.type("z", held=CONTROL)
    check(len(elements(driver)) == before, "undo takes the ellipse back")

    stored = driver.js("return localStorage.getItem('threers-whiteboard')")
    check(stored == driver.js("return window.board.board_text()"), "the board is autosaved")

    driver.type("s", held=CONTROL)
    driver.type("e", held=CONTROL)
    time.sleep(0.3)
    downloads = driver.js("return window.downloads")
    check([d[0] for d in downloads] == ["whiteboard.board", "whiteboard.png"],
          f"save and export download (got {downloads})")
    check(downloads[1][1] > 10_000, f"the PNG has a picture in it ({downloads[1][1]} bytes)")

    # A full-window frame, the board's own canvases warm.
    ms = driver.js("""
        const t = performance.now();
        for (let i = 0; i < 20; i++) window.board.render(i * 0.01);
        return (performance.now() - t) / 20;
    """)
    print(f"  frame at scale {scale}: {ms:.1f} ms for {1200 * scale}×{800 * scale} device pixels")
    shot = pathlib.Path(tempfile.gettempdir()) / f"whiteboard-scale{scale}.png"
    shot.write_bytes(driver.screenshot())
    print("  screenshot:", shot)

    count = len(elements(driver))
    driver.go(url)
    wait_for_board(driver)
    check(len(elements(driver)) == count, "a reload brings the board back")

    errors = [e["message"] for e in driver.console() if e["level"] == "SEVERE"]
    check(not errors, f"no console errors {errors[:3]}")
    check(ms < FRAME_MS, f"a frame under {FRAME_MS:.0f} ms")


def main():
    args = sys.argv[1:]
    scales = [int(a) for a in args if a.isdigit()] or [1, 2]
    if "--no-build" not in args:
        subprocess.run([str(ROOT / "web/whiteboard/build.sh")], check=True, cwd=ROOT)
    driver_bin, chrome = fetch_browsers()
    server = Server(("127.0.0.1", 0), functools.partial(Quiet, directory=str(ROOT / "web")))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_address[1]}/whiteboard/"
    process = subprocess.Popen([driver_bin, f"--port={PORT_DRIVER}"], stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL)
    time.sleep(1.5)
    failed = []
    try:
        for scale in scales:
            print(f"== device scale {scale}", flush=True)
            driver = Driver(f"http://127.0.0.1:{PORT_DRIVER}")
            try:
                driver.start(chrome, scale)
                run(driver, url, scale)
            except Exception as error:
                print("  FAILED:", error, flush=True)
                failed.append(scale)
            finally:
                driver.stop()
    finally:
        process.terminate()
    if failed:
        sys.exit(f"failed at device scale {failed}")
    print("all passed")


if __name__ == "__main__":
    main()
