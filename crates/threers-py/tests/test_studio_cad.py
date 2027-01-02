"""Parts made step by step, assemblies, drawings, sheet metal, moulds, milling,
painting and shared designs through Python."""

import math

import pytest

import threers

pytestmark = pytest.mark.skipif(threers.Assembly is None, reason="built without `studio`")

OVER = (0, 0, 20, 1, 0, 0, 0, 1, 0)


def plate():
    d = threers.Design(0.001)
    s = d.sketch("outline", outlines=[[(0, 0), (40, 0), (40, 30), (0, 30)]])
    d.extrude("block", s, "thick")
    at = d.sketch("places", points=[(8, 10)], plane=OVER)
    d.hole("hole", at, 4)
    return d


def test_a_part_is_made_step_by_step():
    d = plate()
    assert d.features() == ["outline", "block", "places", "hole"]
    hole = math.pi * 4 * 5
    assert d.rebuild({"thick": 5}).volume() == pytest.approx(6000 - hole, abs=0.5)
    d.pattern("row", [3], (1, 0, 0), 10, 3)
    ring = d.sketch("ring", circles=[(30, 22, 3)])
    d.cut("pocket", ring, 3, "thick")
    whole = 6000 - 3 * hole - math.pi * 9 * 2
    assert d.rebuild({"thick": 5}).volume() == pytest.approx(whole, abs=1)
    corner = next(i for i, e in enumerate(d.edges()) if e[0] == e[1] == e[3] == e[4] == 0)
    d.fillet("round", [corner], 2)
    assert d.rebuild({"thick": 5}).volume() == pytest.approx(whole - (4 - math.pi) * 5, abs=1)
    d.suppress(7)
    again = threers.Design.from_json(d.to_json())
    assert again.rebuild({"thick": 5}).volume() == pytest.approx(whole, abs=1)
    with pytest.raises(ValueError, match="edge"):
        d.fillet("no", [999], 1)
    with pytest.raises(ValueError, match="feature"):
        d.extrude("no", 99, 1)


def test_parts_are_mated_and_drawn():
    base, lid = threers.Solid.cuboid((40, 30, 10)), threers.Solid.cuboid((20, 20, 4))
    a = threers.Assembly()
    b, l = a.add("base", base), a.add("lid", lid)
    a.fix(b)
    a.place(l, (100, 0, 0))
    top, under = (0, 0, 5, 1, 0, 0, 0, 1, 0), (0, 0, -2, 1, 0, 0, 0, -1, 0)
    m = a.mate("slides", "slider", b, top, l, under)
    assert a.solve()[0] == 1
    a.hold(m, "z", "lift")
    freedom, poses, redundant = a.solve({"lift": 3})
    assert (freedom, redundant) == (0, [])
    assert poses[1][:3] == pytest.approx([0, 0, 10], abs=1e-6)
    assert a.clashes() == [] and a.names() == ["base", "lid"]
    assert threers.Assembly.from_json(a.to_json()).names() == ["base", "lid"]
    with pytest.raises(ValueError, match="no mate"):
        a.mate("no", "glued", b, top, l, under)
    sheet = a.drawing()
    assert sheet.counts()[0] > 20
    assert "<svg" in sheet.to_svg() and "ENTITIES" in sheet.to_dxf()
    assert sheet.to_pdf().startswith(b"%PDF")
    assert base.drawing((297, 210), third_angle=True).counts()[0] >= 12


def test_sheet_metal_is_bent_and_laid_flat():
    d = threers.Design()
    s = d.sketch("outline", outlines=[[(0, 0), (40, 0), (40, 30), (0, 30)]])
    d.extrude("plate", s, 1)
    d.rebuild()
    edge = next(i for i, e in enumerate(d.edges()) if e[1] == e[4] == 0 and e[2] == e[5] == 1)
    d.flange("wall", [edge], 10, 1)
    bent = d.rebuild()
    laid = None
    for face in range(bent.face_count):
        try:
            laid = bent.unfold(face, 0.4)
            break
        except ValueError:
            pass
    assert laid is not None and len(laid.bends) == 1 and laid.thickness == 1
    assert sorted(laid.size)[0] == pytest.approx(40) and 41 < sorted(laid.size)[1] < 43
    assert abs(laid.bends[0][4]) == pytest.approx(math.pi / 2)
    assert "ENTITIES" in laid.to_dxf() and len(laid.outlines[0]) >= 4


