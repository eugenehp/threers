// A cloth solved in a worker (cloth-worker.js) and played here, on the thread
// that draws. The worker stays a few ticks ahead. The player shows them on a
// clock of its own, blending from one to the next, so a solver slower than
// real time gives slow motion and not a jumping cloth, and never a late frame.

export const TICK = 1 / 60; // s of cloth time

export class ClothPlayer {
    /// `ahead`: how many ticks the worker may be in front; each is a sixtieth
    /// of a second that a hand on the cloth takes longer to be seen.
    /// `onTick(t)`: a tick is about to be shown. `onSolver(name)`: the solver
    /// now in use, null for none. `onError(message)`.
    constructor({ ahead = 4, onTick, onSolver, onError }) {
        Object.assign(this, { ahead, onTick });
        this.run = 0;
        this.clear();
        this.worker = new Worker(new URL('./cloth-worker.js', import.meta.url), { type: 'module' });
        this.worker.onmessage = ({ data: m }) => {
            if (m.type === 'error') onError(m.message);
            else if (m.run !== this.run) return;
            else if (m.type === 'tick') this.ready.push(m);
            else if (m.type === 'solver') onSolver?.(m.solver);
        };
        this.worker.onerror = (e) => onError(e.message || 'the cloth’s worker did not start');
    }
    clear() {
        Object.assign(this, { ready: [], from: null, to: null, age: 0, span: TICK, ms: 0, ticks: 0, time: 0, wall: 0, since: 0, last: Infinity });
    }
    /// Starts over: `scene`, `fabric`, `detail`, `solver` (with `gpu` for the
    /// neural one on WebGPU, and what to do `otherwise`), `iterations`;
    /// `props` for colliders, lines and pins with every tick, `count` for
    /// intersections with some; `seconds` to stop after. `positions` and
    /// `normals` are where it starts.
    build({ positions, normals, seconds, ...options }) {
        this.clear();
        this.run++;
        this.to = { positions, normals };
        if (seconds) this.last = Math.round(seconds / TICK);
        this.worker.postMessage({ type: 'build', run: this.run, dt: TICK, ...options });
        this.allow();
    }
    allow() {
        this.worker.postMessage({ type: 'until', run: this.run, until: Math.min(this.last, this.ticks + this.ahead) });
    }
    /// Calls a method of the worker's WebCloth between two ticks.
    call(name, ...args) { this.worker.postMessage({ type: 'call', name, args }); }
    setSolver(solver, otherwise) {
        [this.wall, this.since, this.ms] = [0, this.time, 0]; // its own speed, not the last one's
        this.worker.postMessage({ type: 'solver', solver, otherwise });
    }
    get finished() { return this.ticks >= this.last && this.age >= this.span; }
    /// Cloth time shown over time passed.
    get speed() { return this.wall > 0.5 ? (this.time - this.since) / this.wall : 1; }

    /// `dt` seconds on; whether the shape is a new one.
    advance(dt) {
        if (this.finished) return false;
        // from the first tick on; and a tab that was hidden does not count
        if (this.from && dt < 5) this.wall += dt;
        this.age += Math.min(dt, 0.1);
        // two at most, to catch up after a hitch (and a hair early, as frames
        // and ticks of the same length are never quite)
        for (let k = 0; k < 2 && this.age >= this.span - 0.002 && this.ready.length; k++) {
            this.age = Math.max(0, this.age - this.span);
            this.from = this.to;
            this.to = this.ready.shift();
            this.ticks++;
            this.time = this.ticks * TICK;
            this.ms = this.ms ? 0.9 * this.ms + 0.1 * this.to.ms : this.to.ms;
            // as long as the next will take: a little less with some in hand
            this.span = Math.max(TICK, (this.ms / 1000) * (this.ready.length > 1 ? 0.8 : 1.05));
            this.allow();
            this.onTick?.(this.to);
        }
        // late: the next one's blend starts when it is here
        if (!this.ready.length) this.age = Math.min(this.age, this.span);
        return !!this.from;
    }
    /// Writes the shape at this moment into two arrays.
    shape(positions, normals) {
        const a = this.from ?? this.to, b = this.to, k = Math.min(1, this.age / this.span);
        if (k === 1 || a === b) {
            positions.set(b.positions);
            normals.set(b.normals);
            return;
        }
        for (const [out, p, q] of [[positions, a.positions, b.positions], [normals, a.normals, b.normals]]) {
            for (let i = 0; i < out.length; i++) out[i] = p[i] + (q[i] - p[i]) * k;
        }
    }
}

/// The corner nearest to where a ray first meets the mesh, or −1.
export function pickVertex(o, d, p, index) {
    let best = -1, near = Infinity;
    for (let t = 0; t < index.length; t += 3) {
        const a = 3 * index[t], b = 3 * index[t + 1], c = 3 * index[t + 2];
        // Möller–Trumbore, both faces
        const e1x = p[b] - p[a], e1y = p[b + 1] - p[a + 1], e1z = p[b + 2] - p[a + 2];
        const e2x = p[c] - p[a], e2y = p[c + 1] - p[a + 1], e2z = p[c + 2] - p[a + 2];
        const px = d[1] * e2z - d[2] * e2y, py = d[2] * e2x - d[0] * e2z, pz = d[0] * e2y - d[1] * e2x;
        const det = e1x * px + e1y * py + e1z * pz;
        if (Math.abs(det) < 1e-12) continue;
        const tx = o[0] - p[a], ty = o[1] - p[a + 1], tz = o[2] - p[a + 2];
        const u = (tx * px + ty * py + tz * pz) / det;
        if (u < 0 || u > 1) continue;
        const qx = ty * e1z - tz * e1y, qy = tz * e1x - tx * e1z, qz = tx * e1y - ty * e1x;
        const v = (d[0] * qx + d[1] * qy + d[2] * qz) / det;
        if (v < 0 || u + v > 1) continue;
        const far = (e2x * qx + e2y * qy + e2z * qz) / det;
        if (far <= 0 || far >= near) continue;
        near = far;
        const w = 1 - u - v;
        best = index[w >= u && w >= v ? t : u >= v ? t + 1 : t + 2];
    }
    return best;
}
