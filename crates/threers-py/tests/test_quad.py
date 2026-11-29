"""Quad geometry and quad view — run after `maturin develop`."""

import struct
import zlib

import pytest

import threers

CORNERS = [-1, 0, -1, 1, 0, -1, 1, 0, 1, -1, 0, 1]


def test_add_quad_adds_an_object():
    scene = threers.Scene()
    assert scene.add_quad(CORNERS, color=0x33AA55) == 0
    pts = [threers.Vector3(0, 0, 0), (1, 0, 0), (1, 1, 0), threers.Vector3(0, 1, 0)]
    assert scene.add_quad(pts, 0xFFFFFF, width_segments=4, height_segments=2) == 1
    assert scene.object_count() == 2


@pytest.mark.parametrize(
    "corners, kwargs, exc, match",
    [
        ([1, 2, 3], {}, ValueError, "12 numbers or 4 points"),
        (CORNERS[:11] + [float("nan")], {}, ValueError, "non-finite"),
        ([0] * 12, {}, ValueError, "degenerate"),
        (CORNERS, {"width_segments": 0}, ValueError, "width_segments"),
        ([(0, 0, 0), (1, 0, 0), "x", (0, 1, 0)], {}, TypeError, "corner 2"),
        (42, {}, TypeError, "sequence"),
    ],
)
def test_add_quad_rejects_bad_input(corners, kwargs, exc, match):
    scene = threers.Scene()
    with pytest.raises(exc, match=match):
        scene.add_quad(corners, **kwargs)
    assert scene.object_count() == 0


def decode_png(data):
    """A small PNG decoder for what `encode_png` writes: non-interlaced, in
    whichever layout holds the pixels smallest — grey (1, 2, 4 or 8 bits),
    grey and alpha, RGB, RGBA, or a palette (with `tRNS`) — back to RGBA8."""
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    off, idat, palette, trns = 8, b"", b"", b""
    while off < len(data):
        (length,) = struct.unpack(">I", data[off : off + 4])
        kind = data[off + 4 : off + 8]
        chunk = data[off + 8 : off + 8 + length]
        if kind == b"IHDR":
            width, height, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", chunk[:13])
            assert interlace == 0
        elif kind == b"PLTE":
            palette = chunk
        elif kind == b"tRNS":
            trns = chunk
        elif kind == b"IDAT":
            idat += chunk
        off += 12 + length
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype]
    bits = depth * channels
    stride = (width * bits + 7) // 8
    bpp = max(1, bits // 8)
    raw = zlib.decompress(idat)
    rows, prev = [], bytearray(stride)
    for y in range(height):
        ft = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)])
        for i in range(stride):
            a = line[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            if ft == 1:
                line[i] = (line[i] + a) & 0xFF
            elif ft == 2:
                line[i] = (line[i] + b) & 0xFF
            elif ft == 3:
                line[i] = (line[i] + ((a + b) >> 1)) & 0xFF
            elif ft == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else (b if pb <= pc else c))) & 0xFF
        rows.append(line)
        prev = line
    out = bytearray(width * height * 4)
    for y, line in enumerate(rows):
        for x in range(width):
            if depth < 8:
                v = (line[(x * depth) // 8] >> (8 - depth - (x * depth) % 8)) & ((1 << depth) - 1)
            else:
                v = None
            o = (y * width + x) * 4
            if ctype == 3:
                k = v if v is not None else line[x]
                px = palette[k * 3 : k * 3 + 3] + bytes([trns[k] if k < len(trns) else 255])
            elif ctype == 0:
                g = v * 255 // ((1 << depth) - 1) if v is not None else line[x]
                px = bytes([g, g, g, 255])
            elif ctype == 4:
                px = bytes([line[x * 2]] * 3 + [line[x * 2 + 1]])
            elif ctype == 2:
                px = line[x * 3 : x * 3 + 3] + b"\xff"
            else:
                px = line[x * 4 : x * 4 + 4]
            out[o : o + 4] = px
    return width, height, bytes(out)


def make_renderer(w, h):
    if threers.HeadlessRenderer is None:
        pytest.skip("built without `headless`")
    try:
        return threers.HeadlessRenderer(w, h)
    except RuntimeError as e:
        pytest.skip(f"no GPU adapter: {e}")


def test_render_quad_view_png_has_four_panes():
    r = make_renderer(200, 160)
    scene = threers.Scene()
    scene.set_background(0x2050A0)
    scene.add_box(1, 1, 1, color=0xFF6633)
    camera = threers.PerspectiveCamera(45, 1, 0.1, 100)
    camera.set_position(3, 2.5, 4)
    camera.look_at(0, 0, 0)

    png = r.render_quad_view(scene, camera, gap=4, gap_color=0xFF00FF)
    width, height, rgba = decode_png(png)
    assert (width, height) == (200, 160)

    def px(x, y):
        i = (y * width + x) * 4
        return tuple(rgba[i : i + 3])

    # Panes are 98 x 78 with a 4 px gap at x 98..101 and y 78..81 (top-left origin).
    gap = px(99, 79)
    assert gap[0] > 200 and gap[1] < 60 and gap[2] > 200, gap
    for (x, y), (cx, cy) in [
        ((5, 5), (49, 39)),
        ((195, 5), (151, 39)),
        ((5, 155), (49, 121)),
        ((195, 155), (151, 121)),
    ]:
        bg = px(x, y)
        assert bg != gap and bg[2] > bg[0], f"pane background at {x},{y}: {bg}"
        assert px(cx, cy) != bg, f"box visible in pane centred at {cx},{cy}"

    raw = r.render_quad_view(scene, camera, maximized="front", format="rgba")
    assert len(raw) == 200 * 160 * 4
    i = (79 * 200 + 99) * 4
    assert tuple(raw[i : i + 3]) != gap  # one pane: no gap down the middle

    with pytest.raises(ValueError, match="unknown pane"):
        r.render_quad_view(scene, camera, maximized="diagonal")
