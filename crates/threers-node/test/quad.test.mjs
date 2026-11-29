// Run after `npm run build`: `npm test` (node --test).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { inflateSync } from 'node:zlib'

const require = createRequire(import.meta.url)
const { Scene, PerspectiveCamera, HeadlessRenderer, Vector3 } = require('..')

const CORNERS = [-1, 0, -1, 1, 0, -1, 1, 0, 1, -1, 0, 1]

test('addQuad adds an object from 12 numbers or 4 points', () => {
  const scene = new Scene()
  assert.equal(scene.addQuad(CORNERS, 0x33aa55), 0)
  const pts = [new Vector3(0, 0, 0), new Vector3(1, 0, 0), { x: 1, y: 1, z: 0 }, { x: 0, y: 1, z: 0 }]
  assert.equal(scene.addQuad(pts, 0xffffff, 4, 2), 1)
  assert.equal(scene.objectCount(), 2)
})

test('addQuad rejects bad input', () => {
  const scene = new Scene()
  assert.throws(() => scene.addQuad([1, 2, 3]), /12 numbers or 4/)
  assert.throws(() => scene.addQuad([...CORNERS.slice(0, 11), NaN]), /non-finite/)
  assert.throws(() => scene.addQuad(new Array(12).fill(0)), /degenerate/)
  assert.throws(() => scene.addQuad(CORNERS, 0, 0), /widthSegments/)
  assert.throws(() => scene.addQuad([1, 2, 3, { x: 0, y: 0, z: 0 }]), /mixes/)
  assert.equal(scene.objectCount(), 0)
})

// A small PNG decoder for what `encode_png` writes: non-interlaced, in
// whichever layout holds the pixels smallest — grey (1, 2, 4 or 8 bits), grey
// and alpha, RGB, RGBA, or a palette (with `tRNS`) — back to RGBA8.
function decodePng(buf) {
  assert.deepEqual([...buf.subarray(0, 8)], [137, 80, 78, 71, 13, 10, 26, 10])
  let off = 8
  let width = 0, height = 0, depth = 8, ctype = 6
  let palette = Buffer.alloc(0), trns = Buffer.alloc(0)
  const idat = []
  while (off < buf.length) {
    const len = buf.readUInt32BE(off)
    const type = buf.toString('ascii', off + 4, off + 8)
    const data = buf.subarray(off + 8, off + 8 + len)
    if (type === 'IHDR') {
      width = data.readUInt32BE(0)
      height = data.readUInt32BE(4)
      depth = data[8]
      ctype = data[9]
      assert.equal(data[12], 0, 'not interlaced')
    } else if (type === 'PLTE') palette = data
    else if (type === 'tRNS') trns = data
    else if (type === 'IDAT') idat.push(data)
    off += 12 + len
  }
  const channels = { 0: 1, 2: 3, 3: 1, 4: 2, 6: 4 }[ctype]
  const bits = depth * channels
  const stride = Math.ceil((width * bits) / 8)
  const bpp = Math.max(1, bits >> 3)
  const raw = inflateSync(Buffer.concat(idat))
  const rows = []
  let prev = Buffer.alloc(stride)
  for (let y = 0; y < height; y++) {
    const ft = raw[y * (stride + 1)]
    const line = Buffer.from(raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1)))
    for (let i = 0; i < stride; i++) {
      const a = i >= bpp ? line[i - bpp] : 0
      const b = prev[i]
      const c = i >= bpp ? prev[i - bpp] : 0
      let v = line[i]
      if (ft === 1) v += a
      else if (ft === 2) v += b
      else if (ft === 3) v += (a + b) >> 1
      else if (ft === 4) {
        const p = a + b - c
        const pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c)
        v += pa <= pb && pa <= pc ? a : pb <= pc ? b : c
      }
      line[i] = v & 0xff
    }
    rows.push(line)
    prev = line
  }
  const out = Buffer.alloc(width * height * 4)
  rows.forEach((line, y) => {
    for (let x = 0; x < width; x++) {
      const packed = depth < 8 ? (line[(x * depth) >> 3] >> (8 - depth - ((x * depth) & 7))) & ((1 << depth) - 1) : null
      const o = (y * width + x) * 4
      let px
      if (ctype === 3) {
        const k = packed ?? line[x]
        px = [palette[k * 3], palette[k * 3 + 1], palette[k * 3 + 2], k < trns.length ? trns[k] : 255]
      } else if (ctype === 0) {
        const g = packed !== null ? Math.floor((packed * 255) / ((1 << depth) - 1)) : line[x]
        px = [g, g, g, 255]
      } else if (ctype === 4) px = [line[x * 2], line[x * 2], line[x * 2], line[x * 2 + 1]]
      else if (ctype === 2) px = [line[x * 3], line[x * 3 + 1], line[x * 3 + 2], 255]
      else px = [line[x * 4], line[x * 4 + 1], line[x * 4 + 2], line[x * 4 + 3]]
      out.set(px, o)
    }
  })
  return { width, height, rgba: out }
}

function quadScene() {
  const scene = new Scene()
  scene.setBackground(0x2050a0)
  scene.addBox(1, 1, 1, 0xff6633, 0, 0, 0)
  const camera = new PerspectiveCamera(45, 1, 0.1, 100)
  camera.setPosition(3, 2.5, 4)
  camera.lookAt(0, 0, 0)
  return { scene, camera }
}

test('renderQuadView returns a PNG of the right size with 4 panes', (t) => {
  let r
  try {
    r = new HeadlessRenderer(200, 160)
  } catch (e) {
    t.skip(`no GPU adapter: ${e.message}`)
    return
  }
  const { scene, camera } = quadScene()
  const gapColor = 0xff00ff
  const png = r.renderQuadView(scene, camera, { gap: 4, gapColor })
  const { width, height, rgba } = decodePng(png)
  assert.equal(width, 200)
  assert.equal(height, 160)
  const px = (x, y) => [...rgba.subarray((y * width + x) * 4, (y * width + x) * 4 + 3)]
  // Panes are 98 x 78 with a 4 px gap at x 98..101 and y 78..81 (top-left origin).
  const gap = px(99, 79)
  assert.ok(gap[0] > 200 && gap[1] < 60 && gap[2] > 200, `gap is magenta: ${gap}`)
  // Each pane's corner shows the scene background, not the gap colour.
  for (const [x, y] of [[5, 5], [195, 5], [5, 155], [195, 155]]) {
    const p = px(x, y)
    assert.notDeepEqual(p, gap, `pane at ${x},${y}`)
    assert.ok(p[2] > p[0], `pane at ${x},${y} is the blue background: ${p}`)
  }
  // Something was drawn in every pane: the box at its centre differs from
  // the same pane's background.
  for (const [[x, y], [cx, cy]] of [
    [[5, 5], [49, 39]],
    [[195, 5], [151, 39]],
    [[5, 155], [49, 121]],
    [[195, 155], [151, 121]],
  ]) {
    assert.notDeepEqual(px(cx, cy), px(x, y), `box visible in pane centred at ${cx},${cy}`)
  }

  const raw = r.renderQuadView(scene, camera, { format: 'rgba', maximized: 'front' })
  assert.equal(raw.length, 200 * 160 * 4)
  // Maximised: no gap down the middle any more.
  const mid = [...raw.subarray((79 * 200 + 99) * 4, (79 * 200 + 99) * 4 + 3)]
  assert.notDeepEqual(mid, gap)
  assert.throws(() => r.renderQuadView(scene, camera, { maximized: 'diagonal' }), /unknown pane/)
})
