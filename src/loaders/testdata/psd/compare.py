#!/usr/bin/env python3
"""Holds what `reads_a_corpus` wrote against psd-tools' reading of the same
files: compare.py CORPUS OUT. Needs psd-tools (and so Pillow and numpy)."""
import os, sys, collections, warnings
warnings.filterwarnings("ignore")
import logging; logging.disable(logging.CRITICAL)
from psd_tools import PSDImage

corpus, out = sys.argv[1], sys.argv[2]
only = next((a for a in sys.argv[3:] if not a.startswith("-")), "")
files, layers = {}, collections.defaultdict(list)
for line in open(os.path.join(out, "list.tsv"), encoding="utf-8"):
    f = line.rstrip("\n").split("\t")
    if f[1] == "layer":
        layers[int(f[0])].append(f[2:])
    else:
        files[int(f[0])] = f[1:]

def worst(a, b, alpha_only_where=None):
    """The largest difference of two byte strings, and how many differ by over 2."""
    if len(a) != len(b):
        return (999, -1)
    w = n = 0
    for i, (x, y) in enumerate(zip(a, b)):
        d = abs(x - y)
        if d > w: w = d
        if d > 2: n += 1
    return (w, n)

def rgba_bytes(img):
    return img.convert("RGBA").tobytes()

