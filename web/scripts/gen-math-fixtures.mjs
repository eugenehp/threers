// Writes src/three_shim/math/fixtures.rs: inputs and three.js r165's outputs
// for every public kernel in three_shim::math, which
// three_shim::math::tests replays. Run from the repo root:
//   node web/scripts/gen-math-fixtures.mjs [path/to/three.module.js]
// Each case is (kernel, scratch inputs, scalar params, outputs, exact):
// `exact` cases use no transcendental function, so Rust must match bit for bit.

import { writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../..');
const T = await import(pathToFileURL(process.argv[2] || join(repo, 'web/node_modules/three/build/three.module.js')).href);
const { Vector2: V2, Vector3: V3, Vector4: V4, Quaternion: Q, Euler: E, Matrix3: M3, Matrix4: M4, MathUtils: MU } = T;

let seed = 7;
const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) * 4 - 2;
const v2 = () => new V2(rnd(), rnd()), v3 = () => new V3(rnd(), rnd(), rnd()), v4 = () => new V4(rnd(), rnd(), rnd(), rnd());
const q = () => new Q(rnd(), rnd(), rnd(), rnd()).normalize();
const m3 = () => new M3().fromArray(Array.from({ length: 9 }, rnd));
const m4 = () => new M4().fromArray(Array.from({ length: 16 }, rnd));
const trs = () => new M4().compose(v3(), q(), v3());
const rot = () => new M4().makeRotationFromQuaternion(q());
const ORD = ['XYZ', 'YXZ', 'ZXY', 'ZYX', 'YZX', 'XZY'];
const flat = (...xs) => xs.flatMap((x) => x.elements ?? (Array.isArray(x) ? x : x.isQuaternion ? [x.x, x.y, x.z, x.w] : typeof x === 'number' ? [x] : x.toArray()));

const cases = [];
const add = (name, s, p, o, exact = false) => cases.push([name, flat(...s), p, flat(...[o].flat()), exact]);

// Vector3 stands for the generic VectorN kernels; Vector2/4 share them.
for (const [name, f, nv = 2, p = []] of [
  ['vec_add', (a, b) => a.add(b)], ['vec_add_scalar', (a, _, s) => a.addScalar(s), 1, [0.75]],
  ['vec_add_scaled', (a, b, s) => a.addScaledVector(b, s), 2, [1.3]], ['vec_sub', (a, b) => a.sub(b)],
  ['vec_sub_scalar', (a, _, s) => a.subScalar(s), 1, [0.3]], ['vec_mul', (a, b) => a.multiply(b)],
  ['vec_mul_scalar', (a, _, s) => a.multiplyScalar(s), 1, [-1.7]], ['vec_div', (a, b) => a.divide(b)],
  ['vec_div_scalar', (a, _, s) => a.divideScalar(s), 1, [3]], ['vec_min', (a, b) => a.min(b)], ['vec_max', (a, b) => a.max(b)],
  ['vec_clamp_scalar', (a, _, lo, hi) => a.clampScalar(lo, hi), 1, [-0.5, 0.5]],
  ['vec_clamp_length', (a, _, lo, hi) => a.clampLength(lo, hi), 1, [0.1, 0.4]],
  ['vec_floor', (a) => a.floor(), 1], ['vec_ceil', (a) => a.ceil(), 1], ['vec_round_to_zero', (a) => a.roundToZero(), 1],
  ['vec_negate', (a) => a.negate(), 1], ['vec_dot', (a, b) => a.dot(b)], ['vec_length_sq', (a) => a.lengthSq(), 1],
  ['vec_length', (a) => a.length(), 1], ['vec_manhattan_length', (a) => a.manhattanLength(), 1],
  ['vec_normalize', (a) => a.normalize(), 1], ['vec_set_length', (a, _, l) => a.setLength(l), 1, [2.5]],
  ['vec_lerp', (a, b, t) => a.lerp(b, t), 2, [0.3]], ['vec_distance_to', (a, b) => a.distanceTo(b)],
  ['vec_distance_to_squared', (a, b) => a.distanceToSquared(b)], ['vec_manhattan_distance_to', (a, b) => a.manhattanDistanceTo(b)],
  ['vec_angle_to', (a, b) => a.angleTo(b)],
]) {
  const a = v3(), b = v3();
  const ins = nv === 2 ? [a.clone(), b.clone()] : [a.clone()];
  const r = f(a, b, ...p);
  add(name, ins, p, typeof r === 'number' ? r : a, !['vec_angle_to'].includes(name));
}
{ const a = new V3(1.5, -2.5, 0.49999999999999994), r = a.clone().round(); add('vec_round', [a], [], r, true); }
{ const a = v3(), lo = new V3(-0.5, -0.5, -0.5), hi = new V3(0.5, 0.5, 0.5); add('vec_clamp', [a, lo, hi], [], a.clone().clamp(lo, hi), true); }

