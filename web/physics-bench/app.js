// The page's script, run by web/demo-host.js in a worker where the browser
// can draw in one (with `window` and `document` standing in for the page's),
// and on the page otherwise.
import init, { PhysicsBench } from "../pkg-physics-bench/threers_physics_bench.js";

const canvas = document.getElementById("view");
const ctx = canvas.getContext("2d");
const err = document.getElementById("err");

const ui = {
  scene: document.getElementById("scene"),
  quality: document.getElementById("quality"),
  count: document.getElementById("count"),
  countVal: document.getElementById("countVal"),
  ms: document.getElementById("ms"),
  fps: document.getElementById("fps"),
  budget: document.getElementById("budget"),
  bodies: document.getElementById("bodies"),
  asleep: document.getElementById("asleep"),
  contacts: document.getElementById("contacts"),
};

// Camera framing per scene, since they occupy very different volumes.
const FRAMING = [
  { dist: 26, height: 5 },   // pyramid
  { dist: 34, height: 0 },   // bouncing balls
  { dist: 30, height: 4 },   // chains
  { dist: 44, height: 12 },  // orbits
  { dist: 34, height: 6 },   // mixed
  { dist: 46, height: 4 },   // bullets
];

let bench = null;
let orbit = 0;
let msAverage = 0;
let frameAverage = 16.7;

function resize() {
  const rect = canvas.getBoundingClientRect();
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  canvas.width = rect.width * dpr;
  canvas.height = rect.height * dpr;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
}
window.addEventListener("resize", resize);

function rebuild() {
  const scene = +ui.scene.value;
  const count = +ui.count.value;
  const quality = +ui.quality.value;
  try {
    bench = new PhysicsBench(scene, count, quality);
    msAverage = 0;
  } catch (e) {
    err.style.display = "block";
    err.textContent = "Failed to build the scene: " + e;
  }
}

ui.count.addEventListener("input", () => {
  ui.countVal.textContent = ui.count.value;
});
for (const el of [ui.scene, ui.quality, ui.count]) {
  el.addEventListener("change", rebuild);
}
document.getElementById("restart").addEventListener("click", rebuild);
document.getElementById("disturb").addEventListener("click", () => bench && bench.disturb(4.0));

/** Tint from a 0..1 index, matching the panel's palette. */
function tint(t, sleeping) {
  const hue = 200 + t * 140;
  return sleeping ? `hsl(${hue} 18% 42%)` : `hsl(${hue} 68% 62%)`;
}

function draw() {
  const w = canvas.clientWidth;
  const h = canvas.clientHeight;
  ctx.fillStyle = "#0e1116";
  ctx.fillRect(0, 0, w, h);
  if (!bench) return;

  const framing = FRAMING[+ui.scene.value] || FRAMING[0];
  const data = bench.renderData();
  const focal = h * 0.9;
  const cos = Math.cos(orbit);
  const sin = Math.sin(orbit);

  // Project to camera space, then sort back-to-front so nearer bodies overlap
  // the ones behind them — a painter's algorithm is plenty for spheres.
  const items = [];
  for (let i = 0; i < data.length; i += 6) {
    const x = data[i], y = data[i + 1], z = data[i + 2];
    const cx = x * cos - z * sin;
    const cz = x * sin + z * cos + framing.dist;
    if (cz <= 0.6) continue;
    items.push({
      sx: w / 2 + (cx * focal) / cz,
      sy: h / 2 - ((y - framing.height) * focal) / cz,
      r: Math.max(1, (data[i + 3] * focal) / cz),
      depth: cz,
      tint: data[i + 4],
      sleeping: data[i + 5] > 0.5,
    });
  }
  items.sort((a, b) => b.depth - a.depth);

  for (const it of items) {
    ctx.beginPath();
    ctx.arc(it.sx, it.sy, it.r, 0, Math.PI * 2);
    ctx.fillStyle = tint(it.tint, it.sleeping);
    ctx.fill();
  }
}

let lastFrame = performance.now();

function frame(now) {
  const frameMs = now - lastFrame;
  lastFrame = now;
  frameAverage += (frameMs - frameAverage) * 0.1;

  if (bench) {
    const t0 = performance.now();
    bench.step();
    const stepMs = performance.now() - t0;
    bench.record(stepMs);
    // Exponential average: a single slow frame should not dominate the readout.
    msAverage += (stepMs - msAverage) * 0.1;

    ui.ms.textContent = msAverage.toFixed(2) + " ms";
    ui.fps.textContent = (1000 / frameAverage).toFixed(0);
    ui.budget.textContent = msAverage > 0 ? Math.round(1000 / msAverage) : "—";
    ui.bodies.textContent = bench.bodyCount();
    ui.asleep.textContent = bench.sleepingCount();
    ui.contacts.textContent = bench.contactCount();
  }

  orbit += 0.0025;
  draw();
  requestAnimationFrame(frame);
}

init()
  .then(() => {
    resize();
    rebuild();
    requestAnimationFrame(frame);
  })
  .catch((e) => {
    err.style.display = "block";
    err.textContent =
      "Could not load the wasm module. Run crates/threers-physics-bench/build.sh, " +
      "then serve the repo root over HTTP. (" + e + ")";
  });
