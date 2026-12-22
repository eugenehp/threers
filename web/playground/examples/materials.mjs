import THREE, { initThreers } from '@threers/threers';

await initThreers();
const canvas = document.querySelector('canvas');
const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });
renderer.toneMapping = THREE.ACESFilmicToneMapping;

const scene = new THREE.Scene();
scene.background = new THREE.Color(0x0b0e13);
const pmrem = new THREE.PMREMGenerator(renderer);
scene.environment = pmrem.fromScene(new THREE.RoomEnvironment(), 0.04).texture;

// Five physical materials: change the numbers and press Run.
const materials = [
  { color: 0xff8844, roughness: 0.3, clearcoat: 1 },
  { color: 0xffffff, roughness: 0.05, transmission: 1, thickness: 0.6, ior: 1.5 },
  { color: 0xd4af37, roughness: 0.25, metalness: 1 },
  { color: 0x58a6ff, roughness: 0.2, iridescence: 1, iridescenceIOR: 1.3 },
  { color: 0x8a2be2, roughness: 0.6, sheen: 1, sheenColor: new THREE.Color(0xffc0ff) },
];
const balls = materials.map((m, i) => {
  const ball = new THREE.Mesh(new THREE.SphereGeometry(0.45, 64, 32), new THREE.MeshPhysicalMaterial(m));
  ball.position.x = (i - 2) * 1.1;
  scene.add(ball);
  return ball;
});
const light = new THREE.DirectionalLight(0xffffff, 2);
light.position.set(3, 4, 5);
scene.add(light);

const camera = new THREE.PerspectiveCamera(35, canvas.width / canvas.height, 0.1, 50);
camera.position.set(0, 0.6, 7);
camera.lookAt(0, 0, 0);

renderer.setAnimationLoop((t) => {
  balls.forEach((b, i) => { b.position.y = Math.sin(t / 600 + i) * 0.15; });
  renderer.render(scene, camera);
});
