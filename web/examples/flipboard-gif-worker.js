/**
 * Encodes the flipboard's GIF off the page's thread: frames arrive
 * transferred (not copied), each is quantised and written as it comes, and
 * an acknowledgement goes back so the page never runs far ahead.
 *
 * Messages in: { start: { width, height, fps, colors } }, { frame: ArrayBuffer },
 * { finish: true }. Out: { ready }, { done: n, busyMs }, { bytes: ArrayBuffer },
 * { error: message }.
 */
import init, { WebGifWriter } from '/web/pkg/threers.js';

let writer = null;
let count = 0;
let busyMs = 0;

self.onmessage = async ({ data }) => {
    try {
        if (data.start) {
            await init({ module_or_path: '/web/pkg/threers_bg.wasm' });
            const { width, height, fps, colors } = data.start;
            writer = new WebGifWriter(width, height, fps, colors ?? 256);
            count = 0;
            self.postMessage({ ready: true });
        } else if (data.frame) {
            const t0 = performance.now();
            writer.push(new Uint8Array(data.frame));
            busyMs += performance.now() - t0;
            count += 1;
            self.postMessage({ done: count, busyMs });
        } else if (data.finish) {
            const bytes = writer.finish();
            writer.free();
            writer = null;
            self.postMessage({ bytes: bytes.buffer }, [bytes.buffer]);
        }
    } catch (e) {
        self.postMessage({ error: String(e?.message || e) });
    }
};