const tri = true;
{ const a = v2(), b = v2(); add('v2_cross', [a, b], [], a.cross(b), true); add('v2_angle', [a], [], a.angle(), tri && false); }
{ const a = v2(), m = m3(); add('v2_apply_m3', [a, m], [], a.clone().applyMatrix3(m), true); }
{ const a = v2(), c = v2(); add('v2_rotate_around', [a, c], [0.7], a.clone().rotateAround(c, 0.7)); }
{ const a = v3(), m = m3(); add('v3_apply_m3', [a, m], [], a.clone().applyMatrix3(m), true); add('v3_apply_normal_matrix', [a, m], [], a.clone().applyNormalMatrix(m), true); }
{ const a = v3(), m = m4(); add('v3_apply_m4', [a, m], [], a.clone().applyMatrix4(m), true); add('v3_transform_direction', [a, m], [], a.clone().transformDirection(m), true); }
{ const a = v3(), r = q(); add('v3_apply_quat', [a, r], [], a.clone().applyQuaternion(r), true); }
ORD.forEach((o, i) => { const a = v3(), e = v3(); add('v3_apply_euler', [a, e], [i], a.clone().applyEuler(new E(e.x, e.y, e.z, o))); });
{ const a = v3(), ax = v3().normalize(); add('v3_apply_axis_angle', [a, ax], [1.1], a.clone().applyAxisAngle(ax, 1.1)); }
{ const a = v3(), b = v3(); add('v3_cross', [a, b], [], a.clone().cross(b), true); add('v3_project_on_vector', [a, b], [], a.clone().projectOnVector(b), true);
  add('v3_project_on_plane', [a, b], [], a.clone().projectOnPlane(b), true); add('v3_reflect', [a, b], [], a.clone().reflect(b), true); }
add('v3_from_spherical_coords', [], [2, 0.4, 1.3], new V3().setFromSphericalCoords(2, 0.4, 1.3));
add('v3_from_cylindrical_coords', [], [2, 0.4, 1.3], new V3().setFromCylindricalCoords(2, 0.4, 1.3));
{ const m = trs(); add('v3_from_matrix_scale', [m], [], new V3().setFromMatrixScale(m), true); }
{ const r = [0.3, 0.8]; let k = 0; const save = Math.random; Math.random = () => r[k++]; add('v3_random_direction', [], r, new V3().randomDirection()); Math.random = save; }
{ const a = v4(), m = m4(); add('v4_apply_m4', [a, m], [], a.clone().applyMatrix4(m), true); }
{ const r = q(); add('v4_axis_angle_from_quat', [r], [], new V4().setAxisAngleFromQuaternion(r)); }
for (const m of [rot(), new M4().makeRotationX(Math.PI), new M4()]) add('v4_axis_angle_from_m4', [m], [], new V4().setAxisAngleFromRotationMatrix(m));

ORD.forEach((o, i) => { const e = v3(); add('quat_from_euler', [e], [i], new Q().setFromEuler(new E(e.x, e.y, e.z, o))); });
{ const ax = v3().normalize(); add('quat_from_axis_angle', [ax], [0.9], new Q().setFromAxisAngle(ax, 0.9)); }
for (const m of [rot(), new M4().makeRotationX(3), new M4().makeRotationY(3), new M4().makeRotationZ(3)]) add('quat_from_m4', [m], [], new Q().setFromRotationMatrix(m), true);
{ const a = v3().normalize(), b = v3().normalize(); add('quat_from_unit_vectors', [a, b], [], new Q().setFromUnitVectors(a, b), true);
  add('quat_from_unit_vectors', [a, a.clone().negate()], [], new Q().setFromUnitVectors(a, a.clone().negate()), true); }
{ const a = q(), b = q(); add('quat_angle_to', [a, b], [], a.angleTo(b)); add('quat_rotate_towards', [a, b], [0.2], a.clone().rotateTowards(b, 0.2));
  add('quat_conjugate', [a], [], a.clone().conjugate(), true); add('quat_normalize', [new Q(1, 2, 3, 4)], [], new Q(1, 2, 3, 4).normalize(), true);
  add('quat_multiply', [a, b], [], a.clone().multiply(b), true); add('quat_slerp', [a, b], [0.3], a.clone().slerp(b, 0.3));
  add('quat_slerp', [a, a], [0.3], a.clone().slerp(a, 0.3), true);
  const d = [0, 0, 0, 0]; Q.slerpFlat(d, 0, flat(a), 0, flat(b), 0, 0.3); add('quat_slerp_flat', [a, b], [0.3], [d]); }
{ const r = [0.1, 0.6, 0.35]; let k = 0; const save = Math.random; Math.random = () => r[k++]; add('quat_random', [], r, new Q().random()); Math.random = save; }

