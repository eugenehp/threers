#!/usr/bin/env node
// Audit web/threejs-shim.js for code that is not glue.
//
// The shim's JS is meant to be glue over the wasm: argument marshalling, field
// copies and isX dispatch, with every computation in Rust. This parses the
// shim and, per class method and per top-level function, counts what the
// design names as not glue:
//
//   arith   arithmetic on values (+ - * / % ** and their compound assignments,
//           ++ / --, unary minus) — not index offsets: arithmetic inside a
//           computed member (`a[i * 3 + 1]`), a for-loop header, an offset
//           argument (subarray / slice / copyWithin / fromArray / toArray /
//           fromBufferAttribute) or a typed array's length is allowed
//   loop    loops, other than copy loops into or out of arrays (every
//           statement an `=` with a computed member on one side, or a push)
//           and marshalling loops: a `for` with `// glue: marshal` on its
//           first line whose body is only calls, assignments, declarations
//           and such marked loops, with no arithmetic at all; callbacks passed
//           to forEach / map / filter / reduce / some / every, as loop bodies,
//           unless marked the same way and as clean (they may also return a
//           call, a `new`, an `=` or a read); and a function or method that
//           calls itself (`f(…)` in f, `this.m(…)` in m), recursion standing
//           in for a loop
//   string  split / match / replace / parseInt / parseFloat, regex literals,
//           RegExp, and `+` with a string literal
//   math    Math.* calls
//   chain   switch statements and if / ?: chains (two or more tests) whose
//           tests are not all isX dispatch (`a.isFoo`, `a instanceof Foo`,
//           `Array.isArray(a)`, and their negations and conjunctions)
//   table   object or array literals of four or more literal entries
//
// Throw statements, `new …Error(…)` and console.* calls are not counted: an
// error message is not computation.
//
// A class is flagged when any of its methods is. Exits 1 when a class or
// function is flagged that the allowlist (check-shim-glue.allow.json, JSON
// {"ClassOrFunction": "reason"}; a "Class.method" key allows one method)
// does not cover.
//
//   node web/scripts/check-shim-glue.mjs                 every flagged unit
//   node web/scripts/check-shim-glue.mjs --class Vector3 one class, every method
//   node web/scripts/check-shim-glue.mjs --allow FILE    another allowlist

import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';

const web = join(dirname(fileURLToPath(import.meta.url)), '..');
const acorn = createRequire(join(web, 'package.json'))('acorn');

const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
};
const onlyClass = opt('--class');
const shimPath = opt('--shim') ?? join(web, 'threejs-shim.js');
const allowPath = opt('--allow') ?? join(web, 'scripts/check-shim-glue.allow.json');

const src = readFileSync(shimPath, 'utf8');
const allow = JSON.parse(readFileSync(allowPath, 'utf8'));
const marked = new Set(); // lines with a `// glue: marshal` comment
const ast = acorn.parse(src, {
  ecmaVersion: 'latest', sourceType: 'module', locations: true,
  onComment: (block, text, start, end, from) => { if (/^\s*glue: marshal\b/.test(text)) marked.add(from.line); },
});

const KINDS = ['arith', 'loop', 'string', 'math', 'chain', 'table'];
const ARITH = new Set(['+', '-', '*', '/', '%', '**']);
const COMPOUND = new Set(['+=', '-=', '*=', '/=', '%=', '**=']);
const STRING_METHODS = new Set(['split', 'match', 'matchAll', 'replace', 'replaceAll', 'parseInt', 'parseFloat']);
const ITER_METHODS = new Set(['forEach', 'map', 'filter', 'reduce', 'some', 'every']);
const OFFSET_METHODS =new Set(['subarray', 'slice', 'copyWithin', 'fromArray', 'toArray', 'fromBufferAttribute']);
const TYPED_ARRAYS = new Set(['Float32Array', 'Float64Array', 'Int8Array', 'Int16Array', 'Int32Array',
  'Uint8Array', 'Uint8ClampedArray', 'Uint16Array', 'Uint32Array', 'BigInt64Array', 'BigUint64Array', 'Array']);

const unwrap = (n) => (n?.type === 'ChainExpression' ? n.expression : n);
const isStringLit = (n) => (n.type === 'Literal' && typeof n.value === 'string') || n.type === 'TemplateLiteral';
const isComputed = (n) => { n = unwrap(n); return n?.type === 'MemberExpression' && n.computed; };

