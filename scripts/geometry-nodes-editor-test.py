#!/usr/bin/env python3
"""The geometry nodes editor (web/geometry-nodes/editor.html) in a real
Chrome, driven over WebDriver with real pointer and key events.

Builds the wasm package into .scratch/gn-pkg (not web/pkg, which other work
shares) and serves the repository with /web/pkg/ answered from there. Then:
loads an example and checks it evaluated; adds a node from the palette (⇧A,
search, Enter); drags a wire from its output into another node's input and
checks the result changed; breaks a wrangle and checks the error names the
node and outlines it; reloads and checks the tree persisted. Fails on a
console error.

    python3 scripts/geometry-nodes-editor-test.py            # build, then test
    python3 scripts/geometry-nodes-editor-test.py --no-build
    CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" python3 scripts/geometry-nodes-editor-test.py
"""
import functools
import http.server
import importlib.util
import os
import pathlib
import subprocess
import sys
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
PKG = ROOT / ".scratch" / "gn-pkg"
TARGET = os.environ.get("CARGO_TARGET_DIR", str(ROOT / "target-geonodes"))
PORT_DRIVER = 9521

# The whiteboard test's WebDriver client and browser fetching.
_spec = importlib.util.spec_from_file_location("wb", ROOT / "scripts" / "whiteboard-browser-test.py")
wb = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(wb)


def build():
    env = {**os.environ, "CARGO_TARGET_DIR": TARGET}
    subprocess.run(["cargo", "build", "--target", "wasm32-unknown-unknown", "--lib", "--profile", "release-wasm"], check=True, cwd=ROOT, env=env)
    PKG.mkdir(parents=True, exist_ok=True)
    subprocess.run(["wasm-bindgen", f"{TARGET}/wasm32-unknown-unknown/release-wasm/threers.wasm", "--target", "web",
                    "--out-dir", str(PKG), "--no-typescript"], check=True, cwd=ROOT)


class Handler(wb.Quiet):
    def translate_path(self, path):
        clean = path.split("?", 1)[0]
        if clean.startswith("/web/pkg/"):
            return str(PKG / clean[len("/web/pkg/"):])
        return super().translate_path(path)


def check(ok, what):
    print(("  ok   " if ok else "  FAIL ") + what, flush=True)
    if not ok:
        raise AssertionError(what)


def state(d):
    return d.js("return window.__gnEditor || null")


def wait(d, cond, what, timeout=60):
    end = time.time() + timeout
    while time.time() < end:
        s = state(d)
        if s is not None and cond(s):
            return s
        time.sleep(0.25)
    raise AssertionError(f"timed out waiting for {what}: {state(d)} / status {d.js('return document.querySelector(\"#status\").textContent')}")


def center(d, selector):
    r = d.js(f"const e = document.querySelector({selector!r}); if (!e) return null; const r = e.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]")
    if r is None:
        raise AssertionError(f"no element {selector}")
    return [round(r[0]), round(r[1])]


