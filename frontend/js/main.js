import * as THREE from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { SkirtRig } from './skirt.js';
import { PhysicsLink } from './physics.js';
import { WasmPhysics } from './wasm-physics.js';

const $ = (id) => document.getElementById(id);
const ASSETS = './assets/';
const LOCOMOTION_SPEED = { Walking: 1.25, Running: 3.1 }; // m/s
const PATH_RADIUS = 2.4;

// ------------------------------------------------------------------ renderer / scene
const canvas = $('view');
const renderer = new THREE.WebGLRenderer({ canvas, antialias: true });
renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
renderer.setSize(innerWidth, innerHeight);
renderer.shadowMap.enabled = true;
renderer.shadowMap.type = THREE.PCFShadowMap;
renderer.toneMapping = THREE.ACESFilmicToneMapping;
renderer.toneMappingExposure = 1.05;

const scene = new THREE.Scene();
scene.background = new THREE.Color(0x0b100d);
scene.fog = new THREE.Fog(0x0b100d, 7, 22);

const camera = new THREE.PerspectiveCamera(40, innerWidth / innerHeight, 0.05, 100);
camera.position.set(1.6, 1.45, 3.6);
const controls = new OrbitControls(camera, canvas);
controls.target.set(0, 0.95, 0);
controls.enableDamping = true;
controls.minDistance = 1.2;
controls.maxDistance = 12;
controls.maxPolarAngle = Math.PI * 0.495;

scene.add(new THREE.HemisphereLight(0xdfeee0, 0x1a2a1d, 1.2));
const sun = new THREE.DirectionalLight(0xfff1d6, 2.6);
sun.position.set(3, 6, 4);
sun.castShadow = true;
sun.shadow.mapSize.set(2048, 2048);
sun.shadow.camera.left = sun.shadow.camera.bottom = -5;
sun.shadow.camera.right = sun.shadow.camera.top = 5;
sun.shadow.bias = -0.0005;
scene.add(sun, sun.target);
const rim = new THREE.DirectionalLight(0x9fe3c0, 1.1);
rim.position.set(-4, 3, -5);
scene.add(rim);

// ground: soft disc + faint path ring
const ground = new THREE.Mesh(
  new THREE.CircleGeometry(14, 96),
  new THREE.MeshStandardMaterial({ color: 0x1a241d, roughness: 0.95 })
);
ground.rotation.x = -Math.PI / 2;
ground.receiveShadow = true;
scene.add(ground);
const pathRing = new THREE.Mesh(
  new THREE.RingGeometry(PATH_RADIUS - 0.02, PATH_RADIUS + 0.02, 128),
  new THREE.MeshBasicMaterial({ color: 0x6ee7b7, transparent: true, opacity: 0.12 })
);
pathRing.rotation.x = -Math.PI / 2;
pathRing.position.y = 0.002;
scene.add(pathRing);
const grid = new THREE.GridHelper(28, 56, 0x2c3a30, 0x1f2a23);
grid.position.y = 0.001;
grid.material.transparent = true;
grid.material.opacity = 0.35;
scene.add(grid);

// ------------------------------------------------------------------ state
const state = {
  clip: 'Idle',
  speed: 1,
  locomotion: true,
  angle: 0,
  velocity: new THREE.Vector3(),
  manual: new Map(), // bone -> Euler degrees
};
let character, mixer, actions = {}, skinned, skirt, skelHelper, physics;
const debug = {};

// ------------------------------------------------------------------ loading
const loader = new GLTFLoader();
const [rig, gltf] = await Promise.all([
  fetch(ASSETS + 'skirt_rig.json').then((r) => r.json()),
  loader.loadAsync(ASSETS + 'elf_warrior_rigged.glb', (e) => {
    const pct = e.total ? Math.round((e.loaded / e.total) * 100) : 0;
    $('loaderBar').style.width = pct + '%';
    $('loaderText').textContent = `modelo ${pct}%`;
  }),
]);

