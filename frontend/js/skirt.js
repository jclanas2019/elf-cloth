// Skirt rig: turns the Rapier cloth particles into bone matrices.
// particleFrame() mirrors tools/add_bones.py::particle_frame exactly, so the bind pose matches.
import * as THREE from 'three';

const _down = new THREE.Vector3();
const _tan = new THREE.Vector3();
const _x = new THREE.Vector3();
const _y = new THREE.Vector3();
const _z = new THREE.Vector3();

/** Q: array of Vector3 (index c * rings + k). Writes the orthonormal frame of particle (c,k) to out. */
export function particleFrame(Q, chains, rings, c, k, out) {
  const p = Q[c * rings + k];
  if (k + 1 < rings) _down.subVectors(Q[c * rings + k + 1], p);
  else _down.subVectors(p, Q[c * rings + k - 1]);
  _tan.subVectors(Q[Math.min(c + 1, chains - 1) * rings + k], Q[Math.max(c - 1, 0) * rings + k]);
  _y.copy(_down).normalize();
  _x.copy(_tan).addScaledVector(_y, -_tan.dot(_y));
  if (_x.lengthSq() < 1e-12) _x.set(1, 0, 0);
  _x.normalize();
  _z.crossVectors(_x, _y);
  out.makeBasis(_x, _y, _z);
  out.setPosition(p);
  return out;
}

/** Unit direction of the chain at particle i (ring k): towards the next ring, or from the previous. */
function chainDir(Q, i, k, rings, out) {
  if (k + 1 < rings) out.subVectors(Q[i + 1], Q[i]);
  else out.subVectors(Q[i], Q[i - 1]);
  const l = out.length();
  return l > 1e-9 ? out.divideScalar(l) : out.set(0, -1, 0);
}

export class SkirtRig {
  /**
   * @param rig      parsed skirt_rig.json
   * @param skinned  the THREE.SkinnedMesh
   * @param find     (name) => Bone
   */
  constructor(rig, skinned, find) {
    this.rig = rig;
    this.chains = rig.chains;
    this.rings = rig.rings;
    this.n = rig.chains * rig.rings;
    this.skinned = skinned;
    this.skeleton = skinned.skeleton;
    this.hips = find(rig.hipsBone);
    this.rest = rig.restPositions.map((p) => new THREE.Vector3(...p));
    this.bones = rig.bones.map(find);

    const inv = (bone) => this.skeleton.boneInverses[this.skeleton.bones.indexOf(bone)];
    // rigid-follow matrix: hips world * hips inverse-bind (bind matrix is identity in GLTFLoader)
    this.hipsInv = inv(this.hips).clone();
    // K_i = F_rest^-1 * restBoneWorld   so that   boneWorld = F_current * K_i
    const F = new THREE.Matrix4();
    this.K = this.bones.map((b, i) => {
      const c = Math.floor(i / this.rings), k = i % this.rings;
      particleFrame(this.rest, this.chains, this.rings, c, k, F);
      return F.clone().invert().multiply(inv(b).clone().invert());
    });

    this.targets = this.rest.map((v) => v.clone());
    this.sim = this.rest.map((v) => v.clone());
    this.display = this.rest.map((v) => v.clone());
    this.capsules = (rig.colliders || []).map((c) => ({ a: find(c.a), b: find(c.b), r: c.r, trimA: c.trimA || 0 }));
    this.capsuleData = this.capsules.map(() => [0, 0, 0, 0, 0, 0, 0]);
    this.simulated = false;
    this._m = new THREE.Matrix4();
    this._pin = new THREE.Matrix4();
    this._va = new THREE.Vector3();
    this._vb = new THREE.Vector3();
    this._q = new THREE.Quaternion();
    this._rot = new THREE.Matrix4();
  }

  /** Rest -> world matrix of this frame (hips_world * hips_inverse_bind): what the physics needs. */
  get pin() {
    return this._pin;
  }

  /** After the animation pose is applied: rigid-follow targets and leg capsules (world space). */
  computeTargets() {
    this._pin.multiplyMatrices(this.hips.matrixWorld, this.hipsInv);
    for (let i = 0; i < this.n; i++) this.targets[i].copy(this.rest[i]).applyMatrix4(this._pin);
    this.capsules.forEach((c, i) => {
      this._va.setFromMatrixPosition(c.a.matrixWorld);
      this._vb.setFromMatrixPosition(c.b.matrixWorld);
      this._va.lerp(this._vb, c.trimA);
      const d = this.capsuleData[i];
      d[0] = this._va.x; d[1] = this._va.y; d[2] = this._va.z;
      d[3] = this._vb.x; d[4] = this._vb.y; d[5] = this._vb.z; d[6] = c.r;
    });
  }

  /** Flat array from the server. */
  setSimulated(flat) {
    for (let i = 0; i < this.n; i++) this.sim[i].set(flat[3 * i], flat[3 * i + 1], flat[3 * i + 2]);
    this.simulated = true;
  }

  setPhysicsActive(on) {
    this.simulated = this.simulated && on;
    for (const b of this.bones) b.matrixWorldAutoUpdate = !on;
  }

  /** Drive the skirt bones from the latest simulated particles (with latency compensation). */
  apply() {
    if (!this.simulated) {
      for (let i = 0; i < this.n; i++) this.display[i].copy(this.targets[i]);
      return;
    }
    const R = this.rings;
    for (let c = 0; c < this.chains; c++) {
      // the server answers one frame late: shift every chain so its pinned top matches this frame
      const top = c * R;
      const dx = this.targets[top].x - this.sim[top].x;
      const dy = this.targets[top].y - this.sim[top].y;
      const dz = this.targets[top].z - this.sim[top].z;
      for (let k = 0; k < R; k++) {
        const i = top + k;
        this.display[i].set(this.sim[i].x + dx, this.sim[i].y + dy, this.sim[i].z + dz);
      }
    }
    // Each bone = animated (rigid) frame of its particle, swung so its chain direction matches the
    // simulated cloth. The twist comes from the animation, so a folded cloth can never flip a bone
    // around its own axis (that is what tore the mesh into shards).
    for (let i = 0; i < this.n; i++) {
      const c = Math.floor(i / R), k = i % R;
      particleFrame(this.targets, this.chains, R, c, k, this._m);
      chainDir(this.targets, i, k, R, this._va);
      chainDir(this.display, i, k, R, this._vb);
      this._q.setFromUnitVectors(this._va, this._vb);
      this._m.premultiply(this._rot.makeRotationFromQuaternion(this._q));
      this._m.setPosition(this.display[i]);
      this.bones[i].matrixWorld.multiplyMatrices(this._m, this.K[i]);
    }
  }
}
