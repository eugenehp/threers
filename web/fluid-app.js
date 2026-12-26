// The page's script, run by web/demo-host.js in a worker where the browser
// can draw in one (with `window` and `document` standing in for the page's),
// and on the page otherwise.
// The fluid lives in the main threers package, behind the `fluid` Cargo
// feature: FLUID=1 web/build.sh
import init, { fluidStart, Fluid } from "./pkg/threers.js";

// The module's work, as an exported promise rather than top-level await
// (which Safari 14 cannot parse); web/demo-host.js waits on `ready`.
export const ready = (async () => {
  const msg = document.getElementById("msg");
  const canvas = document.getElementById("c");
  const $ = (id) => document.getElementById(id);
  const fail = (html) => { msg.classList.remove("hidden"); msg.innerHTML = html; };

  // Anything that throws after the start-up guard below used to leave a black
  // page and no message: `#msg` is hidden as soon as the fluid is running, and
  // the panel is only shown at the very end, so a failure in between showed
  // nothing at all. These catch the whole file, module evaluation included.
  const report = (what) =>
    fail(`Something went wrong after start-up:<br><br><code>${String(what)}</code><br><br>
          Load with <code>?log=info</code> for what wgpu has to say about it.`);
  addEventListener("error", (e) => {
    // Safari raises a contentless `error` event — no `error` object, no
    // filename, the message sanitised to "Script error." — on a page that then
    // runs perfectly well. There is nothing in it to act on and nothing to
    // show, so it goes to the console and not over the picture.
    const detail = (e.error && (e.error.stack || e.error.message)) || e.filename;
    if (!detail) {
      console.warn("ignoring a contentless error event:", e.message);
      return;
    }
    report(detail);
  });
  addEventListener("unhandledrejection", (e) => report(e.reason));

  // Sliders are read straight off the DOM by id, which is the Rust field name —
  // so adding a knob here is one <input> and nothing else.
  const SLIDERS = ["pressure_iterations", "multigrid_cycles", "multigrid_cycles3",
                   "speed", "splat_force", "curl", "density_dissipation",
                   "velocity_dissipation", "pressure", "splat_radius", "gradient_scale",
                   "bloom_intensity", "bloom_threshold", "sunrays_weight", "lic_speed",
                   "vorticity_scale",
                   "resolution", "dye_resolution",
                   "buoyancy", "buoyancy_x", "buoyancy_y", "buoyancy_z",
                   "march_steps", "accumulate", "reject", "absorption", "emission",
                   "exposure"];
  const TOGGLES = ["shading", "colorful", "bloom", "sunrays", "lic", "lic_motion", "multigrid", "maccormack",
                   "empty_space_skip", "cache_bindings", "compact_dye", "multigrid3",
                   "show_fps", "push"];

  // `multigrid` and `cycles` exist in both modes with different defaults, so
  // the volume's carry a suffix in the DOM. The simulation only ever knows the
  // bare name.
  const knob = (id) => id.replace(/3$/, "");

  // The defaults are the original's, and are stated once here so the panel opens
  // showing what the simulation is actually running.
  const DEFAULTS = {
    speed: 1, pressure_iterations: 20, multigrid: false, multigrid_cycles: 1, maccormack: false, curl: 30, density_dissipation: 1, velocity_dissipation: 0.2,
    pressure: 0.8, splat_radius: 0.25, gradient_scale: 1,
    bloom_intensity: 0.8, bloom_threshold: 0.6, sunrays_weight: 1,
    shading: true, colorful: true, bloom: true, sunrays: true,
    lic: false, lic_motion: true, lic_speed: 80, vorticity_scale: 40,
    maccormack: false, show_fps: true,
  };

  // The volume's own defaults, which differ wherever the dimension changes what
  // a sensible value is: a 3D splat is larger relative to its grid, and the
  // vorticity that reads as smoke is lower than the one that reads as ink.
  const DEFAULTS_3D = {
    speed: 1, curl: 26, density_dissipation: 0.2, velocity_dissipation: 0.2,
    pressure: 0.8, pressure_iterations: 20, splat_radius: 0.6, gradient_scale: 1,
    resolution: 40, dye_resolution: 80, splat_force: 6,
    buoyancy: 46, buoyancy_x: 0, buoyancy_y: 1, buoyancy_z: 0,
    march_steps: 64, accumulate: 1, reject: 0.5, absorption: 34, emission: 1.3,
    exposure: 1, push: false,
    // The optimisations, as `FluidConfig3d` has them.
    empty_space_skip: true, cache_bindings: true, compact_dye: false, show_fps: true,
    multigrid3: true, multigrid_cycles3: 1,
  };

  const params = new URLSearchParams(location.search);

  // A phone is narrow, has no hover and no keyboard. All three change the
  // shell rather than the simulation, so they are decided once here.
  const narrow = matchMedia("(max-width: 720px)").matches;
  const touch = matchMedia("(hover: none)").matches;
  const toggle = $("panel-toggle");

  // `high` on a phone is a ray march over two million device pixels. The
  // level is still a dropdown away, and `?quality=` still wins.
  const quality = params.get("quality") ?? (narrow ? "medium" : "high");

  const showPanel = (show) => {
    $("ui").hidden = !show;
    toggle.setAttribute("aria-expanded", String(show));
    toggle.textContent = show ? "×" : "≡";
  };
  toggle.onclick = () => showPanel($("ui").hidden);

  let fluid;
  try {
    await init();
    fluid = await fluidStart(canvas, quality);
    if ((params.get("mode") ?? "2d") === "3d") {
      fluid.setMode("3d");
      $("mode").value = "3d";
    }
  } catch (e) {
    fail(`Could not start the fluid:<br><br><code>${String(e)}</code><br><br>
          This page needs <b>WebGPU</b> — Safari 18+, Chrome 113+ — or a build with
          <code>WEBGL=1</code> for the WebGL2 fallback.`);
    throw e;
  }
  msg.classList.add("hidden");

  const levels = Fluid.qualityNames();
  $("quality").replaceChildren(...levels.map((name) => {
    const o = document.createElement("option");
    o.value = o.textContent = name;
    o.selected = name === quality;
    return o;
  }));

  const fmt = (el) => (+el.value).toFixed(el.step.includes(".") ? 2 : 0);
  for (const id of SLIDERS) {
    const el = $(id);
    el.value = id in DEFAULTS ? DEFAULTS[id] : DEFAULTS_3D[id];
    const out = el.nextElementSibling;
    out.textContent = fmt(el);
    el.oninput = () => { out.textContent = fmt(el); fluid.set(knob(id), +el.value); };
  }
  for (const id of TOGGLES) {
    const el = $(id);
    el.checked = DEFAULTS[id];
    el.onchange = () => fluid.set(knob(id), el.checked ? 1 : 0);
  }
  // The colour key of the speed and vorticity views, in the solver's units:
  // speed in grid cells a second (the scale is the middle of the bar), spin in
  // grid cells a second per cell (the scale is either end).
  function legend() {
    const VIRIDIS = "#440154, #3b528b, #21918c, #5ec962, #fde725";
    const view = +$("view").value;
    const el = $("legend");
    el.hidden = view === 0;
    if (view === 0) return;
    const [bar, ticks, name] = el.children;
    const t = ticks.children;
    if (view === 1) {
      const mid = +$("lic_speed").value;
      bar.style.background = `linear-gradient(to right, ${VIRIDIS})`;
      t[0].textContent = "0"; t[1].textContent = `${mid}`; t[2].textContent = "faster";
      name.textContent = "speed, grid cells / s";
    } else {
      const s = +$("vorticity_scale").value;
      bar.style.background = "linear-gradient(to right, #2680ff, #050508, #ff731a)";
      t[0].textContent = `−${s}`; t[1].textContent = "0"; t[2].textContent = `+${s}`;
      name.textContent = "vorticity: clockwise · anticlockwise";
    }
  }
  $("view").onchange = () => { fluid.set("view", +$("view").value); legend(); };
  $("lic_speed").addEventListener("input", legend);
  $("vorticity_scale").addEventListener("input", legend);


  $("quality").onchange = (e) => { fluid.quality(e.target.value); syncPanel(); stats(); };

  // A quality level moves the knobs it owns. Read them back off the simulation
  // rather than from a table here, so the panel shows what is running — which
  // after the device's texture limit has had its say is not always what was
  // asked for.
  function syncPanel() {
    const i = JSON.parse(fluid.info());
    const show = (id, value) => {
      const el = $(id);
      if (!el || value === undefined) return;
      el.value = value;
      el.nextElementSibling.textContent = fmt(el);
    };
    show("pressure_iterations", i.sweeps);
    if (i.mode === "3d") {
      show("resolution", i.sim[0]);
      show("dye_resolution", i.dye[0]);
      show("march_steps", i.steps);
    }
  }

  // Switching dimension builds the other simulation on the same device and
  // drops this one, so the panel has to re-push whatever that mode's knobs are.
  $("mode").onchange = (e) => {
    fluid.setMode(e.target.value);
    applyMode();
    syncPanel();
    stats();
  };

  function applyMode() {
    const three = fluid.mode() === "3d";
    for (const el of document.querySelectorAll(".only2d")) el.classList.toggle("hide", three);
    for (const el of document.querySelectorAll(".only3d")) el.classList.toggle("hide", !three);
    // Push this mode's defaults into the sliders and into the simulation, so
    // the panel and the fluid agree from the first frame rather than from the
    // first time something is dragged.
    const want = three ? DEFAULTS_3D : DEFAULTS;
    for (const id of SLIDERS) {
      if (!(id in want)) continue;
      const el = $(id);
      el.value = want[id];
      el.nextElementSibling.textContent = fmt(el);
      fluid.set(knob(id), +el.value);
    }
    for (const id of TOGGLES) {
      if (!(id in want)) continue;
      const el = $(id);
      el.checked = !!want[id];
      fluid.set(knob(id), el.checked ? 1 : 0);
    }
    // The view is a menu, not a slider or a toggle: back to the dye, as the
    // simulation starts.
    if (!three) {
      $("view").value = "0";
      fluid.set("view", 0);
    }
    legend();
  }
  $("splat").onclick = () => fluid.splats(15);
  $("pause").onclick = () => {
    fluid.set("paused", fluid.paused() ? 0 : 1);
    $("pause").textContent = fluid.paused() ? "resume" : "pause";
  };

  // A quality level is a request; the grids that come out of it depend on the
  // canvas's aspect and on what the device will allocate. So the panel reports
  // what happened rather than what was asked for.
  function stats() {
    const i = JSON.parse(fluid.info());
    $("mem").textContent = (i.bytes / 1048576).toFixed(0);
    const join = (a) => a.join("×");
    $("dye").textContent = join(i.dye);
    $("sim").textContent = join(i.sim);
  }
  // A touch device has no ctrl to hold, no wheel to scroll and no space bar.
  if (touch) {
    $("hint3-push").innerHTML = "turn on <b>drag pushes</b> to push the smoke";
    $("hint3-orbit").textContent = "drag to orbit · pinch to zoom";
    $("hint").textContent = "drag to pour ink · double-tap the canvas for splats";
    // The keyboard shortcuts' stand-in: the gesture nobody needs for anything
    // else on a canvas that already uses one- and two-finger drags.
    canvas.addEventListener("dblclick", (e) => { e.preventDefault(); fluid.splats(15); });
  }

  applyMode();
  syncPanel();
  stats();

  // `?lic` opens on the flow lines and `?view=speed` / `?view=vorticity` on a
  // view, for a link to them. After `applyMode`, which puts every knob back to
  // its default.
  if (params.has("lic")) {
    $("lic").checked = true;
    fluid.set("lic", 1);
  }
  const VIEWS = { dye: 0, speed: 1, vorticity: 2 };
  if (params.get("view") in VIEWS) {
    $("view").value = String(VIEWS[params.get("view")]);
    fluid.set("view", VIEWS[params.get("view")]);
  }
  legend();
  setInterval(() => { $("fps").textContent = fluid.fps().toFixed(0); stats(); }, 500);
  // Open on a desktop, closed on a phone: there the panel is a sheet over the
  // picture, and the picture is the point.
  showPanel(!narrow);
})();