tally = collections.Counter()
for n, f in sorted(files.items()):
    state, rel = f[0], f[1]
    if only and only not in rel:
        continue
    try:
        psd = PSDImage.open(os.path.join(corpus, rel))
    except Exception as e:
        tally["theirs fails"] += 1
        print(f"-- {rel}: psd-tools fails ({type(e).__name__}); mine {state}")
        continue
    if state != "ok":
        tally["mine fails"] += 1
        print(f"!! {rel}: mine {state} {f[2] if len(f) > 2 else ''}  [{psd.color_mode} {psd.depth}bit]")
        continue
    notes = []
    w, h, count, has_flat = int(f[2]), int(f[3]), int(f[4]), f[5] == "1"
    if (w, h) != (psd.width, psd.height):
        notes.append(f"size {w}x{h} vs {psd.width}x{psd.height}")
    # The flat picture.
    try:
        theirs = psd.topil(apply_icc=psd.depth == 32)
    except Exception as e:
        theirs = None
    if theirs is not None and has_flat:
        mine = open(os.path.join(out, f"{n}.flat"), "rb").read()
        t = rgba_bytes(theirs)
        # Where it is clear the colour is nobody's.
        m2 = bytearray(mine); t2 = bytearray(t)
        for i in range(3, len(t2), 4):
            if i < len(m2) and t2[i] == 0 and m2[i] == 0:
                m2[i-3:i] = t2[i-3:i]
        if theirs.mode in ("LAB",) or str(psd.color_mode).endswith("LAB"):
            for i in range(3, len(t2), 4):
                if i < len(m2): m2[i] = t2[i]
        d = worst(bytes(m2), bytes(t2))
        lim = 24 if str(psd.color_mode).endswith("LAB") else 6 if psd.depth == 32 else 2
        if d[0] > lim:
            notes.append(f"flat differs max {d[0]} in {d[1]} of {len(t)}")
    elif theirs is not None and not has_flat:
        notes.append("no flat picture read")
    # The layers that hold pixels, from the bottom.
    # Those, and the ones that change what is under them or are a fill.
    KEYS = [b"brit", b"levl", b"curv", b"expA", b"vibA", b"hue ", b"hue2", b"blnc", b"blwh", b"phfl", b"mixr",
            b"clrL", b"nvrt", b"post", b"thrs", b"grdm", b"selc", b"SoCo", b"GdFl", b"PtFl"]
    def changes(l):
        blocks = l._record.tagged_blocks
        return any(k in blocks for k in KEYS)
    def pictured(l):
        return l.has_pixels() and l.width * l.height > 0
    theirs_layers = [l for l in psd.descendants() if l.kind not in ("group", "artboard") and (pictured(l) or changes(l))]
    mine_layers = layers[n]
    if len(theirs_layers) != len(mine_layers):
        notes.append(f"layers {len(mine_layers)} vs {len(theirs_layers)}")
    else:
        for l, t in zip(mine_layers, theirs_layers):
            i = l[0]
            if l[9] != t.name.replace("\t", " ").replace("\n", " ").replace("\r", " "):
                notes.append(f"layer {i} name {l[9]!r} vs {t.name!r}")
            if not pictured(t):
                continue
            if (int(l[1]), int(l[2]), int(l[3]), int(l[4])) != (t.left, t.top, t.width, t.height):
                notes.append(f"layer {i} box")
                continue
            try:
                img = t.topil(apply_icc=psd.depth == 32)
            except Exception:
                img = None
            if img is not None:
                mine = bytearray(open(os.path.join(out, f"{n}.{i}.rgba"), "rb").read())
                tb = bytearray(rgba_bytes(img))
                for k in range(3, len(tb), 4):
                    if k < len(mine) and tb[k] == 0 and mine[k] == 0:
                        mine[k-3:k] = tb[k-3:k]
                if img.mode in ("CMYK", "LAB"):
                    # The other reader drops how clear these are.
                    for k in range(3, len(tb), 4):
                        if k < len(mine): mine[k] = tb[k]
                d = worst(bytes(mine), bytes(tb))
                lim = 24 if img.mode == "LAB" else 6 if psd.depth == 32 else 2
                if d[0] > lim:
                    notes.append(f"layer {i} pixels max {d[0]} in {d[1]}")
            if int(l[6]) != int(t.is_visible()) and int(l[6]) != int(t.visible):
                pass
            if abs(int(float(l[5])) - t.opacity) > 1 and t.parent is psd:
                notes.append(f"layer {i} opacity {l[5]} vs {t.opacity}")
            tm = t.mask
            md = t._record.mask_data
            # A mask that is weakened, or worked out of an outline, is one
            # number here and several there: the flat picture judges those.
            if md is not None and (md.parameters is not None or t.has_vector_mask()):
                tm = None
            has = l[8] != "-"
            if tm is not None and tm.width * tm.height > 0:
                if not has:
                    notes.append(f"layer {i} mask missing")
                else:
                    ml, mt, mw, mh, mo, md = map(int, l[8].split(","))
                    if (ml, mt, mw, mh) != (tm.left, tm.top, tm.width, tm.height):
                        notes.append(f"layer {i} mask box {(ml,mt,mw,mh)} vs {(tm.left,tm.top,tm.width,tm.height)}")
                    else:
                        try:
                            mi = tm.topil()
                        except Exception:
                            mi = None
                        if mi is not None:
                            d = worst(open(os.path.join(out, f"{n}.{i}.mask"), "rb").read(), mi.convert("L").tobytes())
                            if d[0] > 2:
                                notes.append(f"layer {i} mask pixels max {d[0]} in {d[1]}")
                    if mo != tm.background_color:
                        notes.append(f"layer {i} mask outside {mo} vs {tm.background_color}")
    # The layers mixed, against the picture the file keeps.
    if has_flat:
        flat = open(os.path.join(out, f"{n}.flat"), "rb").read()
        mixed = open(os.path.join(out, f"{n}.mixed"), "rb").read()
        if count and len(flat) == len(mixed):
            se = sum((a - b) ** 2 for a, b in zip(flat, mixed))
            rms = (se / len(flat)) ** 0.5
            tally["mixed " + ("close" if rms < 3 else "near" if rms < 12 else "far")] += 1
            if "-v" in sys.argv:
                notes.append(f"mixed rms {rms:.1f}")
    if notes:
        tally["differs"] += 1
        print(f"?? {rel} [{psd.color_mode} {psd.depth}bit]: " + "; ".join(notes[:6]))
    else:
        tally["same"] += 1
print(dict(tally))