ORD.forEach((o, i) => { for (const m of [rot(), new M4().makeRotationFromEuler(new E(Math.PI / 2, Math.PI / 2, 0.2, o))]) add('euler_from_m4', [m], [i], [new E().setFromRotationMatrix(m, o).toArray().slice(0, 3)]); });
ORD.forEach((o, i) => { const r = q(); add('euler_from_quat', [r], [i], [new E().setFromQuaternion(r, o).toArray().slice(0, 3)]); });
{ const e = v3(); add('euler_reorder', [e], [0, 3], [new E(e.x, e.y, e.z, 'XYZ').reorder('ZYX').toArray().slice(0, 3)]); }

{ const a = m3(), b = m3(); add('m3_multiply', [a, b], [], a.clone().multiply(b), true); add('m3_multiply_scalar', [a], [1.5], a.clone().multiplyScalar(1.5), true);
  add('m3_determinant', [a], [], a.determinant(), true); add('m3_invert', [a], [], a.clone().invert(), true); add('m3_invert', [new M3().set(1, 2, 3, 2, 4, 6, 0, 0, 1)], [], new M3().set(1, 2, 3, 2, 4, 6, 0, 0, 1).invert(), true);
  add('m3_transpose', [a], [], a.clone().transpose(), true);
  add('m3_scale', [a], [2, 3], a.clone().scale(2, 3), true); add('m3_rotate', [a], [0.4], a.clone().rotate(0.4)); add('m3_translate', [a], [2, -1], a.clone().translate(2, -1), true); }
{ const m = m4(); add('m3_from_m4', [m], [], new M3().setFromMatrix4(m), true); add('m3_normal_matrix', [m], [], new M3().getNormalMatrix(m), true); }
add('m3_uv_transform', [], [0.1, 0.2, 2, 3, 0.5, 0.5, 0.5], new M3().setUvTransform(0.1, 0.2, 2, 3, 0.5, 0.5, 0.5));
add('m3_make_rotation', [], [0.6], new M3().makeRotation(0.6));

{ const a = m4(), b = m4(); add('m4_multiply', [a, b], [], a.clone().multiply(b), true); add('m4_multiply_scalar', [a], [0.5], a.clone().multiplyScalar(0.5), true);
  add('m4_determinant', [a], [], a.determinant(), true); add('m4_invert', [a], [], a.clone().invert(), true); add('m4_invert', [new M4().makeScale(1, 0, 1)], [], new M4().makeScale(1, 0, 1).invert(), true);
  add('m4_extract_rotation', [a], [], new M4().extractRotation(a), true); const v = v3(); add('m4_scale', [a, v], [], a.clone().scale(v), true);
  add('m4_max_scale_on_axis', [a], [], a.getMaxScaleOnAxis(), true); }
{ const p = v3(), r = q(), s = v3(); add('m4_compose', [p, r, s], [], new M4().compose(p, r, s), true);
  const m = new M4().compose(p, r, s), P = new V3(), R = new Q(), S = new V3(); m.decompose(P, R, S); add('m4_decompose', [m], [], [P, R, S], true);
  add('m4_from_quat', [r], [], new M4().makeRotationFromQuaternion(r), true); }
ORD.forEach((o, i) => { const e = v3(); add('m4_from_euler', [e], [i], new M4().makeRotationFromEuler(new E(e.x, e.y, e.z, o))); });
for (const [eye, tgt, up] of [[v3(), v3(), v3()], [new V3(0, 0, 0), new V3(0, 0, 0), new V3(0, 1, 0)], [new V3(0, 0, 1), new V3(), new V3(0, 0, 1)]])
  add('m4_look_at', [eye, tgt, up], [], new M4().lookAt(eye, tgt, up), true);