/// `a.isFoo`, `a instanceof Foo`, `Array.isArray(a)`, negated or joined by && / ||.
function isDispatchTest(t) {
  t = unwrap(t);
  if (!t) return false;
  if (t.type === 'UnaryExpression' && t.operator === '!') return isDispatchTest(t.argument);
  if (t.type === 'LogicalExpression') return isDispatchTest(t.left) && isDispatchTest(t.right);
  if (t.type === 'BinaryExpression' && t.operator === 'instanceof') return true;
  if (t.type === 'MemberExpression' && !t.computed) return /^is[A-Z]/.test(t.property.name);
  if (t.type === 'CallExpression') {
    const c = unwrap(t.callee);
    return c.type === 'MemberExpression' && !c.computed && /^is[A-Z]/.test(c.property.name);
  }
  return false;
}

/// An array / object literal whose entries are all literals (or such literals).
function literalEntries(n) {
  if (!n) return false;
  if (n.type === 'Literal') return true;
  if (n.type === 'TemplateLiteral') return n.expressions.length === 0;
  if (n.type === 'UnaryExpression' && n.operator === '-') return n.argument.type === 'Literal';
  if (n.type === 'ArrayExpression') return n.elements.every(literalEntries);
  if (n.type === 'ObjectExpression') return n.properties.every((p) => p.type === 'Property' && literalEntries(p.value));
  return false;
}
const isTable = (n) => {
  const len = n.type === 'ArrayExpression' ? n.elements.length : n.properties.length;
  return len >= 4 && literalEntries(n);
};

/// Every statement a copy into or out of an array.
function isCopyLoop(body) {
  const stmts = body.type === 'BlockStatement' ? body.body : [body];
  if (!stmts.length) return false;
  return stmts.every((s) => {
    if (s.type === 'VariableDeclaration') return s.declarations.every((d) => isComputed(d.init));
    if (s.type !== 'ExpressionStatement') return false;
    const e = unwrap(s.expression);
    if (e.type === 'AssignmentExpression') return e.operator === '=' && (isComputed(e.left) || isComputed(e.right));
    if (e.type === 'CallExpression') {
      const c = unwrap(e.callee);
      return c.type === 'MemberExpression' && !c.computed && c.property.name === 'push';
    }
    return false;
  });
}

/// Any arithmetic in `n`, index offsets included; nested loop headers are skipped.
function hasArith(n) {
  if (!n || typeof n.type !== 'string') return false;
  if (n.type === 'BinaryExpression' && ARITH.has(n.operator)) return true;
  if (n.type === 'AssignmentExpression' && COMPOUND.has(n.operator)) return true;
  if (n.type === 'UpdateExpression') return true;
  if (n.type === 'UnaryExpression' && n.operator === '-' && n.argument.type !== 'Literal') return true;
  if (n.type === 'ForStatement') return hasArith(n.body);
  return Object.keys(n).some((key) => {
    if (key === 'loc' || key === 'type') return false;
    const v = n[key];
    return Array.isArray(v) ? v.some(hasArith) : hasArith(v);
  });
}

/// A `for` loop marked `// glue: marshal` on its first line whose body is
/// only calls, assignments and declarations (or such marked loops), with no
/// arithmetic: marshalling a list across to or back from the wasm.
function isMarshalLoop(n) {
  if (!['ForStatement', 'ForOfStatement', 'ForInStatement'].includes(n.type) || !marked.has(n.loc.start.line)) return false;
  const stmts = n.body.type === 'BlockStatement' ? n.body.body : [n.body];
  const ok = stmts.every((s) => {
    if (s.type === 'VariableDeclaration') return true;
    if (s.type === 'ExpressionStatement') {
      const e = unwrap(s.expression);
      return e.type === 'CallExpression' || (e.type === 'AssignmentExpression' && e.operator === '=');
    }
    return isMarshalLoop(s);
  });
  return ok && !hasArith(n.body);
}

/// A value a marshalling callback may return: a call, a `new`, an `=`, a read.
function isMarshalValue(e) {
  e = unwrap(e);
  if (!e) return true;
  if (e.type === 'AssignmentExpression') return e.operator === '=';
  return ['CallExpression', 'NewExpression', 'MemberExpression', 'Identifier'].includes(e.type);
}

