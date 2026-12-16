#!/usr/bin/env python3
"""Print the `cargo test` target arguments for one CI shard of a package.

    scripts/ci-test-shard.py threers 2 4     # shard 2 of 4 (1-based)
    scripts/test-no-skips.py -p threers --release $(scripts/ci-test-shard.py threers 2 4)

Every `[[test]]` target cargo would run with the package's default features is
dealt out, the slowest first, each to the shard with the least time so far
(times from `scripts/ci-test-times.txt`, seconds on CI's llvmpipe; a target not
listed there counts as 30 s). Shard 1 also takes the library's unit tests.

Targets named in `scripts/ci-test-exclude.txt` are left out of every shard: the
long render-quality comparisons, which software Vulkan takes minutes over and
which docs/releasing.md's local pass runs on a GPU.

`--list` prints each shard's targets and estimated time instead.
"""

import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).parent
DEFAULT_SECONDS = 30.0


def read_table(name):
    """`target value` lines; `#` comments and blank lines ignored."""
    path = HERE / name
    rows = {}
    if path.exists():
        for line in path.read_text().splitlines():
            line = line.split("#", 1)[0].strip()
            if line:
                key, _, value = line.partition(" ")
                rows[key] = value.strip()
    return rows


def default_targets(package):
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"], text=True))
    pkg = next(p for p in meta["packages"] if p["name"] == package)
    # The features `default` turns on, through the features they turn on.
    features = pkg["features"]
    enabled, todo = set(), ["default"]
    while todo:
        f = todo.pop()
        if f in enabled or f not in features:
            continue
        enabled.add(f)
        todo += [x for x in features[f] if "/" not in x and not x.startswith("dep:")]
    return sorted(
        t["name"] for t in pkg["targets"]
        if "test" in t["kind"] and set(t.get("required-features", [])) <= enabled
    )


def shards(package, count):
    excluded = read_table("ci-test-exclude.txt")
    times = {k: float(v) for k, v in read_table("ci-test-times.txt").items()}
    targets = [t for t in default_targets(package) if t not in excluded]
    unknown = [t for t in excluded if t not in default_targets(package)]
    if unknown:
        sys.exit(f"ci-test-exclude.txt names targets that do not exist: {', '.join(unknown)}")
    load = [0.0] * count
    dealt = [[] for _ in range(count)]
    load[0] += times.get("lib", DEFAULT_SECONDS)
    for t in sorted(targets, key=lambda t: -times.get(t, DEFAULT_SECONDS)):
        i = load.index(min(load))
        dealt[i].append(t)
        load[i] += times.get(t, DEFAULT_SECONDS)
    return dealt, load


def main(args):
    if args[:1] == ["--list"]:
        package, count = args[1], int(args[2])
        dealt, load = shards(package, count)
        for i, (ts, s) in enumerate(zip(dealt, load), 1):
            print(f"shard {i}: {len(ts) + (i == 1)} targets, ~{s / 60:.0f} min")
        return 0
    package, shard, count = args[0], int(args[1]), int(args[2])
    if not 1 <= shard <= count:
        sys.exit(f"shard {shard} is not in 1..{count}")
    dealt, _ = shards(package, count)
    out = ["--lib"] if shard == 1 else []
    for t in sorted(dealt[shard - 1]):
        out += ["--test", t]
    print(" ".join(out))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
