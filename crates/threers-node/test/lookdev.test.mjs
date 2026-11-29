// Look-dev features: spot-light cookies, mask-layered materials and
// subsurface scattering's options. Run after `npm run build`: `npm test`.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'

const require = createRequire(import.meta.url)
const { Scene, PerspectiveCamera, HeadlessRenderer, Material, Texture } = require('..')

const W = 64
const H = 64

const lum = (rgba, x, y) => {
  const i = (y * W + x) * 4
  return rgba[i] + rgba[i + 1] + rgba[i + 2]
}

// A wide wall facing the camera, lit by a spot at the camera.
function wallLitBySpot(map) {
  const scene = new Scene()
  scene.setBackground(0x000000)
  scene.addBox(6, 6, 0.1, 0xffffff)
  scene.addSpotLight(0xffffff, 30, { x: 0, y: 0, z: 4 }, { x: 0, y: 0, z: 0 }, 0.6, null, null, null, null, map)
  const camera = new PerspectiveCamera(50, 1, 0.1, 100)
  camera.setPosition(0, 0, 4)
  camera.lookAt(0, 0, 0)
  return [scene, camera]
}

test('a spot cookie darkens where it is black', (t) => {
  let r
  try {
    r = new HeadlessRenderer(W, H)
  } catch (e) {
    t.skip(`no GPU adapter: ${e.message}`)
    return
  }
  // 16 wide, so the bilinear blend between the halves stays in the middle.
  const row = new Uint8Array(16 * 4)
  for (let x = 8; x < 16; x++) row.set([255, 255, 255, 255], x * 4)
  for (let x = 0; x < 8; x++) row[x * 4 + 3] = 255
  const halfBlack = new Texture(16, 1, row, 'linear')
  const plain = r.renderRgba(...wallLitBySpot(null))
  const cut = r.renderRgba(...wallLitBySpot(halfBlack))
  const left = [W / 2 - 8, H / 2]
  const right = [W / 2 + 8, H / 2]
  assert.ok(lum(plain, ...left) > 60, 'the spot does not reach the wall')
  assert.ok(lum(cut, ...left) < 0.2 * lum(plain, ...left), 'the black half lets light through')
  assert.ok(lum(cut, ...right) > 0.8 * lum(plain, ...right), 'the white half dims the light')
})

test('layers bake into the maps', () => {
  const mask = new Texture(2, 1, Uint8Array.of(255, 255, 255, 255, 0, 0, 0, 255), 'linear')
  const m = Material.standard({ color: 0xcccccc, metalness: 1, roughness: 0.2 })
  assert.equal(m.getMap('map'), null)
  m.addLayer(mask, { color: 0xcc2222, roughness: 0.7, metalness: 0 })
  m.bakeLayers(16)
  assert.notEqual(m.getMap('map'), null)
  assert.notEqual(m.getMap('roughnessMap'), null)
  assert.throws(() => m.addLayer(mask, { channel: 'q' }), /channel/)
  const basic = Material.basic()
  basic.addLayer(mask)
  assert.throws(() => basic.bakeLayers(), /no maps/)
})

test('physical takes subsurface options', () => {
  const m = Material.physical({ subsurface: 1, subsurfaceRadius: [0.5, 0.2, 0.1] })
  assert.equal(m.kind, 'physical')
  assert.throws(() => Material.physical({ subsurface: 2 }))
  assert.throws(() => Material.physical({ subsurfaceRadius: [1, 2] }), /three numbers/)
  assert.throws(() => Material.standard({ subsurface: 1 }))
})
