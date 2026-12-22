import THREE, { initThreers } from '@threers/threers';

await initThreers();
const canvas = document.querySelector('canvas');
const renderer = await THREE.WebGLRenderer.create(canvas, { antialias: true });

const scene = new THREE.Scene();
scene.background = new THREE.Color(0x202030);
scene.add(new THREE.HemisphereLight(0xbfd8ff, 0x302018, 1));
const sun = new THREE.DirectionalLight(0xffffff, 2.5);
sun.position.set(4, 6, 3);
scene.add(sun);

// A field of boxes to orbit around: drag to turn, wheel to zoom.
for (let i = 0; i < 200; i++) {
  const h = 0.2 + Math.random() * 1.5;
  const box = new THREE.Mesh(
    new THREE.BoxGeometry(0.3, h, 0.3),
    new THREE.MeshStandardMaterial({ color: new THREE.Color().setHSL(Math.random(), 0.6, 0.55), roughness: 0.5 }),
  );
  box.position.set((Math.random() - 0.5) * 8, h / 2, (Math.random() - 0.5) * 8);
  scene.add(box);
}
const ground = new THREE.Mesh(new THREE.PlaneGeometry(10, 10), new THREE.MeshStandardMaterial({ color: 0x3a3f4a }));
ground.rotation.x = -Math.PI / 2;
scene.add(ground);

const camera = new THREE.PerspectiveCamera(50, canvas.width / canvas.height, 0.1, 100);
camera.position.set(6, 5, 7);
const controls = new THREE.OrbitControls(camera, renderer.domElement);
controls.target.set(0, 0.5, 0);
controls.update();

renderer.setAnimationLoop(() => {
  controls.update();
  renderer.render(scene, camera);
});
