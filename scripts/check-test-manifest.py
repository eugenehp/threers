#!/usr/bin/env python3
"""Fail when a test target's features and its file disagree.

Two ways a test target goes wrong without anything failing:

- **It runs nothing and passes.** A file whose inner `#![cfg(feature = "x")]`
  asks for a feature its `[[test]]` entry does not require compiles to an
  empty binary whenever "x" is off, and `cargo test` prints `ok` for zero
  tests.
- **It breaks every build that is not its own.** A file that uses
  feature-gated items with no `[[test]]` entry at all is built by a plain
  `cargo test`, which then fails to compile.

The first is checked here by comparing each file's inner `cfg` features with
its entry's `required-features`. The second only a compile can find, and
`cargo check --all-targets` in CI is that compile; this names the unregistered
files that carry an inner `cfg`, which is where it usually starts.

    scripts/check-test-manifest.py            # the threers package
    scripts/check-test-manifest.py crates/x   # another package
"""

import re
import sys
import tomllib
from pathlib import Path

root = Path(sys.argv[1] if len(sys.argv) > 1 else ".")
manifest = tomllib.loads((root / "Cargo.toml").read_text())
features = manifest.get("features", {})


def implied(names):
    """The features `names` turn on, transitively (dependency features skipped)."""
    out, todo = set(), list(names)
    while todo:
        f = todo.pop()
        if f in out or "/" in f or f.startswith("dep:"):
            continue
        out.add(f)
        todo.extend(features.get(f, []))
    return out


entries = {}
for t in manifest.get("test", []):
    path = t.get("path", f"tests/{t['name']}.rs")
    entries[Path(path).as_posix()] = t

cfg_re = re.compile(r"^\s*#!\[cfg\((.*)\)\]", re.M)
feat_re = re.compile(r'feature\s*=\s*"([^"]+)"')
problems = []
for f in sorted((root / "tests").glob("*.rs")):
    rel = f.relative_to(root).as_posix()
    text = f.read_text(errors="replace")
    inner = cfg_re.findall(text)
    # `not(...)`, `any(...)` and target conditions are not "needs feature x";
    # only plain `feature = "x"` and `all(feature = ...)` are.
    wanted = set()
    for c in inner:
        if re.search(r"\b(not|any)\s*\(", c):
            continue
        wanted |= set(feat_re.findall(c))
    entry = entries.get(rel)
    if entry is None:
        if wanted:
            problems.append(
                f"{rel}: inner cfg needs {sorted(wanted)} but there is no [[test]] entry; "
                f"add one with required-features = {sorted(wanted)}"
            )
        continue
    have = implied(entry.get("required-features", []))
    missing = wanted - have
    if missing:
        problems.append(
            f"{rel}: inner cfg needs {sorted(missing)} that [[test]] '{entry['name']}' does not "
            f"require, so without them it runs zero tests and passes"
        )

for p in problems:
    print(p)
print(f"{len(problems)} problem(s) in {len(list((root / 'tests').glob('*.rs')))} test files")
sys.exit(1 if problems else 0)
