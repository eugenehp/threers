#!/usr/bin/env python3
"""Writes web/geometry-nodes/catalog.json, the node editor's palette, and
the same catalogue as src/geometry_nodes/catalog.json (the Rust editor's,
inside the published crate, which leaves web/ out), from
the node table in docs/geometry_nodes.md.

Each table row names one or more node types (`Type`), their inputs and
their outputs. `Size X/Y` becomes `Size X` and `Size Y`; a parenthesis
of capitalised words after an input lists its choices. Rows the table
describes in prose rather than as sockets keep what can be read from them.
`src/geometry_nodes/tests.rs` checks every type here evaluates.

    python3 scripts/geometry-nodes-catalog.py
"""
import json
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parent.parent
DOC = ROOT / "docs" / "geometry_nodes.md"
OUT = ROOT / "web" / "geometry-nodes" / "catalog.json"
# The Rust editor's copy: the published crate has no web/.
CRATE_OUT = ROOT / "src" / "geometry_nodes" / "catalog.json"

# Rows the table describes in prose: their sockets as they are.
OVERRIDES = {
    # Its outputs follow its Component input.
    "DomainSize": {"outputs": ["Point Count", "Edge Count", "Face Count", "Face Corner Count", "Spline Count", "Instance Count"], "outputsVary": True},
    "MaterialIndex": {"outputs": ["Material Index"]},
    "CurveTilt": {"outputs": ["Tilt"]},
    "Radius": {"outputs": ["Radius"]},
    "InstanceRotation": {"outputs": ["Rotation"]},
    "InstanceScale": {"outputs": ["Scale"]},
    "Repeat": {"outputs": ["Geometry"]},
    "Simulation": {"outputs": ["Geometry"]},
    "ForEachElement": {"outputs": ["Geometry"]},
    "Group": {"outputs": ["Geometry"]},
    "NamedAttribute": {"inputs": [{"name": "Name", "kind": "value"}], "outputs": ["Attribute"]},
    "Value": {"inputs": [{"name": "Value", "kind": "value"}], "outputs": ["Value"]},
    "Integer": {"inputs": [{"name": "Integer", "kind": "value"}], "outputs": ["Integer"]},
    "Boolean": {"inputs": [{"name": "Boolean", "kind": "value"}], "outputs": ["Boolean"]},
    "Vector": {"inputs": [{"name": "Vector", "kind": "value"}], "outputs": ["Vector"]},
}

# Inputs that carry geometry (or images) rather than values.
GEOMETRY = re.compile(r"^(Geometry|Mesh( \d)?|Curve|Curves|Points|Instance|Instances|Volume|Grid( \d)?|Image|Particles|Target Geometry|Source|Profile Curve|Profile|Foreground|Background|Clones|Collider|Input \d|Points 2|Target|Guide Curves|Previous|Spectrum)$")


def split_top(s):
    """Splits on commas outside parentheses and backticks."""
    out, depth, cur, tick = [], 0, "", False
    for ch in s:
        if ch == "`":
            tick = not tick
        if ch == "(" and not tick:
            depth += 1
        if ch == ")" and not tick:
            depth -= 1
        if ch == "," and depth == 0 and not tick:
            out.append(cur)
            cur = ""
        else:
            cur += ch
    out.append(cur)
    return [x.strip() for x in out if x.strip()]


def expand_slash(name):
    """`Size X/Y` -> [Size X, Size Y]; `Start/End Radius` -> [Start Radius, End Radius]."""
    words = name.split(" ")
    for k, w in enumerate(words):
        if "/" in w and not w.startswith("/"):
            parts = w.split("/")
            return [" ".join(words[:k] + [p] + words[k + 1:]) for p in parts]
    return [name]


