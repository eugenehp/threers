"""The landing page's Python snippet (examples/landing_cube.py) runs and
writes a PNG — run after `maturin develop`."""

import pathlib
import runpy

import pytest

import threers

EXAMPLE = pathlib.Path(__file__).parent.parent / "examples" / "landing_cube.py"


def test_landing_snippet_writes_a_png(tmp_path, monkeypatch):
    if threers.HeadlessRenderer is None:
        pytest.skip("built without `headless`")
    try:
        threers.HeadlessRenderer(8, 8)
    except RuntimeError as e:
        pytest.skip(f"no GPU adapter: {e}")
    monkeypatch.chdir(tmp_path)
    runpy.run_path(str(EXAMPLE), run_name="__main__")
    png = (tmp_path / "cube.png").read_bytes()
    assert png[:8] == b"\x89PNG\r\n\x1a\n"
    assert int.from_bytes(png[16:20], "big") == 1280
