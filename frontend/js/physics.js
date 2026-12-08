// WebSocket link to the native Rust / Bevy / Rapier cloth server.
//
// Wire format: Protocol Buffers (proto/elf_cloth.proto, loaded at runtime with protobufjs),
// negotiated with the WebSocket subprotocol "elf-cloth.v1.proto". If protobufjs or the schema
// cannot be loaded, the link falls back to the equivalent JSON messages ("elf-cloth.v1.json").
const SUB_PROTO = 'elf-cloth.v1.proto';
const SUB_JSON = 'elf-cloth.v1.json';
const SCHEMA_URL = './proto/elf_cloth.proto';

let codecPromise = null;
/** Loads the .proto once; resolves to { Client, Server } message types or null. */
function loadCodec() {
  codecPromise ??= (async () => {
    try {
      if (new URLSearchParams(location.search).get('wire') === 'json') throw new Error('?wire=json');
      if (!window.protobuf) throw new Error('protobufjs not loaded');
      const root = await window.protobuf.load(SCHEMA_URL);
      return {
        Client: root.lookupType('elf_cloth.v1.ClientMessage'),
        Server: root.lookupType('elf_cloth.v1.ServerMessage'),
      };
    } catch (e) {
      console.warn('protobuf unavailable, using JSON:', e);
      return null;
    }
  })();
  return codecPromise;
}

export class PhysicsLink {
  constructor(url, { onHello, onCloth, onStatus } = {}) {
    this.kind = 'server';
    this.closed = false;
    this.url = url;
    this.onHello = onHello || (() => {});
    this.onCloth = onCloth || (() => {});
    this.onStatus = onStatus || (() => {});
    this.ws = null;
    this.codec = null;
    this.encoding = null; // 'protobuf' | 'json' once connected
    this.connected = false;
    this.framesIn = 0;
    this.bytesOut = 0;
    this.bytesIn = 0;
    this.lastConfig = null;
    this._pin = new Float32Array(16);
    this._c = new Float32Array(0);
    this.onStatus('connecting');
    loadCodec().then((codec) => {
      this.codec = codec;
      this.connect();
    });
  }

  connect() {
    if (this.closed) return;
    this.onStatus('connecting');
    const ws = new WebSocket(this.url, this.codec ? [SUB_PROTO, SUB_JSON] : [SUB_JSON]);
    ws.binaryType = 'arraybuffer';
    this.ws = ws;
    ws.onopen = () => {
      this.encoding = ws.protocol === SUB_PROTO && this.codec ? 'protobuf' : 'json';
      this.connected = true;
      this.onStatus('online');
      if (this.lastConfig) this.send(this.lastConfig);
    };
    ws.onmessage = (e) => {
      const m = this.decode(e.data);
      if (!m) return;
      if (m.type === 'hello') this.onHello({ ...m, protocol: this.encoding });
      else if (m.type === 'cloth') {
        this.framesIn++;
        this.onCloth(m);
      }
    };
    ws.onclose = () => {
      if (this.closed) return;
      const was = this.connected;
      this.connected = false;
      this.onStatus('offline', was);
      setTimeout(() => this.connect(), 1500);
    };
    ws.onerror = () => ws.close();
  }

  /** Server frame (binary protobuf or JSON text) -> { type: 'hello' | 'cloth', ... } */
  decode(data) {
    if (typeof data === 'string') {
      this.bytesIn += data.length;
      return JSON.parse(data);
    }
    this.bytesIn += data.byteLength;
    const m = this.codec.Server.decode(new Uint8Array(data));
    if (m.hello) return { type: 'hello', chains: m.hello.chains, rings: m.hello.rings, engine: m.hello.engine };
    if (m.cloth) return { type: 'cloth', frame: m.cloth.frame, p: m.cloth.positions };
    return null;
  }

  /** Message in the JSON shape ({ type: 'pose' | 'config' | 'reset', ... }) -> wire. */
  send(obj) {
    if (!this.connected || this.ws.readyState !== WebSocket.OPEN) return;
    if (this.encoding === 'protobuf') {
      const { type, ...body } = obj;
      const payload = type === 'reset' ? { reset: {} } : { [type]: body };
      const bytes = this.codec.Client.encode(this.codec.Client.create(payload)).finish();
      this.bytesOut += bytes.byteLength;
      this.ws.send(bytes);
    } else {
      const text = JSON.stringify(obj);
      this.bytesOut += text.length;
      this.ws.send(text);
    }
  }

  /**
   * Compact pose: the hips `pin` matrix (THREE.Matrix4, hips_world * hips_inverse_bind) and the
   * leg capsules. The server expands the matrix into the 84 targets itself (68 bytes per message
   * in protobuf instead of ~1 KB). `targets` is only used by servers too old to know `pin`.
   */
  sendPose(targets, capsules, pin) {
    if (!this.connected || this.ws.bufferedAmount > 64 * 1024) return; // don't queue stale poses
    if (this.encoding === 'protobuf') {
      this._pin.set(pin.elements);
      if (this._c.length !== capsules.length * 7) this._c = new Float32Array(capsules.length * 7);
      capsules.forEach((c, i) => this._c.set(c, 7 * i));
      this.send({ type: 'pose', pin: this._pin, capsules: this._c });
      return;
    }
    this.send({ type: 'pose', pin: pin.elements.map((v) => +v.toFixed(5)), capsules });
  }

  sendConfig(cfg) {
    this.lastConfig = { type: 'config', ...cfg };
    this.send(this.lastConfig);
  }

  reset() {
    this.send({ type: 'reset' });
  }

  /** Stop for good (switching to the WASM engine). */
  close() {
    this.closed = true;
    this.connected = false;
    this.ws?.close();
  }
}
