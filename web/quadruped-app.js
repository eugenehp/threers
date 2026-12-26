// The page's script, run by web/demo-host.js in a worker where the browser
// can draw in one (with `window` and `document` standing in for the page's),
// and on the page otherwise.
import init, { start } from "./pkg-quadruped/threers_quadruped.js";

// The module's work, as an exported promise rather than top-level await
// (which Safari 14 cannot parse); web/demo-host.js waits on `ready`.
export const ready = (async () => {
  const $ = (id) => document.getElementById(id);
  const msg = $("msg");
  const canvas = $("c");
  function fail(html) { msg.classList.remove("hidden"); msg.innerHTML = html; }

  async function fetchBytes(url) {
    const r = await fetch(url);
    if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
    return new Uint8Array(await r.arrayBuffer());
  }
  async function fetchText(url) {
    const r = await fetch(url).catch(() => null);
    return r && r.ok ? r.text() : undefined;
  }

  if (!navigator.gpu) {
    fail(`This page needs <b>WebGPU</b>.<br><br>
          Safari 18+ (macOS 15+), Chrome 113+, or Edge 113+.<br>
          In Safari, WebGPU may need enabling under
          <code>Develop &rsaquo; Feature Flags &rsaquo; WebGPU</code>.`);
  } else {
    function resize() {
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      canvas.width = Math.max(1, Math.floor(innerWidth * dpr));
      canvas.height = Math.max(1, Math.floor(innerHeight * dpr));
    }
    resize();
    addEventListener("resize", resize);

    let robot;
    try {
      // The model (6.5 MB) and the wasm download together.
      const [glb, meta, tree] = await Promise.all([
        fetchBytes("./quadruped/quadruped-display.glb"),
        fetchText("./quadruped/quadruped-display.json"),
        fetchText("./quadruped/quadruped-hierarchy.json"),
        init().then((x) => { console.log("TIMING init done", performance.now()|0); return x; }),
      ]);
      console.log("TIMING all fetched", performance.now()|0);
      msg.textContent = "building the parts…";
      // Let the message paint before the parse holds the thread.
      await new Promise((r) => requestAnimationFrame(() => setTimeout(r, 0)));
      robot = await start(canvas, glb, meta, tree);
      console.log("TIMING start resolved", performance.now()|0);
    } catch (e) {
      fail(`Failed to start:<br><br><code>${String(e)}</code>`);
      throw e;
    }
    msg.classList.add("hidden");
    $("stats").textContent = robot.summary().join("\n").replace(/^quadruped: /, "");
    $("ui").hidden = false;

    let simulating = false;
    const simulate = (on) => {
      if (on && !robot.canSimulate()) return;
      simulating = robot.setSimulating(on);
      $("simpanel").hidden = !simulating;
      $("explodepanel").hidden = simulating;
      $("walk").setAttribute("aria-pressed", String(simulating));
      $("level").textContent = "assembled";
      for (const b of $("modes").children) b.setAttribute("aria-pressed", String((b.dataset.sim === "1") === simulating));
    };
    if (!robot.canSimulate()) $("modes").children[1].disabled = true;
    const walk = () => { if (simulating) $("walk").setAttribute("aria-pressed", String(robot.toggleWalk())); };
    const reset = () => { if (simulating) robot.reset(); };
    setInterval(() => { if (simulating) $("simtime").textContent = robot.simTime().toFixed(1) + " s simulated"; }, 200);
    const explode = () => {
      if (simulating) simulate(false);
      $("level").textContent = robot.explode();
    };
    const modes = ["material", "part", "group"];
    let mode = 0;
    const colour = (i) => {
      mode = i;
      robot.setColouring(modes[i]);
      for (const b of $("colours").children) b.setAttribute("aria-pressed", String(b.dataset.mode === modes[i]));
    };
    const spin = () => { $("spin").setAttribute("aria-pressed", String(robot.toggleSpin())); };
    // A drag stops the turntable on the Rust side; keep the button honest.
    canvas.addEventListener("mousedown", () => $("spin").setAttribute("aria-pressed", "false"));

    $("explode").onclick = explode;
    $("walk").onclick = walk;
    $("reset").onclick = reset;
    for (const b of $("modes").children) b.onclick = () => simulate(b.dataset.sim === "1");
    const steer = { ArrowLeft: -1, ArrowRight: 1 };
    addEventListener("keyup", (e) => { if (e.key in steer) robot.setTurn(0); });
    $("spin").onclick = spin;
    for (const b of $("colours").children) b.onclick = () => colour(modes.indexOf(b.dataset.mode));
    addEventListener("keydown", (e) => {
      if (e.target.closest("button") && e.key === " ") return;
      if (e.key in steer) { robot.setTurn(steer[e.key]); e.preventDefault(); return; }
      if (e.repeat) return;
      if (e.key === "e" || e.key === "E") explode();
      else if (e.key === "s" || e.key === "S") simulate(!simulating);
      else if (e.key === "w" || e.key === "W") walk();
      else if (e.key === "r" || e.key === "R") reset();
      else if (e.key === "c" || e.key === "C") colour((mode + 1) % modes.length);
      else if (e.key === " ") { spin(); e.preventDefault(); }
    });
  }
})();
