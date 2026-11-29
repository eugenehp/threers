"""Look-dev features — run after `maturin develop`: spot-light cookies,
mask-layered materials and subsurface scattering's options."""

import pytest

import threers
from threers import Texture

W = H = 64


@pytest.fixture(scope="module")
def renderer():
    if threers.HeadlessRenderer is None:
        pytest.skip("built without `headless`")
    try:
        return threers.HeadlessRenderer(W, H)
    except RuntimeError as e:
        pytest.skip(f"no GPU adapter: {e}")


def lum(rgba, x, y):
    i = (y * W + x) * 4
    return sum(rgba[i : i + 3])


def wall_lit_by_spot(map=None):
    """A wide wall facing the camera, lit by a spot at the camera."""
    scene = threers.Scene()
    scene.set_background(0x000000)
    scene.add_box(6, 6, 0.1, color=0xFFFFFF)
    scene.add_spot_light(0xFFFFFF, 30, position=(0, 0, 4), target=(0, 0, 0), angle=0.6, map=map)
    camera = threers.PerspectiveCamera(50, 1, 0.1, 100)
    camera.set_position(0, 0, 4)
    camera.look_at(0, 0, 0)
    return scene, camera


def test_a_spot_cookie_darkens_where_it_is_black(renderer):
    # 16 wide, so the bilinear blend between the halves stays in the middle.
    row = bytes([0, 0, 0, 255] * 8 + [255, 255, 255, 255] * 8)
    half_black = Texture(16, 1, row, "linear")
    plain = renderer.render_rgba(*wall_lit_by_spot())
    cut = renderer.render_rgba(*wall_lit_by_spot(half_black))
    left, right = (W // 2 - 8, H // 2), (W // 2 + 8, H // 2)
    assert lum(plain, *left) > 60, "the spot does not reach the wall"
    assert lum(cut, *left) < 0.2 * lum(plain, *left), "the black half lets light through"
    assert lum(cut, *right) > 0.8 * lum(plain, *right), "the white half dims the light"


def test_bake_layers_fills_the_maps():
    mask = Texture(2, 1, bytes([255, 255, 255, 255, 0, 0, 0, 255]), "linear")
    m = threers.Material.standard(color=0xCCCCCC, metalness=1.0, roughness=0.2)
    assert m.get_map("map") is None
    m.bake_layers([{"mask": mask, "color": 0xCC2222, "roughness": 0.7, "metalness": 0.0}], size=16)
    assert m.get_map("map") is not None
    assert m.get_map("roughnessMap") is not None
    with pytest.raises(ValueError, match="channel"):
        m.bake_layers([{"mask": mask, "channel": "q"}])
    with pytest.raises(ValueError, match="no maps"):
        threers.Material.basic().bake_layers([{"mask": mask}])


def test_physical_takes_subsurface_options():
    m = threers.Material.physical(subsurface=1.0, subsurface_radius=(0.5, 0.2, 0.1))
    assert m.kind == "physical"
    with pytest.raises(ValueError):
        threers.Material.physical(subsurface=2.0)
    with pytest.raises(TypeError):
        threers.Material.standard(subsurface=1.0)