character = new THREE.Group();
character.add(gltf.scene);
scene.add(character);
gltf.scene.traverse((o) => {
  if (o.isSkinnedMesh) {
    skinned = o;
    o.castShadow = true;
    o.receiveShadow = true;
    o.frustumCulled = false; // the simulated skirt can leave the bind-pose bounds
  }
});
const boneByName = new Map(skinned.skeleton.bones.map((b) => [b.name, b]));
const findBone = (name) => {
  const b = boneByName.get(name) || boneByName.get(THREE.PropertyBinding.sanitizeNodeName(name));
  if (!b) throw new Error('bone not found: ' + name);
  return b;
};

skirt = new SkirtRig(rig, skinned, findBone);
mixer = new THREE.AnimationMixer(gltf.scene);
for (const clip of gltf.animations) actions[clip.name] = mixer.clipAction(clip);

skelHelper = buildSkeletonHelper(skinned.skeleton.bones.filter((b) => !b.name.startsWith('Skirt_')));
skelHelper.visible = false;
scene.add(skelHelper);
buildDebug();
buildUI();
playClip('Idle', 0);

$('loader').classList.add('opacity-0', 'pointer-events-none');
setTimeout(() => $('loader').remove(), 800);

// ------------------------------------------------------------------ physics engine
// Two interchangeable engines run the same Rust code (backend/cloth_core):
//   wasm   - Bevy + Rapier compiled to WebAssembly, inside this page (no server needed)
//   server - the native Rust server, through the WebSocket /ws
const params = new URLSearchParams(location.search);
const wsUrl = params.get('ws') || `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws`;
const rigText = JSON.stringify(rig);
const ENGINE_LABEL = { wasm: 'WASM en el navegador', server: 'servidor nativo' };
let simCount = 0;
let engineToken = 0;

const handlers = {
  onHello: (m) => {
    if (m.chains !== rig.chains || m.rings !== rig.rings) console.warn('rig mismatch', m);
    if (m.protocol) $('physText').textContent = `Física: Bevy + Rapier · ${ENGINE_LABEL[state.engine]} · ${m.protocol}`;
  },
  onCloth: (m) => {
    skirt.setSimulated(m.p);
    simCount++;
  },
  onStatus: (s) => {
    const dot = $('physDot');
    dot.className = 'h-2 w-2 rounded-full ' +
      (s === 'online' ? 'bg-emerald-400' : s === 'connecting' ? 'bg-amber-400 animate-pulse' : 'bg-rose-500');
    $('physText').textContent =
      s === 'online' ? 'Física: Bevy + Rapier · ' + ENGINE_LABEL[state.engine]
      : s === 'connecting' ? 'Física: conectando…'
      : 'Física: sin servidor (falda rígida)';
    skirt.setPhysicsActive(s === 'online');
    if (s === 'online') sendConfig();
  },
};

async function startEngine(kind) {
  const token = ++engineToken;
  physics?.close();
  physics = null;
  skirt.setPhysicsActive(false);
  state.engine = kind;
  if (kind === 'wasm') {
    $('physText').textContent = 'Física: cargando WASM…';
    const wasm = await WasmPhysics.create(rigText, { ...handlers, onStatus: () => {} });
    if (token !== engineToken) return wasm?.close();
    if (wasm) {
      physics = wasm;
      handlers.onStatus('online');
    } else {
      kind = state.engine = 'server'; // not built yet: fall back to the native server
      $('engineNote').textContent = 'El WASM no está compilado (ejecuta start.sh / start.bat). Usando el servidor.';
    }
  }
  if (kind === 'server') physics = new PhysicsLink(wsUrl, handlers);
  document.querySelectorAll('[data-engine]').forEach((b) => b.classList.toggle('active', b.dataset.engine === kind));
  window.__elf.physics = physics;
}

// ------------------------------------------------------------------ animation
function playClip(name, fade = 0.35) {
  const next = actions[name];
  if (!next) return;
  const prev = actions[state.clip];
  next.reset().setEffectiveWeight(1).setEffectiveTimeScale(1).play();
  if (prev && prev !== next) prev.crossFadeTo(next, fade, false);
  state.clip = name;
  document.querySelectorAll('[data-clip]').forEach((b) => b.classList.toggle('active', b.dataset.clip === name));
}

