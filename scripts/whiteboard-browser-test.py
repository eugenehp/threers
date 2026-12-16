#!/usr/bin/env python3
"""The whiteboard's browser build in a real Chrome, at device scale 1 and 2.

Builds it with web/whiteboard/build.sh, serves web/, and drives the page over
WebDriver with real pointer and key events: draws, labels, picks a tool from
the toolbar, undoes, saves and exports (both caught as downloads), reloads to
check the autosave, and times a full-window render. Chrome and a matching
chromedriver are fetched the way scripts/wasm-browser-test.sh fetches them.

    python3 scripts/whiteboard-browser-test.py              # both scales and a phone
    python3 scripts/whiteboard-browser-test.py 2 --no-build
    python3 scripts/whiteboard-browser-test.py phone        # only the phone

The phone is Chrome's emulation of a 390×844 screen at 3x with touch: the
compact layout driven with fingers (drawing, a two-finger pinch that calls
off the shape under way, a pan that glides, typing a label through the
page's text field), the menu's SVG export and the dark theme.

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
            "--headless=new", "--no-sandbox", "--disable-dev-shm-usage"]}
        if scale == "phone":
            options["mobileEmulation"] = {"deviceMetrics": {"width": 390, "height": 844, "pixelRatio": 3,
                                                            "touch": True, "mobile": True}}
        else:
            options["args"].append(f"--force-device-scale-factor={scale}")
        value = self.call("POST", "/session", {"capabilities": {"alwaysMatch": {
            "browserName": "chrome", "goog:chromeOptions": options,
            "goog:loggingPrefs": {"browser": "ALL"}}}})
        self.session = value["sessionId"]
        if scale != "phone":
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

    def fingers(self, *paths, step_ms=16):
        """Fingers down together, along their paths (lists of points) in
        step, and up together."""
        sources = []
        for n, path in enumerate(paths):
            steps = [{"type": "pointerMove", "x": path[0][0], "y": path[0][1], "duration": 0},
                     {"type": "pointerDown", "button": 0}]
            steps += [{"type": "pointerMove", "x": round(x), "y": round(y), "duration": step_ms}
                      for x, y in path[1:]]
            steps.append({"type": "pointerUp", "button": 0})
            sources.append({"type": "pointer", "id": f"finger{n}", "parameters": {"pointerType": "touch"},
                            "actions": steps})
        self.actions(*sources)

    def tap(self, x, y, times=1):
        steps = [{"type": "pointerMove", "x": round(x), "y": round(y), "duration": 0}]
        for _ in range(times):
            steps += [{"type": "pointerDown", "button": 0}, {"type": "pointerUp", "button": 0},
                      {"type": "pause", "duration": 60}]
        self.actions({"type": "pointer", "id": "finger0", "parameters": {"pointerType": "touch"},
                      "actions": steps})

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

    # Saved on the next animation frame.
    for _ in range(20):
        stored = driver.js("return localStorage.getItem('threers-whiteboard')")
        if stored == driver.js("return window.board.board_text()"):
            break
        time.sleep(0.05)
    check(stored == driver.js("return window.board.board_text()"), "the board is autosaved")

    driver.type("s", held=CONTROL)
    driver.type("e", held=CONTROL)
    time.sleep(0.3)
    downloads = driver.js("return window.downloads")
    check([d[0] for d in downloads] == ["whiteboard.board", "whiteboard.png"],
          f"save and export download (got {downloads})")
    check(downloads[1][1] > 10_000, f"the PNG has a picture in it ({downloads[1][1]} bytes)")

    # A full-window frame (everything drawn again), the board's own canvases warm.
    ms = driver.js("""
        const t = performance.now();
        // A resize first, or an unchanged board draws nothing.
        const c = document.getElementById('board');
        for (let i = 0; i < 20; i++) {
            window.board.resize(c.width, c.height, devicePixelRatio);
            window.board.render(i * 0.01);
        }
        return (performance.now() - t) / 20;
    """)
    print(f"  frame at scale {scale}: {ms:.1f} ms for {1200 * scale}×{800 * scale} device pixels")
    shot = pathlib.Path(tempfile.gettempdir()) / f"whiteboard-scale{scale}.png"
    shot.write_bytes(driver.screenshot())
    print("  screenshot:", shot)

    # A text set in serif: the page fetches the font and the board takes it
    # (from Google Fonts' repository: skipped without the network).
    driver.js("""
        const lines = window.board.board_text().split('\\n');
        const i = lines.findIndex((l) => l.split('\\t')[1] === 'text');
        const cols = lines[i].split('\\t');
        while (cols.length < 24) cols.push('-');
        cols[23] = 'serif';
        lines[i] = cols.join('\\t');
        window.board.load('fonts.board', new TextEncoder().encode(lines.join('\\n')));
        window.redraw && window.redraw();
    """)
    driver.mouse({"type": "pointerMove", "x": 600, "y": 400, "duration": 0})
    for _ in range(100):
        if not driver.js("return window.board.wanted_faces().length"):
            break
        time.sleep(0.1)
    if driver.js("return window.board.wanted_faces().length"):
        print("  skipped: the serif font (no network?)")
    else:
        check(True, "a serif label fetches its font and is set in it")
    # Katagami Mono, from Katagami's own repository (the smallest of five).
    driver.js("""
        const lines = window.board.board_text().split('\\n');
        const i = lines.findIndex((l) => l.split('\\t')[1] === 'text');
        const cols = lines[i].split('\\t');
        while (cols.length < 24) cols.push('-');
        cols[23] = 'katagami-mono';
        lines[i] = cols.join('\\t');
        window.board.load('katagami.board', new TextEncoder().encode(lines.join('\\n')));
    """)
    driver.mouse({"type": "pointerMove", "x": 610, "y": 410, "duration": 0})
    for _ in range(150):
        if not driver.js("return window.board.wanted_faces().length"):
            break
        time.sleep(0.1)
    if driver.js("return window.board.wanted_faces().length"):
        print("  skipped: Katagami Mono (no network?)")
    else:
        check(True, "a Katagami Mono label fetches its font from Katagami's repository")
    # Korean text: Katagami's CJK KR font fetched (6.5 MB) and fallen back to.
    driver.js("""
        const lines = window.board.board_text().split('\\n');
        const i = lines.findIndex((l) => l.split('\\t')[1] === 'text');
        const cols = lines[i].split('\\t');
        cols[18] = '한국어';
        lines[i] = cols.join('\\t');
        window.board.load('korean.board', new TextEncoder().encode(lines.join('\\n')));
    """)
    driver.mouse({"type": "pointerMove", "x": 620, "y": 420, "duration": 0})
    check(driver.js("return window.board.wanted_cjk().join()") in ("cjk-kr", ""), "Korean asks for the Korean font")
    for _ in range(300):
        if not driver.js("return window.board.wanted_cjk().length"):
            break
        time.sleep(0.1)
    if driver.js("return window.board.wanted_cjk().length"):
        print("  skipped: Katagami CJK KR (no network?)")
    else:
        check(True, "and fetches it from Katagami's repository")

    # A font uploaded (as its file picker would: a file on the input) is
    # taken for the texts to come, and kept in the browser.
    driver.js("""
        window.fontDone = false;
        fetch('../pkg-whiteboard/DejaVuSans.ttf').then((r) => r.arrayBuffer()).then((b) => {
            const input = document.getElementById('font');
            const dt = new DataTransfer();
            dt.items.add(new File([b], 'Upload Test.ttf', { type: 'font/ttf' }));
            input.files = dt.files;
            input.dispatchEvent(new Event('change'));
            setTimeout(() => { window.fontDone = true; }, 500);
        });
    """)
    for _ in range(50):
        if driver.js("return window.fontDone"):
            break
        time.sleep(0.1)
    # A text typed now is in it.
    driver.type("t")
    driver.click(900, 700)
    driver.type(*"Upload")
    driver.type(ESCAPE)
    typed = [r for r in elements(driver) if r[1] == "text" and r[18] == "Upload"]
    check(typed and "font:Upload Test" in typed[0][23], f"an uploaded font sets new text (got {typed[:1]})")

    # A picture dropped on the board (a drop event with a file, as from the
    # desktop): it goes on there.
    pictures = lambda: [r for r in elements(driver) if r[1] == "image"]
    before = len(pictures())
    driver.js("""
        const c = document.createElement('canvas');
        c.width = 64; c.height = 32;
        const g = c.getContext('2d');
        g.fillStyle = '#e03131'; g.fillRect(0, 0, 64, 32);
        c.toBlob((blob) => {
            const dt = new DataTransfer();
            dt.items.add(new File([blob], 'dropped.png', { type: 'image/png' }));
            document.getElementById('board').dispatchEvent(
                new DragEvent('drop', { dataTransfer: dt, clientX: 300, clientY: 650, bubbles: true, cancelable: true }));
        }, 'image/png');
    """)
    for _ in range(30):
        if len(pictures()) > before:
            break
        time.sleep(0.1)
    dropped = pictures()
    # (at its size in pixels on the screen: 64 of them are 32 points at 2x)
    check(len(dropped) == before + 1 and abs(float(dropped[-1][4]) - 64 / scale) < 0.01,
          f"a dropped picture goes on the board ({len(dropped) - before}, {dropped[-1][4] if dropped else '-'} wide)")

    count = len(elements(driver))
    # (saved on the next animation frame: a reload sooner would beat it)
    for _ in range(40):
        if driver.js("return localStorage.getItem('threers-whiteboard') === window.board.board_text()"):
            break
        time.sleep(0.05)
    driver.go(url)
    wait_for_board(driver)
    check(len(elements(driver)) == count, "a reload brings the board back")
    time.sleep(0.5)
    check(not driver.js("return window.board.wanted_faces().includes('font:Upload Test')"),
          "and the uploaded font, kept in the browser")

    errors = [e["message"] for e in driver.console() if e["level"] == "SEVERE"]
    check(not errors, f"no console errors {errors[:3]}")
    check(ms < FRAME_MS, f"a frame under {FRAME_MS:.0f} ms")


def line(a, b, n=8):
    return [(a[0] + (b[0] - a[0]) * i / n, a[1] + (b[1] - a[1]) * i / n) for i in range(n + 1)]


def settled(driver):
    """The view once a gesture's transform (and any glide) is over."""
    end = time.time() + 10
    while driver.js("return document.getElementById('paper').style.transform") and time.time() < end:
        time.sleep(0.05)
    return driver.js("return window.board.view()")


