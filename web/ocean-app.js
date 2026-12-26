// The page's script, run by web/demo-host.js in a worker where the browser
// can draw in one (with `window` and `document` standing in for the page's),
// and on the page otherwise.
import init, { start } from "./pkg-ocean/threers_ocean.js";

// The module's work, as an exported promise rather than top-level await
// (which Safari 14 cannot parse); web/demo-host.js waits on `ready`.
export const ready = (async () => {
  const msg = document.getElementById("msg");
  const canvas = document.getElementById("c");
  const $ = (id) => document.getElementById(id);

  function fail(html) { msg.classList.remove("hidden"); msg.innerHTML = html; }

  if (!navigator.gpu) {
    fail(`This page needs <b>WebGPU</b>.<br><br>
          Safari 18+ (macOS 15+), Chrome 113+, or Edge 113+.<br>
          In Safari, WebGPU may need enabling under
          <code>Develop &rsaquo; Feature Flags &rsaquo; WebGPU</code>.`);
  } else {
    const params = new URLSearchParams(location.search);

    function resize() {
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      canvas.width = Math.max(1, Math.floor(innerWidth * dpr));
      canvas.height = Math.max(1, Math.floor(innerHeight * dpr));
    }
    resize();
    addEventListener("resize", resize);

    let ocean;
    try {
      await init();
      ocean = await start(canvas, params.get("preset") ?? "sunset",
                                  params.get("quality") ?? "high");
    } catch (e) {
      fail(`Failed to start:<br><br><code>${String(e)}</code>`);
      throw e;
    }
    msg.classList.add("hidden");

    // The Rust side owns every value. The panel is built from `state()` and
    // re-read after anything that can change more than one field, so the defaults
    // live in exactly one place — the presets — rather than being copied here and
    // drifting.
    let s = JSON.parse(ocean.state());

    const fill = (sel, items, current) => {
      sel.replaceChildren(...items.map((it) => {
        const o = document.createElement("option");
        o.value = it.value;
        o.textContent = it.label;
        if (it.title) o.title = it.title;
        if (String(it.value) === String(current)) o.selected = true;
        return o;
      }));
    };

    const CASCADES = [128, 256, 512];
    const fmt = {
      maxScale: (v) => `${v | 0} m`,
      windDeg: (v) => `${v | 0}°`,
      windSpeed: (v) => (+v).toFixed(1),
      elevation: (v) => `${(+v).toFixed(1)}°`,
      azimuth: (v) => `${v | 0}°`,
      turbidity: (v) => (+v).toFixed(1),
      rayleigh: (v) => (+v).toFixed(2),
      clouds: (v) => (+v).toFixed(2),
      exposure: (v) => (+v).toFixed(2),
      choppiness: (v) => (+v).toFixed(2),
      foam: (v) => (+v).toFixed(2),
    };

    const seaStats = () => {
      $("hs").textContent = s.waveHeight.toFixed(2);
      $("peak").textContent = s.peak.toFixed(0);
    };

    function syncPanel() {
      fill($("preset"),
           s.presets.map((p) => ({ value: p.name, label: p.name, title: p.blurb })), s.preset);
      fill($("quality"),
           s.qualities.map((q) => ({ value: q.name, label: `${q.name} · ${q.cascade}²` })), s.quality);
      fill($("cascade"), CASCADES.map((n) => ({ value: n, label: `${n}²` })), s.cascade);
      for (const id of Object.keys(fmt)) {
        $(id).value = s[id];
        $(id + "V").textContent = fmt[id]($(id).value);
      }
      seaStats();
    }
    syncPanel();
    $("ui").hidden = false;

    const reread = () => { s = JSON.parse(ocean.state()); syncPanel(); };

    // Rebuilds. Each of these changes the shape of the simulation — the mesh, the
    // lattice, or the wavenumber substituted into every shader — so the world is
    // recreated around it. Hence `change` rather than `input`: one rebuild when
    // the control is released, not one per pixel of slider travel.
    $("preset").onchange = (e) => { ocean.load_preset(e.target.value); reread(); };
    $("quality").onchange = (e) => { ocean.set_quality(e.target.value); reread(); };
    $("cascade").onchange = (e) => { ocean.set_cascade_resolution(+e.target.value); reread(); };
    $("maxScale").onchange = (e) => { ocean.set_max_scale(+e.target.value); reread(); };

    // Re-seeds the spectrum: one texture upload, no pipeline touched. Live is fine.
    const wind = () => {
      ocean.set_wind(+$("windDeg").value, +$("windSpeed").value);
      s = JSON.parse(ocean.state());
      seaStats();
    };
    $("windDeg").oninput = wind;
    $("windSpeed").oninput = wind;

    // Free: uniform slots only.
    const sky = () => ocean.set_sky(+$("elevation").value, +$("azimuth").value,
                                   +$("turbidity").value, +$("rayleigh").value,
                                   s.mie, s.mieG, +$("clouds").value);
    for (const id of ["elevation", "azimuth", "turbidity", "rayleigh", "clouds"]) {
      $(id).oninput = sky;
    }
    const look = () => ocean.set_look(+$("exposure").value, +$("choppiness").value,
                                      +$("foam").value);
    for (const id of ["exposure", "choppiness", "foam"]) $(id).oninput = look;

    // Every slider echoes its own value, whatever else it does.
    for (const id of Object.keys(fmt)) {
      $(id).addEventListener("input", () => {
        $(id + "V").textContent = fmt[id]($(id).value);
      });
    }

    setInterval(() => {
      $("fps").textContent = ocean.fps().toFixed(0);
      $("where").textContent = ocean.submerged()
        ? "below the waterline"
        : `surface ${ocean.sample_height(0, 0).toFixed(2)} m at the origin`;
    }, 500);
  }
})();
