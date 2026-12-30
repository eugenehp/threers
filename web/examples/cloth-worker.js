// One cloth, solved in a worker of its own: the other end of cloth-player.js.
//
// The player says how far ahead it may run (`until`, in ticks) and gets each
// tick's shape as it is done, moved and not copied. Between ticks the worker
// looks at its messages, so nothing waits for more than one tick.
//
// The neural solver runs on a WebGPU device of the worker's own, in slices of
// a few iterations. Two at most are sent ahead, and they are sized by the clock
// to take a few milliseconds, so the picture never has long to wait for the GPU.
import init, * as pkg from '../pkg/threers.js';

// (without `threejs-shim.js`: nothing is drawn here)
const ready = init({ module_or_path: new URL('../pkg/threers_bg.wasm', import.meta.url) });

const COUNT_EVERY = 6; // ticks between counts of intersections
const SLICE_MS = 12, IN_FLIGHT = 2; // the second keeps the GPU from idling between them
let sim = null, opts = null, tick = 0, until = 0, topology = 0, queued = false;
let device, onGpu = false, share = 1; // device: null once there is known to be none
let todo = []; // changes to the cloth, made between ticks

// a turn of the event loop, without the 4 ms timers are held to
const turn = new MessageChannel();
turn.port1.onmessage = () => work().catch(failed);
function soon() {
    if (queued || !sim || tick >= until) return;
    queued = true;
    turn.port2.postMessage(0);
}

async function settle() {
    while (todo.length) await todo.shift()();
}

async function work() {
    await settle();
    const mine = sim, of = opts, t0 = performance.now();
    if (!mine) { queued = false; return; }
    if (onGpu) {
        let before = t0;
        mine.beginStep(of.dt);
        const sent = [];
        for (let last = false; !last;) {
            while (sent.length < IN_FLIGHT) sent.push(mine.slice(Math.max(1, Math.floor(share))));
            last = await sent.shift();
            const now = performance.now(), ms = now - before;
            before = now;
            share = Math.min(40, Math.max(1, share * Math.min(1.5, Math.max(0.5, SLICE_MS / Math.max(ms, 0.1)))));
            if (mine !== sim) { queued = false; soon(); return; } // another cloth came
        }
        mine.endStep();
    } else {
        mine.step(of.dt);
    }
    tick++;
    const m = { type: 'tick', run: of.run, tick, ms: performance.now() - t0, positions: mine.positions(), normals: mine.normals(), stats: mine.stats() };
    if (of.count && tick % COUNT_EVERY === 0) m.hits = mine.intersections();
    if (of.props) Object.assign(m, { colliders: mine.colliders(), lines: mine.lines(), pins: mine.pins() });
    if (mine.topologyVersion() !== topology) {
        topology = mine.topologyVersion();
        m.indices = mine.indices();
    }
    self.postMessage(m, Object.values(m).filter(ArrayBuffer.isView).map((a) => a.buffer));
    queued = false;
    soon();
}

function failed(e) {
    sim = null;
    queued = false;
    self.postMessage({ type: 'error', message: String(e?.stack ?? e) });
}

/// `name`, `gpu` being the neural solver on WebGPU: whether it could.
async function setSolver(cloth, name) {
    if (name !== 'gpu') {
        cloth.setSolver(name);
        onGpu = false;
        return true;
    }
    if (device === undefined) {
        device = null;
        // no WebGPU is an answer, not a failure
        try { if (navigator.gpu) device = await pkg.requestClothDevice(); } catch (e) { console.info(`cloth: no compute device — ${e?.message ?? e}`); }
    }
    if (!device || !cloth.useGpuDevice(device)) return false;
    onGpu = true;
    return true;
}

async function build(m) {
    todo = [];
    sim?.free(); // a step under way notices
    sim = null;
    const next = new pkg.WebCloth(m.scene, m.fabric, m.detail);
    if (m.iterations) next.setIterations(m.iterations);
    let solver = m.solver;
    if (!await setSolver(next, solver)) {
        solver = m.otherwise ?? null;
        if (solver) await setSolver(next, solver);
    }
    [opts, tick, until, topology] = [m, 0, 0, next.topologyVersion()];
    if (solver) sim = next; else next.free();
    self.postMessage({ type: 'solver', run: m.run, solver });
}

const changes = {
    // a method of WebCloth's by name
    call: ({ name, args }) => { sim?.[name](...args); },
    solver: async ({ solver, otherwise }) => {
        if (!sim) return;
        if (!await setSolver(sim, solver)) await setSolver(sim, solver = otherwise);
        self.postMessage({ type: 'solver', run: opts.run, solver });
    },
};

// one message after another, the first once the module is there
let inbox = ready;
self.onmessage = ({ data: m }) => {
    inbox = inbox.then(async () => {
        if (m.type === 'build') await build(m);
        else if (m.type === 'until') { if (m.run === opts?.run) until = m.until; }
        else {
            todo.push(() => changes[m.type](m));
            if (!queued) await settle();
        }
        soon();
    }).catch(failed);
};