const _q = new THREE.Quaternion();
const _e = new THREE.Euler();
function applyManualPose() {
  for (const [bone, deg] of state.manual) {
    _e.set(THREE.MathUtils.degToRad(deg.x), THREE.MathUtils.degToRad(deg.y), THREE.MathUtils.degToRad(deg.z));
    bone.quaternion.multiply(_q.setFromEuler(_e));
  }
}

function updateLocomotion(dt) {
  const v = state.locomotion ? LOCOMOTION_SPEED[state.clip] || 0 : 0;
  if (v > 0) {
    state.angle += (v * state.speed * dt) / PATH_RADIUS;
    const a = state.angle;
    const prev = character.position.clone();
    character.position.set(Math.cos(a) * PATH_RADIUS - PATH_RADIUS, 0, Math.sin(a) * PATH_RADIUS);
    character.rotation.y = Math.atan2(-Math.sin(a), Math.cos(a));
    state.velocity.subVectors(character.position, prev).divideScalar(Math.max(dt, 1e-4));
  } else {
    state.velocity.set(0, 0, 0);
  }
  pathRing.position.set(-PATH_RADIUS, 0.002, 0);
  pathRing.visible = state.locomotion && v > 0;
}

// ------------------------------------------------------------------ config to server
let cfgTimer = 0;
function sendConfig() {
  const strength = +$('wind').value;
  const dir = THREE.MathUtils.degToRad(+$('windDir').value);
  // apparent wind from running: the air pushes the cloth backwards
  const apparent = state.velocity.clone().multiplyScalar(-+$('drag').value * 1.2);
  physics?.sendConfig({
    wind: [Math.sin(dir) * strength + apparent.x, 0, Math.cos(dir) * strength + apparent.z],
    turbulence: +$('turb').value,
    gravity: +$('grav').value,
    stretchHz: 60,
    bendHz: +$('bend').value,
    dampingRatio: +$('damp').value,
    deformationDamping: 0.5,
    airDrag: +$('drag').value,
    particleMass: 0.03,
    shapeStiffness: 3,
    tetherRange: +$('tether').value,
  });
}

// ------------------------------------------------------------------ debug visuals
/** Like THREE.SkeletonHelper but only for the given bones (the 84 skirt bones would clutter it). */
function buildSkeletonHelper(bones) {
  const pairs = bones.filter((b) => b.parent && b.parent.isBone).map((b) => [b.parent, b]);
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.BufferAttribute(new Float32Array(pairs.length * 6), 3));
  const lines = new THREE.LineSegments(geo, new THREE.LineBasicMaterial({ color: 0x38bdf8, depthTest: false, transparent: true }));
  const joints = new THREE.Points(geo, new THREE.PointsMaterial({ color: 0xffffff, size: 0.025, depthTest: false }));
  const group = new THREE.Group();
  group.add(lines, joints);
  lines.renderOrder = joints.renderOrder = 11;
  lines.frustumCulled = joints.frustumCulled = false;
  const v = new THREE.Vector3();
  group.update = () => {
    const pos = geo.attributes.position;
    pairs.forEach(([a, b], i) => {
      v.setFromMatrixPosition(a.matrixWorld); pos.setXYZ(2 * i, v.x, v.y, v.z);
      v.setFromMatrixPosition(b.matrixWorld); pos.setXYZ(2 * i + 1, v.x, v.y, v.z);
    });
    pos.needsUpdate = true;
  };
  return group;
}

