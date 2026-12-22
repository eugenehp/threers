// The browser snippet on the site's landing page (web/index.html);
// web/scripts/landing-snippets.mjs checks the two match and that this parses.

import THREE, { initThreers } from '@threers/threers';

await initThreers();
const canvas = document.querySelector('canvas');
const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
const scene = new THREE.Scene();
scene.add(new THREE.Mesh(
  new THREE.BoxGeometry(1, 1, 1),
  new THREE.MeshStandardMaterial({ color: 0xff8844 }),
));
scene.add(new THREE.DirectionalLight(0xffffff, 3));
scene.add(new THREE.AmbientLight(0xffffff, 0.4));

const camera = new THREE.PerspectiveCamera(50, 16 / 9, 0.1, 100);
camera.position.set(3, 2, 4);
camera.lookAt(0, 0, 0);
renderer.render(scene, camera);
