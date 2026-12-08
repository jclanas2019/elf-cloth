// The same Bevy + Rapier cloth, compiled to WebAssembly, running in a Web Worker
// (js/cloth-worker.js) so the physics never competes with rendering on the main thread.
// Same interface as PhysicsLink (physics.js).
export class WasmPhysics {
  /** Resolves to null when the WASM build is missing (start.sh / start.bat build it). */
  static async create(rigText, handlers) {
    let worker;
    try {
      worker = new Worker(new URL('./cloth-worker.js', import.meta.url), { type: 'module' });
    } catch (e) {
      console.warn('module workers not supported:', e);
      return null;
    }
    const first = await new Promise((resolve) => {
      const timeout = setTimeout(() => resolve({ type: 'error', message: 'timeout' }), 20000);
      worker.onmessage = (e) => { clearTimeout(timeout); resolve(e.data); };
      worker.onerror = (e) => { e.preventDefault?.(); clearTimeout(timeout); resolve({ type: 'error', message: e.message || 'worker error' }); };
      worker.postMessage({ type: 'init', rig: rigText });
    });
    if (first.type !== 'ready') {
      console.warn('WASM physics not available:', first.message);
      worker.terminate();
      return null;
    }
    return new WasmPhysics(worker, first, handlers);
  }

  constructor(worker, hello, { onHello, onCloth, onStatus } = {}) {
    this.kind = 'wasm';
    this.worker = worker;
    this.onCloth = onCloth || (() => {});
    this.onStatus = onStatus || (() => {});
    this.connected = true;
    this.stepMs = 0;
    worker.onmessage = (e) => {
      const m = e.data;
      if (m.type === 'cloth') {
        this.stepMs = this.stepMs * 0.9 + m.stepMs * 0.1;
        this.onCloth(m);
      } else if (m.type === 'error') {
        console.error('cloth worker:', m.message);
      }
    };
    onHello?.({ chains: hello.chains, rings: hello.rings, engine: hello.engine });
    this.onStatus('online');
  }

  /** `pin`: THREE.Matrix4 (hips_world * hips_inverse_bind); `targets` are not needed here. */
  sendPose(targets, capsules, pin) {
    const p = Float32Array.from(pin.elements);
    const c = new Float32Array(capsules.length * 7);
    capsules.forEach((cap, i) => c.set(cap, 7 * i));
    this.worker.postMessage({ type: 'pose', pin: p, capsules: c }, [p.buffer, c.buffer]);
  }

  sendConfig(cfg) {
    this.worker.postMessage({ type: 'config', json: JSON.stringify(cfg) });
  }

  reset() {
    this.worker.postMessage({ type: 'reset' });
  }

  close() {
    this.connected = false;
    this.worker.postMessage({ type: 'close' });
    setTimeout(() => this.worker.terminate(), 100);
  }
}