/// A callback to forEach / map / … marked `// glue: marshal` (on the call's
/// first line or the callback's) whose body is what a marshal loop's may be,
/// or returns a call, a `new`, an `=` or a read, with no arithmetic.
function isMarshalCallback(call, fn) {
  if (!marked.has(call.loc.start.line) && !marked.has(fn.loc.start.line)) return false;
  if (fn.body.type !== 'BlockStatement') return isMarshalValue(fn.body) && !hasArith(fn.body);
  const ok = fn.body.body.every((s) => {
    if (s.type === 'VariableDeclaration') return true;
    if (s.type === 'ExpressionStatement') {
      const e = unwrap(s.expression);
      return e.type === 'CallExpression' || (e.type === 'AssignmentExpression' && e.operator === '=');
    }
    if (s.type === 'ReturnStatement') return isMarshalValue(s.argument);
    return isMarshalLoop(s);
  });
  return ok && !hasArith(fn.body);
}

/// What in `fn` is not glue: counts per kind, and the first lines of each.
/// `self`: the function's own name, or `this.name` for a method — a call to
/// it is recursion standing in for a loop.
function audit(fn, self) {
  const selfMethod = self?.startsWith('this.') ? self.slice(5) : undefined;
  const isSelfCall = (c) => (selfMethod
    ? c.type === 'MemberExpression' && !c.computed && c.object.type === 'ThisExpression' && c.property.name === selfMethod
    : c.type === 'Identifier' && c.name === self);
  const counts = Object.fromEntries(KINDS.map((k) => [k, 0]));
  const lines = Object.fromEntries(KINDS.map((k) => [k, []]));
  const hit = (kind, node) => {
    counts[kind]++;
    if (lines[kind].length < 3) lines[kind].push(node.loc.start.line);
  };

  // `index`: inside an index offset, where arithmetic is allowed.
  // `elseOf`: an if / ?: that is the else branch of a chain already judged.
  // `inTable`: inside a literal table already counted.
  function walk(n, ctx) {
    if (!n || typeof n.type !== 'string') return;
    switch (n.type) {
      case 'BinaryExpression':
        if (ARITH.has(n.operator)) {
          if (n.operator === '+' && (isStringLit(n.left) || isStringLit(n.right))) hit('string', n);
          else if (!ctx.index) hit('arith', n);
        }
        break;
      case 'AssignmentExpression':
        if (COMPOUND.has(n.operator)) {
          if (n.operator === '+=' && isStringLit(n.right)) hit('string', n);
          else if (!ctx.index) hit('arith', n);
        }
        break;
      case 'UpdateExpression':
        if (!ctx.index) hit('arith', n);
        break;
      case 'UnaryExpression':
        if (n.operator === '-' && n.argument.type !== 'Literal' && n.argument.name !== 'Infinity' && !ctx.index) hit('arith', n);
        break;
      case 'Literal':
        if (n.regex) hit('string', n);
        break;
      case 'MemberExpression':
        walk(n.object, ctx);
        walk(n.property, n.computed ? { ...ctx, index: true, elseOf: false } : ctx);
        return;
      case 'ThrowStatement':
        return; // building an error message is not computation
      case 'CallExpression':
      case 'NewExpression': {
        const c = unwrap(n.callee);
        if (c.type === 'Identifier' && /Error$/.test(c.name)) return;
        if (c.type === 'MemberExpression' && c.object.type === 'Identifier' && c.object.name === 'console') return;
        let offsets = false;
        if (isSelfCall(c)) hit('loop', n);
        if (n.type === 'CallExpression' && c.type === 'MemberExpression' && !c.computed && ITER_METHODS.has(c.property.name)
            && isFn(n.arguments[0]) && !isMarshalCallback(n, n.arguments[0])) hit('loop', n);
        if (c.type === 'Identifier') {
          if (c.name === 'parseInt' || c.name === 'parseFloat' || c.name === 'RegExp') hit('string', n);
          if (n.type === 'NewExpression' && TYPED_ARRAYS.has(c.name)) offsets = true;
        } else if (c.type === 'MemberExpression' && !c.computed) {
          const name = c.property.name;
          if (c.object.type === 'Identifier' && c.object.name === 'Math') hit('math', n);
          else if (STRING_METHODS.has(name)) hit('string', n);
          if (OFFSET_METHODS.has(name)) offsets = true;
        }
        walk(n.callee, ctx);
        for (const a of n.arguments) walk(a, offsets ? { ...ctx, index: true } : ctx);
        return;
      }
      case 'ForStatement':
        if (!isCopyLoop(n.body) && !isMarshalLoop(n)) hit('loop', n);
        for (const h of [n.init, n.test, n.update]) walk(h, { ...ctx, index: true });
        walk(n.body, ctx);
        return;
      case 'ForInStatement':
      case 'ForOfStatement':
        if (!isCopyLoop(n.body) && !isMarshalLoop(n)) hit('loop', n);
        break;
      case 'WhileStatement':
      case 'DoWhileStatement':
        if (!isCopyLoop(n.body)) hit('loop', n);
        break;
      case 'SwitchStatement':
        if (!n.cases.every((k) => !k.test || isDispatchTest(k.test))) hit('chain', n);
        break;
      case 'IfStatement':
      case 'ConditionalExpression': {
        if (!ctx.elseOf) {
          const tests = [];
          for (let e = n; e && e.type === n.type; e = e.alternate) tests.push(e.test);
          if (tests.length >= 2 && !tests.every(isDispatchTest)) hit('chain', n);
        }
        walk(n.test, { ...ctx, elseOf: false });
        walk(n.consequent, { ...ctx, elseOf: false });
        walk(n.alternate, { ...ctx, elseOf: n.alternate?.type === n.type });
        return;
      }
      case 'ArrayExpression':
      case 'ObjectExpression':
        if (!ctx.inTable && isTable(n)) { hit('table', n); ctx = { ...ctx, inTable: true }; }
        break;
    }
    const inner = { ...ctx, elseOf: false };
    for (const key of Object.keys(n)) {
      if (key === 'loc' || key === 'type') continue;
      const v = n[key];
      if (Array.isArray(v)) for (const c of v) walk(c, inner);
      else if (v && typeof v.type === 'string') walk(v, inner);
    }
  }
  walk(fn, { index: false, elseOf: false, inTable: false });
  return { counts, lines, total: KINDS.reduce((s, k) => s + counts[k], 0) };
}

