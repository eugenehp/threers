// The Node snippet on the site's landing page (web/index.html);
// web/scripts/landing-snippets.mjs checks the two match and that this parses,
// and test/landing.test.mjs runs it.

const { Scene, PerspectiveCamera, HeadlessRenderer } = require('threers-node');
const fs = require('node:fs');

const scene = new Scene();
scene.setBackground(0x202030);
scene.addBox(1, 1, 1, 0xff8844, 0, 0.5, 0);
scene.addAmbientLight(0xffffff, 0.4);
scene.addDirectionalLight(0xffffff, 3, { x: 3, y: 5, z: 4 });

const camera = new PerspectiveCamera(50, 16 / 9, 0.1, 100);
camera.setPosition(3, 2, 4);
camera.lookAt(0, 0.5, 0);

const renderer = new HeadlessRenderer(1280, 720);
fs.writeFileSync('cube.png', renderer.renderPng(scene, camera));