function buildDebug() {
  const n = skirt.n;
  const pts = new THREE.BufferGeometry();
  pts.setAttribute('position', new THREE.BufferAttribute(new Float32Array(n * 3), 3));
  debug.points = new THREE.Points(pts, new THREE.PointsMaterial({ color: 0xfcd34d, size: 0.035, depthTest: false }));
  const idx = [];
  const R = skirt.rings;
  for (let c = 0; c < skirt.chains; c++)
    for (let k = 0; k < R; k++) {
      if (k + 1 < R) idx.push(c * R + k, c * R + k + 1);
      if (c + 1 < skirt.chains) idx.push(c * R + k, (c + 1) * R + k);
    }
  const lines = new THREE.BufferGeometry();
  lines.setAttribute('position', pts.getAttribute('position'));
  lines.setIndex(idx);
  debug.lines = new THREE.LineSegments(lines, new THREE.LineBasicMaterial({ color: 0x6ee7b7, transparent: true, opacity: 0.6, depthTest: false }));
  debug.points.renderOrder = debug.lines.renderOrder = 10;
  debug.points.frustumCulled = debug.lines.frustumCulled = false;
  debug.cloth = new THREE.Group();
  debug.cloth.add(debug.points, debug.lines);
  debug.cloth.visible = false;
  scene.add(debug.cloth);

  debug.cols = new THREE.Group();
  debug.cols.visible = false;
  debug.capsules = skirt.capsules.map((c) => {
    const m = new THREE.Mesh(
      new THREE.CapsuleGeometry(c.r, 1, 4, 12),
      new THREE.MeshBasicMaterial({ color: 0xf472b6, wireframe: true, transparent: true, opacity: 0.45 })
    );
    debug.cols.add(m);
    return m;
  });
  scene.add(debug.cols);
}

const _a = new THREE.Vector3(), _b = new THREE.Vector3(), _up = new THREE.Vector3(0, 1, 0);
function updateDebug() {
  if (skelHelper.visible) skelHelper.update();
  if (debug.cloth.visible) {
    const arr = debug.points.geometry.attributes.position;
    skirt.display.forEach((v, i) => arr.setXYZ(i, v.x, v.y, v.z));
    arr.needsUpdate = true;
  }
  if (debug.cols.visible) {
    skirt.capsuleData.forEach((d, i) => {
      _a.set(d[0], d[1], d[2]);
      _b.set(d[3], d[4], d[5]);
      const m = debug.capsules[i];
      const len = _a.distanceTo(_b);
      m.position.addVectors(_a, _b).multiplyScalar(0.5);
      m.quaternion.setFromUnitVectors(_up, _b.sub(_a).normalize());
      const r = skirt.capsules[i].r;
      m.scale.set(1, (len + 2 * r) / (1 + 2 * r), 1); // geometry is built with a cylinder length of 1
    });
  }
}

// ------------------------------------------------------------------ UI
function buildUI() {
  const order = ['Idle', 'Walking', 'Running', 'Wave', 'Attack', 'Spin', 'Jump'];
  const names = { Idle: 'Reposo', Walking: 'Caminar', Running: 'Correr', Wave: 'Saludar', Attack: 'Atacar', Spin: 'Girar', Jump: 'Saltar' };
  const clips = [...order.filter((n) => actions[n]), ...Object.keys(actions).filter((n) => !order.includes(n))];
  for (const name of clips) {
    const b = document.createElement('button');
    b.className = 'anim-btn';
    b.dataset.clip = name;
    b.textContent = names[name] || name;
    b.onclick = () => playClip(name);
    $('anims').append(b);
  }

  const bind = (id, fmt, onInput) => {
    const el = $(id), out = $(id + 'Out');
    const upd = () => {
      if (out) out.textContent = fmt(+el.value);
      onInput?.(+el.value);
    };
    el.addEventListener('input', upd);
    upd();
  };
  bind('speed', (v) => v.toFixed(2) + '×', (v) => { state.speed = v; mixer.timeScale = v; });
  bind('bend', (v) => v.toFixed(1) + ' Hz', sendConfig);
  bind('damp', (v) => v.toFixed(2), sendConfig);
  bind('drag', (v) => v.toFixed(1), sendConfig);
  bind('grav', (v) => v.toFixed(2) + ' m/s²', sendConfig);
  bind('tether', (v) => Math.round(v * 100) + '%', sendConfig);
  bind('wind', (v) => v.toFixed(1), sendConfig);
  bind('windDir', (v) => v + '°', sendConfig);
  bind('turb', (v) => v.toFixed(1), sendConfig);
  $('locomotion').onchange = (e) => {
    state.locomotion = e.target.checked;
    if (!state.locomotion) { character.position.set(0, 0, 0); character.rotation.y = 0; state.angle = 0; physics?.reset(); }
  };
  $('resetCloth').onclick = () => physics?.reset();
  document.querySelectorAll('[data-engine]').forEach((b) => (b.onclick = () => { $('engineNote').textContent = ''; startEngine(b.dataset.engine); }));
  $('showSkel').onchange = (e) => (skelHelper.visible = e.target.checked);
  $('showCloth').onchange = (e) => (debug.cloth.visible = e.target.checked);
  $('showCols').onchange = (e) => (debug.cols.visible = e.target.checked);

  const skel = skinned.skeleton.bones;
  const nSkirt = skel.filter((b) => b.name.startsWith('Skirt_')).length;
  const nEar = skel.filter((b) => b.name.startsWith('Ear_')).length;
  $('boneInfo').innerHTML =
    `<b class="text-stone-200">${skel.length}</b> huesos: ${skel.length - nSkirt - nEar} del cuerpo (Mixamo), ` +
    `<b class="text-amber-200">${nSkirt}</b> de falda movidos por Rapier y <b class="text-amber-200">${nEar}</b> de orejas.`;

  const sel = $('boneSel');
  for (const b of skel.filter((b) => !b.name.startsWith('Skirt_'))) {
    const o = document.createElement('option');
    o.value = b.name;
    o.textContent = b.name.replace('mixamorig', '');
    sel.append(o);
  }
  const syncSliders = () => {
    const d = state.manual.get(findBone(sel.value)) || { x: 0, y: 0, z: 0 };
    for (const ax of ['x', 'y', 'z']) { $('r' + ax).value = d[ax]; $('r' + ax + 'Out').textContent = d[ax] + '°'; }
  };
  sel.onchange = syncSliders;
  for (const ax of ['x', 'y', 'z']) {
    $('r' + ax).addEventListener('input', (e) => {
      const bone = findBone(sel.value);
      const d = state.manual.get(bone) || { x: 0, y: 0, z: 0 };
      d[ax] = +e.target.value;
      state.manual.set(bone, d);
      $('r' + ax + 'Out').textContent = d[ax] + '°';
    });
  }
  $('resetPose').onclick = () => { state.manual.clear(); syncSliders(); };
  sel.value = 'mixamorigHead';
  syncSliders();
}

