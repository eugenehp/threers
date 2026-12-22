// The landing page's Node snippet (examples/landing_cube.cjs) runs and writes
// a PNG. Run after `npm run build`: `npm test`.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createRequire } from 'node:module'
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const require = createRequire(import.meta.url)
const PKG = join(dirname(fileURLToPath(import.meta.url)), '..')

test('landing snippet writes a PNG', (t) => {
  const { HeadlessRenderer } = require('..')
  try {
    new HeadlessRenderer(8, 8)
  } catch (e) {
    t.skip(`no GPU adapter: ${e.message}`)
    return
  }
  // As published the snippet requires 'threers-node'; here, this checkout.
  const dir = mkdtempSync(join(tmpdir(), 'threers-landing-'))
  const src = readFileSync(join(PKG, 'examples', 'landing_cube.cjs'), 'utf8')
  const local = src.replace("require('threers-node')", `require(${JSON.stringify(PKG)})`)
  assert.notEqual(local, src)
  writeFileSync(join(dir, 'landing_cube.cjs'), local)
  execFileSync(process.execPath, ['landing_cube.cjs'], { cwd: dir, stdio: 'inherit' })
  const png = readFileSync(join(dir, 'cube.png'))
  assert.deepEqual([...png.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
  assert.equal(png.readUInt32BE(16), 1280)
})
