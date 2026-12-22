# The Python snippet on the site's landing page (web/index.html);
# web/scripts/landing-snippets.mjs checks the two match, and
# tests/test_landing.py runs it.

import threers

scene = threers.Scene()
scene.set_background(0x202030)
scene.add_box(1, 1, 1, color=0xff8844, y=0.5)
scene.add_ambient_light(0xFFFFFF, 0.4)
scene.add_directional_light(0xFFFFFF, 3.0, position=(3, 5, 4))

camera = threers.PerspectiveCamera(50, 16 / 9, 0.1, 100)
camera.set_position(3, 2, 4)
camera.look_at(0, 0.5, 0)

renderer = threers.HeadlessRenderer(1280, 720)
renderer.set_msaa(4)  # antialiasing: off by default, as in three.js
with open("cube.png", "wb") as f:
    f.write(renderer.render_png(scene, camera))