def run(d, url):
    d.go(url)
    d.js("localStorage.clear()")
    d.go(url)
    s = wait(d, lambda s: s["triangles"] > 0 or s["error"], "the first evaluation")
    check(s["error"] is None and s["triangles"] > 0, f"the spiral example evaluates ({s['triangles']} triangles, error {s['error']})")

    # The Lumpy ball example, from the menu.
    d.js("const sel = document.querySelector('#examples'); sel.value = 'Lumpy ball'; sel.dispatchEvent(new Event('change'))")
    s = wait(d, lambda s: s["triangles"] == 5120 * 1 or s["error"], "the lumpy ball")
    check(s["triangles"] == 5120, f"an icosphere of 4 subdivisions is 5120 triangles ({s['triangles']})")

    # A node from the palette: ⇧A, type, Enter.
    before = d.js("return document.querySelectorAll('.node').length")
    d.click(*center(d, "#graph #hint"))
    d.type("A", held="")
    time.sleep(0.3)
    check(d.js("return getComputedStyle(document.querySelector('#palette')).display") == "flex", "⇧A opens the palette")
    d.type(*"MeshCube")
    d.type("")
    time.sleep(0.5)
    after = d.js("return document.querySelectorAll('.node').length")
    check(after == before + 1, f"Enter adds the node ({before} → {after})")
    new_id = d.js("return [...document.querySelectorAll('.node')].at(-1).dataset.id")
    # Move it clear of the others, by its header.
    head = center(d, f'.node[data-id="{new_id}"] header')
    d.drag(head, [head[0], head[1] + 260])
    time.sleep(0.3)

    # Wire its output into Set Position's Geometry: the ball becomes a cube.
    out_dot = center(d, f'.node[data-id="{new_id}"] .sock.out .dot')
    in_dot = center(d, '.node[data-id="lumpy"] .dot[data-in="Geometry"]')
    d.drag(out_dot, in_dot)
    s = wait(d, lambda s: s["triangles"] == 12 or s["error"], "the cube")
    check(s["triangles"] == 12, f"the dragged wire feeds the cube in (12 triangles, got {s['triangles']})")
    link = d.js("return JSON.parse(document.querySelector('#json').value).nodes.find(n => n.id === 'lumpy').inputs.Geometry")
    check(link == {"node": new_id}, f"the tree's JSON has the link ({link})")

    # A broken wrangle: the error names the node and outlines it.
    d.js("""const sel = document.querySelector('#examples'); sel.value = 'VEX spiral of blocks'; sel.dispatchEvent(new Event('change'))""")
    wait(d, lambda s: s["triangles"] > 0, "the spiral again")
    box = center(d, '.node[data-id="look"] textarea')
    d.click(*box)
    d.type("")  # End
    d.type(*"\n@x = nope(;")
    s = wait(d, lambda s: s["error"] is not None, "the error")
    check(s["error"].startswith("look (PointWrangle)") and "line" in s["error"], f"the error names the node and the line: {s['error'][:90]}")
    check(d.js("return document.querySelector('.node[data-id=\"look\"]').classList.contains('failed')"), "the failing node is outlined")

    # Reloaded, the edited tree is still there.
    d.go(url)
    s = wait(d, lambda s: s["error"] is not None or s["triangles"] > 0, "the reload")
    snippet = d.js("return document.querySelector('.node[data-id=\"look\"] textarea')?.value || ''")
    check("nope(" in snippet, "the tree persisted across a reload")

    errors = [e for e in d.console() if e.get("level") == "SEVERE" and "favicon" not in e.get("message", "")]
    check(not errors, f"no console errors ({errors[:2]})")


def main():
    if "--no-build" not in sys.argv:
        build()
    driver_bin, chrome = wb.fetch_browsers()
    # CHROME picks another build of the same major version — the fetched
    # Chrome for Testing has crashed every tab, about:blank too, on some
    # macOS releases where an installed Chrome runs.
    chrome = os.environ.get("CHROME", chrome)
    server = wb.Server(("127.0.0.1", 0), functools.partial(Handler, directory=str(ROOT)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_address[1]}/web/geometry-nodes/editor.html"
    process = subprocess.Popen([driver_bin, f"--port={PORT_DRIVER}"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1.5)
    d = wb.Driver(f"http://127.0.0.1:{PORT_DRIVER}")
    try:
        options = {"binary": chrome, "args": ["--headless=new", "--no-sandbox", "--enable-unsafe-webgpu", "--window-size=1400,900"]}
        value = d.call("POST", "/session", {"capabilities": {"alwaysMatch": {
            "browserName": "chrome", "goog:chromeOptions": options, "goog:loggingPrefs": {"browser": "ALL"}}}})
        d.session = value["sessionId"]
        run(d, url)
        print("all passed")
    finally:
        d.stop()
        process.terminate()


if __name__ == "__main__":
    main()