def run_phone(driver, url):
    driver.go(url)
    driver.js("localStorage.clear()")
    driver.go(url)
    wait_for_board(driver)
    check(driver.js("return [innerWidth, innerHeight, devicePixelRatio, navigator.maxTouchPoints > 0]")
          == [390, 844, 3, True], "a 390×844 touch screen at 3x")
    check(len(elements(driver)) == 14, "the demo board")
    zoom = driver.js("return window.board.view()[2]")
    check(zoom < 1, f"zoomed out to fit the phone ({zoom:.2f})")
    driver.js("""
        window.downloads = [];
        const make = URL.createObjectURL;
        URL.createObjectURL = (blob) => { window.lastBlob = blob; return make(blob); };
        HTMLAnchorElement.prototype.click = function () { downloads.push([this.download, lastBlob.size]); };
        window.lastSvg = () => lastBlob.text();
    """)

    # The compact layout's tools: nine buttons across the bottom, 8 in from
    # the edges, 4 apart, in a bar with 6 of padding.
    button = (390 - 16 - 12 - 32) / 9
    bar_y = 844 - 8 - (button + 12)
    tool = lambda i: (8 + 6 + i * (button + 4) + button / 2, bar_y + 6 + button / 2)

    # A finger draws a rectangle.
    driver.tap(*tool(1))
    before = len(elements(driver))
    driver.fingers(line((60, 300), (200, 400)))
    rows = elements(driver)
    rect = newest(rows, "rectangle")
    check(len(rows) == before + 1 and abs(float(rect[4]) / float(rect[5]) - 1.4) < 0.02,
          f"a finger draws a 140×100 rectangle (got {rect[4:6]})")

    # Two fingers pinch: the rectangle the first began is called off.
    driver.tap(*tool(1))
    before = before_pinch_count = len(elements(driver))
    view = driver.js("return window.board.view()")
    driver.fingers(line((150, 420), (110, 420)), line((240, 420), (280, 420)))
    after = settled(driver)
    check(len(elements(driver)) == before, "a pinch draws nothing")
    check(after[2] > view[2] * 1.5, f"a pinch zooms in ({view[2]:.2f} → {after[2]:.2f})")

    # Two fingers swept and let go: the board pans, and glides on after.
    driver.fingers(line((150, 500), (150, 300), 6), line((240, 500), (240, 300), 6), step_ms=10)
    moving = driver.js("return document.getElementById('paper').style.transform")
    check(moving.startswith("translate"), f"the board moves by a transform mid-gesture ({moving!r})")
    glided = settled(driver)
    # 200 points under the fingers, then at most a hard flick's 8 points a
    # millisecond slowing as iOS does: about 4,000 more at the outside.
    reach = (glided[1] - after[1]) * glided[2]
    check(200 < reach < 4400, f"two fingers pan the board, and it glides on, not away ({reach:.0f} points)")
    check(abs(glided[2] - after[2]) < 1e-3, "without zooming")

    # One finger with the hand tool pans the same way: by a transform, the
    # board drawn again only when it is over.
    driver.tap(*tool(8))
    driver.js("""
        window.renders = 0;
        const render = window.board.render.bind(window.board);
        window.board.render = (t) => { renders++; return render(t); };
    """)
    before = settled(driver)
    driver.fingers(line((200, 300), (200, 450), 10), step_ms=20)
    panned = settled(driver)
    renders = driver.js("return window.renders")
    reach = (before[1] - panned[1]) * panned[2]
    check(150 <= reach < 4400, f"one finger pans the board with the hand tool ({reach:.0f} points)")
    check(renders <= 2, f"drawn once at the end, not on every move ({renders} renders)")
    check(len(elements(driver)) == before_pinch_count, "and draws nothing")

    # A shape dragged by a finger is lifted onto a layer of its own and
    # moved by a transform; only the arrow it pulls is drawn as it goes, and
    # when it is let go the board comes out as a full drawing would.
    driver.go(url)
    wait_for_board(driver)
    driver.tap(*tool(0))
    v = settled(driver)
    rows = elements(driver)
    idea = [r for r in rows if r[1] == "rectangle"][0]
    check(any(r[1] == "arrow" and idea[0] in (r[13], r[14]) for r in rows), "the box dragged has an arrow on it")
    inside = ((float(idea[2]) - v[0]) * v[2] + 3, (float(idea[3]) + float(idea[5]) / 2 - v[1]) * v[2])
    driver.js("""
        window.calls = { render: 0, render_live: 0, lift: 0, drop_layer: 0 };
        window.ms = { render: 0, render_live: 0, lift: 0, drop_layer: 0 };
        for (const name of Object.keys(calls)) {
            const f = window.board[name].bind(window.board);
            window.board[name] = (...a) => { const t = performance.now(); const r = f(...a);
                                             calls[name]++; ms[name] += performance.now() - t; return r; };
        }
    """)
    driver.fingers(line(inside, (inside[0] + 60, inside[1] + 40), 12), step_ms=16)
    moved = [r for r in elements(driver) if r[0] == idea[0]][0]
    check(float(moved[2]) > float(idea[2]), "a finger drags a shape")
    calls, ms = driver.js("return [window.calls, window.ms]")
    print(f"  dragging: lift {ms['lift']:.1f} ms, {calls['render_live']} live frames at "
          f"{ms['render_live'] / max(calls['render_live'], 1):.1f} ms, drop {ms['drop_layer']:.1f} ms")
    check(calls["lift"] == 1 and calls["drop_layer"] == 1, f"lifted once and put down once ({calls})")
    check(calls["render"] <= 2, f"the board is not drawn as it moves ({calls['render']} full renders)")
    check(driver.js("return getComputedStyle(document.getElementById('lift')).display") == "none",
          "the layer is put away")
    same = driver.js("""
        const c = document.getElementById('paper'), g = c.getContext('2d');
        const after = g.getImageData(0, 0, c.width, c.height).data;
        window.board.resize(c.width, c.height, devicePixelRatio);
        window.board.render(0);
        const fresh = g.getImageData(0, 0, c.width, c.height).data;
        let off = 0;
        for (let i = 0; i < after.length; i += 4)
            if (Math.abs(after[i] - fresh[i]) + Math.abs(after[i + 1] - fresh[i + 1]) + Math.abs(after[i + 2] - fresh[i + 2]) > 6) off++;
        const live = document.getElementById('live');
        const ink = live.getContext('2d').getImageData(0, 0, live.width, live.height).data.some((v, i) => i % 4 == 3 && v);
        return [off, ink];
    """)
    check(same[0] < 50, f"put down, the board is as a full drawing ({same[0]} pixels differ)")
    check(not same[1], "and the arrows' layer is empty again")

    # Back to the whole board, and label the new rectangle by a double tap.
    driver.go(url)
    wait_for_board(driver)
    driver.js("""
        window.downloads = [];
        const make = URL.createObjectURL;
        URL.createObjectURL = (blob) => { window.lastBlob = blob; return make(blob); };
        HTMLAnchorElement.prototype.click = function () { downloads.push([this.download, lastBlob.size]); };
        window.lastSvg = () => lastBlob.text();
    """)
    v = driver.js("return window.board.view()")
    rect = newest(elements(driver), "rectangle")
    edge = ((float(rect[2]) - v[0]) * v[2], (float(rect[3]) + float(rect[5]) / 2 - v[1]) * v[2])
    driver.tap(*edge, times=2)
    check(driver.js("return document.activeElement.id") == "editor", "a double tap opens the keyboard's field")
    # What iOS does a moment after a tap: a mouse-down whose default moves
    # the focus to the board. The typing goes on, the field keeps the focus.
    driver.js("""
        const c = document.getElementById('board');
        window.strayKept = !c.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true }));
        // and the focus moved anyway, as by some other default
        c.focus();
    """)
    time.sleep(0.1)
    check(driver.js("return window.strayKept"), "a mouse-down on the board does nothing by default")
    check(driver.js("return [document.activeElement.id, window.board.editing_text() !== undefined]")
          == ["editor", True], "focus taken to the board comes back, and the typing goes on")
    driver.type(*"Hi!")
    # Two taps on the word select it, through the text field lying over it:
    # the board's selection and the field's are the same.
    v = driver.js("return window.board.view()")
    centre = ((float(rect[2]) + float(rect[4]) / 2 - v[0]) * v[2], (float(rect[3]) + float(rect[5]) / 2 - v[1]) * v[2])
    check(driver.js(f"return document.elementFromPoint({centre[0]}, {centre[1]}).id") == "editor",
          "the text field lies over the text")
    driver.tap(*centre, times=2)
    sel = driver.js("""
        const e = document.getElementById('editor'), b = window.board;
        return [b.editing_anchor(), b.editing_caret(), e.selectionStart, e.selectionEnd, document.activeElement.id];
    """)
    check(sel[0] != sel[1] and sorted(sel[:2]) == sel[2:4] and sel[4] == "editor",
          f"a double tap selects, the field's selection the same, the keyboard kept ({sel})")
    driver.type(*"Yo")
    labels = [r for r in elements(driver) if r[1] == "text" and r[15] == rect[0]]
    check(labels and labels[0][18] in ("Yo!", "Yo"), f"typing replaces the selection (got {[r[18] for r in labels]})")
    driver.tap(195, 120)
    labels = [r for r in elements(driver) if r[1] == "text" and r[15] == rect[0]]
    check([r[18] for r in labels] == ["Yo!"], f"typed into the label (got {[r[18] for r in labels]})")
    check(driver.js("return document.activeElement.id") != "editor", "a tap elsewhere puts the keyboard away")

    # The menu, top-left: its rows 44 high under the button, then the theme.
    driver.tap(8 + 6 + button / 2, 8 + 6 + button / 2)
    menu_top = 8 + button + 12 + 6 + 6
    driver.tap(60, menu_top + 9 * 44 + 22)
    time.sleep(0.3)
    downloads = driver.js("return window.downloads")
    check([d[0] for d in downloads] == ["whiteboard.svg"], f"the menu exports SVG (got {downloads})")
    svg = driver.js("return window.lastSvg()")
    check(svg.startswith("<svg") and 'id="threers-board"' in svg, "an SVG with the board in it")

    driver.tap(8 + 6 + button / 2, 8 + 6 + button / 2)
    seg_w = (200 - 12 - 8) / 3
    # (twelve rows: Layers, Select all, Copy, Cut, Paste, Open…, Insert
    # image…, Save, the three exports, Upload font…)
    theme_y = menu_top + 12 * 44 + 26 + 44 * 0.9 / 2
    driver.tap(8 + 6 + 2 * (seg_w + 4) + seg_w / 2, theme_y)
    time.sleep(0.2)
    check(driver.js("return window.board.theme()") == "dark", "the dark theme from the menu")
    check(driver.js("return [localStorage.getItem('threers-whiteboard-theme'), getComputedStyle(document.body).backgroundColor]")
          == ["dark", "rgb(18, 18, 20)"], "kept, and the page goes dark behind the board")
    shot = pathlib.Path(tempfile.gettempdir()) / "whiteboard-phone.png"
    shot.write_bytes(driver.screenshot())
    print("  screenshot:", shot)
    driver.go(url)
    wait_for_board(driver)
    check(driver.js("return window.board.theme()") == "dark", "and still dark after a reload")
    errors = [e["message"] for e in driver.console() if e["level"] == "SEVERE"]
    check(not errors, f"no console errors {errors[:3]}")


def main():
    args = sys.argv[1:]
    scales = [int(a) for a in args if a.isdigit()] + (["phone"] if "phone" in args else [])
    scales = scales or [1, 2, "phone"]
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
            print(f"== {'a phone' if scale == 'phone' else f'device scale {scale}'}", flush=True)
            driver = Driver(f"http://127.0.0.1:{PORT_DRIVER}")
            try:
                driver.start(chrome, scale)
                if scale == "phone":
                    run_phone(driver, url)
                else:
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