def test_a_part_gets_a_mould_and_paths():
    cup = threers.Solid.cuboid((30, 30, 20)).subtract(
        threers.Solid.cuboid((26, 26, 18)).moved((0, 0, -1))
    )
    m = cup.mould((0, 0, 1), 5)
    assert m.cavity.volume() + m.core.volume() + cup.volume() == pytest.approx(48000, abs=1)
    assert m.slides == [] and m.height == pytest.approx(-10)

    part = threers.Solid.cuboid((30, 30, 20)).subtract(
        threers.Solid.cuboid((20, 20, 10)).moved((0, 0, 5))
    )
    mill = threers.Milling(part)
    assert mill.bounds()[1] == [15, 15, 10]
    rough = mill.rough(6, down=2.5, over=3)
    assert rough and mill.adaptive(6, 5, 1.5) and mill.contour(6, 5) and mill.parallel(6, 2)
    inside = [p[2] for path in rough for p in path if abs(p[0]) < 7 and abs(p[1]) < 7]
    assert -1e-6 < min(inside) < 0.5
    code = threers.gcode(rough, 600, safe_z=25)
    assert "G1" in code and "F600" in code
    with pytest.raises(ValueError):
        mill.rough(0, 2.5, 3)


def test_a_mesh_is_painted():
    positions, indices = [], []
    for i in range(11):
        positions += [i, 0, 0, i, 1, 0]
        if i < 10:
            a = i * 2
            indices += [a, a + 2, a + 1, a + 1, a + 2, a + 3]
    paint = threers.Colors(positions, indices)
    paint.paint((0, 0.5, 0), 3, (1, 0, 0), strength=1)
    c = paint.colors()
    assert c[1] < 0.3 and c[0] > 0.99 and c[-3:] == [1, 1, 1]
    n = len(positions) // 3
    w = threers.Weights(positions, indices, [0, 1, 0, 0] * n, [1, 0, 0, 0] * n)
    for _ in range(8):
        w.paint((10, 0.5, 0), 3, joint=1, strength=1)
    assert w.shares(1)[-1] > 0.9 and w.shares(1)[0] == 0
    joints, weights = w.weights()
    assert len(joints) == len(weights) == n * 4 and sum(weights[-4:]) == pytest.approx(1)


def test_a_design_is_shared():
    host = threers.Host("127.0.0.1:0", "word")
    host.share("plate", plate(), {"thick": 5})
    with pytest.raises(ValueError, match="word"):
        threers.Meeting(host.address, "other", "plate")
    a = threers.Meeting(host.address, "word", "plate")
    b = threers.Meeting(host.address, "word", "plate")
    assert a.site != b.site and host.guests("plate") == 2
    before = b.rebuild().volume()
    d = a.design()
    ring = d.sketch("ring", circles=[(30, 22, 3)])
    d.cut("pocket", ring, 3, "thick")
    a.set_design(d)
    a.sync()
    assert b.wait(20) > 0
    assert len(b.design().features()) == 6
    assert before - b.rebuild().volume() == pytest.approx(math.pi * 9 * 2, abs=0.5)
    assert "pocket" in host.save("plate")


def test_a_design_is_shared_on_an_encrypted_line():
    host_secret, host_public = threers.new_key()
    ann, ann_public = threers.new_key()
    eve, _ = threers.new_key()
    assert threers.public_key(ann) == ann_public and len(ann) == 32
    host = threers.Host("127.0.0.1:0", "a long word", secret=host_secret, only=[ann_public])
    host.share("plate", plate(), {"thick": 5})
    a = threers.Meeting(host.address, "a long word", "plate", secret=ann, host=host_public)
    assert host.who("plate") == [(a.site, ann_public)]
    with pytest.raises(ValueError, match="not let in"):
        threers.Meeting(host.address, "a long word", "plate", secret=eve)
    with pytest.raises(ValueError, match="word"):
        threers.Meeting(host.address, "another", "plate", secret=ann)
    with pytest.raises(ValueError, match="sealed"):
        threers.Meeting(host.address, "a long word", "plate")
    with pytest.raises(ValueError, match="32 bytes"):
        threers.Meeting(host.address, "a long word", "plate", secret=b"short")