// ---- units: classes (and objects of methods) with their methods, top-level functions ----
const units = []; // { name, kind: 'class' | 'function', line, methods: [{ name, line, node }] }
const byName = new Map();
function unit(name, kind, line) {
  let u = byName.get(name);
  if (!u) { u = { name, kind, line, methods: [] }; byName.set(name, u); units.push(u); }
  return u;
}
const isFn = (n) => n && (n.type === 'FunctionExpression' || n.type === 'ArrowFunctionExpression');
const keyName = (k) => (k.type === 'Identifier' ? k.name : k.type === 'Literal' ? String(k.value) : k.type === 'PrivateIdentifier' ? `#${k.name}` : '[computed]');

function addClass(name, cls) {
  const u = unit(name, 'class', cls.loc.start.line);
  for (const m of cls.body.body) {
    if (m.type === 'MethodDefinition') {
      const pre = (m.static ? 'static ' : '') + (m.kind === 'get' || m.kind === 'set' ? `${m.kind} ` : '');
      const self = m.kind === 'method' && !m.computed ? `this.${keyName(m.key)}` : undefined;
      u.methods.push({ name: pre + keyName(m.key), line: m.loc.start.line, node: m.value, self });
    } else if (m.type === 'PropertyDefinition' && m.value) {
      u.methods.push({ name: `${m.static ? 'static ' : ''}${keyName(m.key)} =`, line: m.loc.start.line, node: m.value });
    } else if (m.type === 'StaticBlock') {
      u.methods.push({ name: 'static {}', line: m.loc.start.line, node: m });
    }
  }
}