addEventListener('resize', () => {
  camera.aspect = innerWidth / innerHeight;
  camera.updateProjectionMatrix();
  renderer.setSize(innerWidth, innerHeight);
});

// ------------------------------------------------------------------ main loop
const timer = new THREE.Timer();
let fpsFrames = 0, fpsT0 = performance.now();
const camFollow = new THREE.Vector3();

renderer.setAnimationLoop((now) => {
  timer.update(now);
  const dt = Math.min(timer.getDelta(), 1 / 20);

  mixer.update(dt);
  applyManualPose();
  updateLocomotion(dt);
  character.updateMatrixWorld(true);

  skirt.computeTargets();
  physics?.sendPose(skirt.targets, skirt.capsuleData, skirt.pin);
  skirt.apply();
  updateDebug();

  // keep the orbit target on the character
  camFollow.setFromMatrixPosition(skirt.hips.matrixWorld);
  camFollow.y = 0.95;
  const delta = camFollow.clone().sub(controls.target).multiplyScalar(Math.min(1, dt * 4));
  controls.target.add(delta);
  camera.position.add(delta);
  controls.update();
  sun.position.set(camFollow.x + 3, 6, camFollow.z + 4);
  sun.target.position.copy(camFollow);

  cfgTimer += dt;
  if (cfgTimer > 0.1 && state.velocity.lengthSq() > 0) { cfgTimer = 0; sendConfig(); }
  else if (cfgTimer > 0.1 && state._wasMoving) { cfgTimer = 0; sendConfig(); }
  state._wasMoving = state.velocity.lengthSq() > 0;

  renderer.render(scene, camera);

  fpsFrames++;
  const el = (performance.now() - fpsT0) / 1000;
  if (el >= 0.5) {
    $('fps').textContent = Math.round(fpsFrames / el);
    $('simHz').textContent = Math.round(simCount / el) + (physics?.kind === 'wasm' ? ` · ${physics.stepMs.toFixed(2)} ms` : '');
    fpsFrames = 0; simCount = 0; fpsT0 = performance.now();
  }
});

window.__elf = { scene, skirt, actions, physics, playClip, state, startEngine };
startEngine(params.get('engine') === 'server' ? 'server' : 'wasm');