def socket(raw):
    """One input or output cell entry -> list of (name, choices)."""
    choices = None
    m = re.match(r"^(.*?)\s*\((.*)\)\s*$", raw)
    name = raw
    if m:
        name = m.group(1).strip()
        inner = m.group(2)
        opts = [o.strip() for o in inner.replace(";", ",").split(",")]
        if opts and all(re.match(r"^[A-Z][A-Za-z0-9 ]*$", o) for o in opts if o) and "`" not in inner:
            choices = [o for o in opts if o]
    name = name.replace("`", "").strip()
    if " / " in name:  # inputs that depend on the mode: `Max Speed / Rest Density`
        return [s for part in name.split(" / ") for s in socket(part)]
    if not name or name.startswith("…") or name.startswith("the ") or " or " in name or len(name) > 40:
        return []
    if not re.match(r"^[A-Z][A-Za-z0-9 /–-]*$", name):
        return []
    if "–" in name:  # Input 2–4
        m = re.match(r"^(.*?)(\d)–(\d)$", name)
        if m:
            return [(f"{m.group(1)}{i}", None) for i in range(int(m.group(2)), int(m.group(3)) + 1)]
    return [(n.strip(), choices) for n in expand_slash(name)]


def main():
    text = DOC.read_text()
    table = text.split("## Nodes", 1)[1].split("\n## ", 1)[0]
    catalog, group, rows_split = [], "", []
    for line in table.splitlines():
        if not line.startswith("| ") or line.startswith("| Group") or line.startswith("|---"):
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) != 4:
            continue
        g, node, ins, outs = cells
        group = g or group
        # `A` / `B` rows: two nodes, their sockets split the same way.
        if re.fullmatch(r"`[A-Za-z0-9]+` / `[A-Za-z0-9]+`", node):
            for n_, i_, o_ in zip(node.split(" / "), ins.split(" / "), outs.split(" / ")):
                rows_split.append((group, n_, i_, o_))
            continue
        rows_split.append((group, node, ins, outs))
    for group, node, ins, outs in rows_split:
        feature = re.search(r"`([a-z-]+)` feature", ins)
        ins = re.sub(r"\s*\(`[a-z-]+` feature\)", "", ins)
        # Types: backticked words starting with a capital, outside any
        # parenthesis that lists aliases.
        main_part = re.sub(r"\(([^)]*)\)", lambda m: m.group(0) if "`" not in m.group(1) else "", node)
        types = re.findall(r"`([A-Z][A-Za-z0-9]*)`", main_part)
        aliases = re.findall(r"`([A-Z][A-Za-z0-9]*)`", node[len(main_part):] if False else "")
        if "`" in node and "(`" in node:
            aliases = re.findall(r"\(([^)]*)\)", node)
            aliases = [a for grp in aliases for a in re.findall(r"`([A-Z][A-Za-z0-9]*)`", grp)]
        inputs = []
        for raw in split_top(ins):
            for name, choices in socket(raw):
                entry = {"name": name, "kind": "geometry" if GEOMETRY.match(name) else "value"}
                if choices:
                    entry["choices"] = choices
                if name in ("Snippet", "Formula"):
                    entry["kind"] = "code"
                inputs.append(entry)
        outputs = [n for raw in split_top(outs) for n, _ in socket(raw)]
        # Field-input rows give one output named after the node.
        for t in types:
            outs_t = outputs or [t]
            entry = {"type": t, "group": group, "inputs": inputs, "outputs": outs_t}
            if feature:
                entry["feature"] = feature.group(1)
            catalog.append(entry)
        for a in aliases:
            catalog.append({"type": a, "group": group, "inputs": inputs, "outputs": outputs or ["Geometry"], "alias": types[0] if types else None})
    for c in catalog:
        c.update(OVERRIDES.get(c["type"], {}))
    seen, unique = set(), []
    for c in catalog:
        if c["type"] not in seen:
            seen.add(c["type"])
            unique.append(c)
    for out in (OUT, CRATE_OUT):
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(unique, indent=1) + "\n")
        print(f"{len(unique)} node types -> {out.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