for (let s of ast.body) {
  if (s.type === 'ExportNamedDeclaration' || s.type === 'ExportDefaultDeclaration') s = s.declaration;
  if (!s) continue;
  if (s.type === 'ClassDeclaration') addClass(s.id.name, s);
  else if (s.type === 'FunctionDeclaration') unit(s.id.name, 'function', s.loc.start.line).methods.push({ name: s.id.name, line: s.loc.start.line, node: s, self: s.id.name });
  else if (s.type === 'VariableDeclaration') {
    for (const d of s.declarations) {
      if (d.id.type !== 'Identifier' || !d.init) continue;
      const name = d.id.name;
      if (isFn(d.init)) unit(name, 'function', d.loc.start.line).methods.push({ name, line: d.loc.start.line, node: d.init, self: name });
      else if (d.init.type === 'ClassExpression') addClass(name, d.init);
      else if (d.init.type === 'ObjectExpression') {
        const fns = d.init.properties.filter((p) => p.type === 'Property' && isFn(p.value));
        if (!fns.length) continue;
        const u = unit(name, 'class', d.loc.start.line);
        for (const p of fns) u.methods.push({ name: keyName(p.key), line: p.loc.start.line, node: p.value, self: `this.${keyName(p.key)}` });
      }
    }
  } else if (s.type === 'ExpressionStatement') {
    // `X.prototype.name = function …`
    const e = s.expression;
    const l = e.type === 'AssignmentExpression' ? e.left : null;
    if (l?.type === 'MemberExpression' && isFn(e.right) && l.object.type === 'MemberExpression'
        && l.object.property.name === 'prototype' && l.object.object.type === 'Identifier') {
      unit(l.object.object.name, 'class', s.loc.start.line).methods.push({ name: keyName(l.property), line: s.loc.start.line, node: e.right, self: `this.${keyName(l.property)}` });
    }
  }
}

// ---- report ----
const fmt = (c) => KINDS.filter((k) => c[k]).map((k) => `${k} ${c[k]}`).join('  ');
const allowed = (u, m) => (u.name in allow) || (u.kind === 'class' && `${u.name}.${m.name}` in allow);
let shown = units;
if (onlyClass) {
  shown = units.filter((u) => u.name === onlyClass);
  if (!shown.length) { console.error(`check-shim-glue: no class or function ${onlyClass} in ${shimPath}`); process.exit(2); }
}

const failing = [];
const totals = Object.fromEntries(KINDS.map((k) => [k, 0]));
let flaggedUnits = 0, flaggedMethods = 0, methodCount = 0;
const fnLines = [];
for (const u of shown) {
  const rows = u.methods.map((m) => ({ m, r: audit(m.node, m.self) }));
  const flagged = rows.filter(({ r }) => r.total);
  methodCount += rows.length;
  if (!flagged.length && !onlyClass) continue;
  const sum = Object.fromEntries(KINDS.map((k) => [k, flagged.reduce((s, { r }) => s + r.counts[k], 0)]));
  for (const k of KINDS) totals[k] += sum[k];
  if (flagged.length) flaggedUnits++;
  flaggedMethods += flagged.length;
  const open = flagged.filter(({ m }) => !allowed(u, m));
  if (open.length) failing.push(u.name);
  const tag = u.name in allow ? `  [allowed: ${allow[u.name]}]` : open.length ? '' : flagged.length ? '  [allowed]' : '';
  if (u.kind === 'function' && !onlyClass) {
    const { r } = flagged[0];
    fnLines.push(`  ${u.name.padEnd(36)} L${String(u.line).padEnd(6)} ${fmt(r.counts)}${tag}`);
    continue;
  }
  console.log(`${u.kind === 'class' ? 'class' : 'function'} ${u.name} (L${u.line}): ${flagged.length}/${rows.length} methods flagged  ${fmt(sum)}${tag}`);
  for (const { m, r } of onlyClass ? rows : flagged) {
    const mtag = !(u.name in allow) && `${u.name}.${m.name}` in allow ? `  [allowed: ${allow[`${u.name}.${m.name}`]}]` : '';
    const where = KINDS.filter((k) => r.lines[k].length).map((k) => `${k}@${r.lines[k].join(',')}`).join(' ');
    console.log(`  ${m.name.padEnd(34)} L${String(m.line).padEnd(6)} ${r.total ? fmt(r.counts) : 'glue'}${mtag}${where ? `   (${where})` : ''}`);
  }
}
if (fnLines.length) {
  console.log(`top-level functions: ${fnLines.length} flagged`);
  for (const l of fnLines) console.log(l);
}
console.log(`\n${flaggedUnits} classes/functions flagged (${flaggedMethods} of ${methodCount} methods)  ${fmt(totals)}`);
const unallowed = failing.length;
console.log(unallowed ? `${unallowed} not allowlisted: ${failing.join(', ')}` : 'all flagged units are allowlisted');
process.exit(unallowed ? 1 : 0);
