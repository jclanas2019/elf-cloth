// Web Worker that runs the WASM cloth (Bevy + Rapier) off the main thread.
// The page posts poses and settings; the worker steps the simulation at 60 Hz on its own clock
// and posts the particle positions back (transferred, no copy).
import init, { ClothSim } from '../wasm/elf_cloth_wasm.js';

let sim = null;
let timer = 0;
let last = 0;

self.onmessage = async (e) => {
  const m = e.data;
  switch (m.type) {
    case 'init':
      try {
        await init();
        sim = new ClothSim(m.rig);
        self.postMessage({ type: 'ready', chains: sim.chains, rings: sim.rings, engine: sim.engine });
        last = performance.now();
        timer = setInterval(tick, 1000 / 60);
      } catch (err) {
        self.postMessage({ type: 'error', message: String(err && err.message ? err.message : err) });
      }
      break;
    case 'pose':
      sim?.pushPoseMatrix(m.pin, m.capsules);
      break;
    case 'config':
      sim?.setConfig(m.json);
      break;
    case 'reset':
      sim?.reset();
      break;
    case 'close':
      clearInterval(timer);
      sim?.free();
      sim = null;
      self.close();
      break;
  }
};

function tick() {
  if (!sim) return;
  const now = performance.now();
  const dt = (now - last) / 1000;
  last = now;
  if (sim.step(dt)) {
    const p = sim.positions(); // Float32Array copied out of WASM memory: safe to transfer
    self.postMessage({ type: 'cloth', frame: sim.frame, p, stepMs: performance.now() - now }, [p.buffer]);
  }
}
