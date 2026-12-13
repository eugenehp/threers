// Paints atlas tiles off the page's thread: each message a job for
// paintJob (flipboard-paint.js), each answer the tile, its pixels handed
// over rather than copied.
import { paintJob } from '/web/examples/flipboard-paint.js';

self.onmessage = ({ data: { id, job } }) => {
    const tile = paintJob(job);
    self.postMessage({ id, tile }, [tile.packed.buffer]);
};
