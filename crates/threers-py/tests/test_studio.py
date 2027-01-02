"""Solids, files, skeletons, bent pictures, sculpting and fire through Python."""

import math

import pytest

import threers

pytestmark = pytest.mark.skipif(threers.Solid is None, reason="built without `studio`")


def tube(radius, height, around, along):
    """A tube along y, as flat lists."""
    positions, indices = [], []
    for j in range(along + 1):
        for i in range(around):
            a = 2 * math.pi * i / around
            positions += [radius * math.cos(a), height * (j / along - 0.5), radius * math.sin(a)]
    for j in range(along):
        for i in range(around):
            a, b = j * around + i, j * around + (i + 1) % around
            indices += [a, a + around, b, b, a + around, b + around]
    return positions, indices


def test_a_plate_with_a_hole_is_measured_and_written():
    plate = threers.Solid.cuboid((40, 30, 5))
    hole = threers.Solid.cylinder((0, 0, -5), (0, 0, 1), 6, 10)
    part = plate.subtract(hole)
    want = 6000 - math.pi * 36 * 5
    assert part.volume() == pytest.approx(want, abs=1)
    assert part.face_count == 7
    assert part.bounds() == ([-20, -15, -2.5], [20, 15, 2.5])
    positions, normals, indices = part.mesh(0.05)
    assert len(positions) == len(normals) and len(indices) > 100
    assert threers.Solid.from_step(part.to_step("plate")).volume() == pytest.approx(want, abs=1)
    (back,) = threers.Solid.from_sat(part.to_sat().encode())
    assert back.volume() == pytest.approx(want, abs=1)
    assert plate.union(plate.moved((20, 0, 0))).volume() == pytest.approx(9000, abs=1e-3)
    with pytest.raises(ValueError):
        threers.Solid.from_step("no file")
    with pytest.raises(ValueError):
        threers.Design.from_json("{")
    with pytest.raises(ValueError):
        threers.Dwg.read(bytes(8))


def test_a_skeleton_weighs_a_mesh():
    positions, indices = tube(0.2, 4, 12, 16)
    nan = math.nan
    s = threers.Skeleton(["lower", "upper"], [-1, 0], [0, -1.9, 0, 0, 0, 0], [nan, nan, nan, 0, 1.9, 0])
    joints, weights = s.weigh(positions, indices)
    assert len(joints) == len(positions) // 3 * 4
    top = len(positions) // 3 - 1
    assert joints[top * 4] == 1 and weights[top * 4] > 0.8
    # A tube is no figure.
    with pytest.raises(ValueError, match="stand|arm|leg"):
        threers.Skeleton.fit(positions, indices, fingers=True)


def test_a_picture_follows_its_pins():
    w, h = 40, 24
    image = bytearray(w * h * 4)
    for y in range(8, 16):
        for x in range(4, 36):
            image[(y * w + x) * 4 : (y * w + x) * 4 + 4] = bytes([255, 0, 0, 255])
    p = threers.Puppet(w, h, bytes(image), 4)
    p.pin(6, 12)
    right = p.pin(34, 12)
    p.move_pin(right, 34, 18)
    out = p.draw()
    assert isinstance(out, bytes) and len(out) == len(image)
    at = (19 * w + 33) * 4 + 3
    assert out[at] > 128 and image[at] == 0
    with pytest.raises(ValueError):
        p.move_pin(9, 0, 0)


def test_sculpting_flattening_and_fire():
    positions, indices = tube(1, 2, 24, 8)
    s = threers.Sculpt(positions, indices)
    assert "inflate" in threers.Sculpt.tools()
    s.stroke("inflate", 0.5, 1, [1, 0, 0, 1, 0.1, 0])
    assert max(s.mesh()[0][0::3]) > 1.005
    assert s.undo()
    with pytest.raises(ValueError):
        s.stroke("dig", 0.5, 1, [1, 0, 0])

    # Half the tube unrolls without stretching.
    half = [v for t in range(len(indices) // 6) if t % 24 < 12 for v in indices[t * 6 : t * 6 + 6]]
    flat = threers.flatten_mesh(positions, half)
    assert flat.stretch[0] == pytest.approx(1, abs=1e-6) and "<svg" in flat.svg

    f = threers.Fire((-1, 0, -1), (1, 3, 1), 0.125)
    assert tuple(f.cells) == (16, 24, 16)
    for _ in range(12):
        f.feed_fuel((0, 0.3, 0), 0.3, 1, 1 / 30)
        f.step(1 / 30)
    assert f.hottest > 400
    assert len(f.temperature()) == 16 * 24 * 16