add('m4_make_rotation_x', [], [0.3], new M4().makeRotationX(0.3)); add('m4_make_rotation_y', [], [0.3], new M4().makeRotationY(0.3));
add('m4_make_rotation_z', [], [0.3], new M4().makeRotationZ(0.3));
{ const ax = v3().normalize(); add('m4_make_rotation_axis', [ax], [0.8], new M4().makeRotationAxis(ax, 0.8)); }
add('m4_make_perspective', [], [-1, 1.5, 1, -0.5, 0.1, 100], new M4().makePerspective(-1, 1.5, 1, -0.5, 0.1, 100), true);
add('m4_make_orthographic', [], [-1, 1.5, 1, -0.5, 0.1, 100], new M4().makeOrthographic(-1, 1.5, 1, -0.5, 0.1, 100), true);
{ const f = 1 / Math.tan(50 * 0.5 * Math.PI / 180); add('m4_make_perspective_fov', [], [50, 1.5, 0.1, 100], new M4().set(f / 1.5, 0, 0, 0, 0, f, 0, 0, 0, 0, 100.1 / -99.9, 20 / -99.9, 0, 0, -1, 0)); }

for (const [name, f, p, exact = true] of [
  ['mathutils_clamp', MU.clamp, [3, 0, 2]], ['mathutils_euclidean_modulo', MU.euclideanModulo, [-7.5, 3]],
  ['mathutils_map_linear', MU.mapLinear, [0.3, 0, 1, 10, 20]], ['mathutils_inverse_lerp', MU.inverseLerp, [2, 6, 3]],
  ['mathutils_lerp', MU.lerp, [2, 6, 0.3]], ['mathutils_damp', MU.damp, [2, 6, 4, 0.016], false], ['mathutils_pingpong', MU.pingpong, [3.7, 1.5]],
  ['mathutils_smoothstep', MU.smoothstep, [0.3, 0.1, 0.9]], ['mathutils_smootherstep', MU.smootherstep, [0.3, 0.1, 0.9]],
  ['mathutils_deg_to_rad', MU.degToRad, [37]], ['mathutils_rad_to_deg', MU.radToDeg, [0.7]],
  ['mathutils_is_power_of_two', (v) => +MU.isPowerOfTwo(v), [64]], ['mathutils_ceil_power_of_two', MU.ceilPowerOfTwo, [100], false],
  ['mathutils_floor_power_of_two', MU.floorPowerOfTwo, [100], false],
  ['mathutils_seeded_random', MU.seededRandom, [42]], ['mathutils_normalize', (v) => MU.normalize(v, new Uint8Array(1)), [0.5, 3]],
  ['mathutils_denormalize', (v) => MU.denormalize(v, new Int8Array(1)), [-128, 6]],
]) add(name, [], p, f(...p), exact);
{ const r = [0.42]; let k = 0; const save = Math.random; Math.random = () => r[k++];
  add('mathutils_rand_int', [], [3, 9, 0.42], MU.randInt(3, 9), true); k = 0; add('mathutils_rand_float', [], [3, 9, 0.42], MU.randFloat(3, 9), true);
  k = 0; add('mathutils_rand_float_spread', [], [4, 0.42], MU.randFloatSpread(4), true); Math.random = save; }
['XYX', 'YZY', 'ZXZ', 'XZX', 'YXY', 'ZYZ'].forEach((o, i) => { const r = new Q(); MU.setQuaternionFromProperEuler(r, 0.3, 0.5, 0.7, o); add('mathutils_quat_from_proper_euler', [], [0.3, 0.5, 0.7, i], r); });

const num = (x) => (Number.isNaN(x) ? 'f64::NAN' : x === Infinity ? 'f64::INFINITY' : x === -Infinity ? 'f64::NEG_INFINITY' : Object.is(x, -0) ? '-0.0' : Number.isInteger(x) ? `${x}.0` : `${x}`);
const arr = (a) => `&[${a.map(num).join(', ')}]`;
const out = `// Generated by web/scripts/gen-math-fixtures.mjs from three.js r${T.REVISION}; do not edit.
// (kernel, scratch inputs, scalar params, outputs, exact)
pub(super) const CASES: &[(&str, &[f64], &[f64], &[f64], bool)] = &[
${cases.map(([n, s, p, o, e]) => `    ("${n}", ${arr(s)}, ${arr(p)}, ${arr(o)}, ${e}),`).join('\n')}
];
`;
writeFileSync(join(repo, 'src/three_shim/math/fixtures.rs'), out);
console.log(`${cases.length} cases`);
