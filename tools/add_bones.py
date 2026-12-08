"""
Adds bones and animations to the Meshy elf warrior GLB.

  * 84 skirt bones  (12 chains around the hips x 7 rings): the skirt vertices are re-weighted to
    them. At runtime the Rapier cloth (Rust/Bevy backend) moves these bones.
  * 2 ear bones (Ear_L / Ear_R) weighted to the pointy elf ears.
  * 5 new animations authored procedurally: Idle, Wave, Attack, Spin, Jump
    (the original Running / Walking are kept).

Usage:  python3 add_bones.py input.glb output.glb skirt_rig.json
"""
import sys, json, os
import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from glb import GLB, trs, quat_to_mat, mat_to_quat, axis_angle, qmul

NA, NV = 12, 7                      # chains around, rings down
THETA0, THETA1 = 28.0, 332.0        # skirt wraps around the back, open at the front (0 deg = +Z)
BONE_SCALE = 0.01                   # same world scale as the Mixamo bones (Armature is scaled 0.01)


def smoothstep(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def seg_dist(p, a, b):
    ab = b - a
    t = np.clip(((p - a) @ ab) / (ab @ ab), 0, 1)
    return np.linalg.norm(p - (a + t[:, None] * ab), axis=1)


def particle_frame(R, c, k):
    """Orthonormal frame of skirt particle (c,k). Mirrors frontend/js/skirt.js exactly."""
    na, nv = R.shape[:2]
    p = R[c, k]
    down = R[c, k + 1] - p if k + 1 < nv else p - R[c, k - 1]
    tan = R[min(c + 1, na - 1), k] - R[max(c - 1, 0), k]
    y = down / np.linalg.norm(down)
    x = tan - y * (tan @ y)
    x /= np.linalg.norm(x)
    z = np.cross(x, y)
    M = np.eye(4)
    M[:3, 0], M[:3, 1], M[:3, 2], M[:3, 3] = x, y, z, p
    return M


def main(src, dst, rig_path):
    g = GLB(src)
    J = g.j
    nodes = J["nodes"]
    skin = J["skins"][0]
    prim = J["meshes"][0]["primitives"][0]
    P = g.read(prim["attributes"]["POSITION"]).astype(float)
    JO = g.read(prim["attributes"]["JOINTS_0"]).astype(int)
    WO = g.read(prim["attributes"]["WEIGHTS_0"]).astype(float)
    W = g.world()
    wp = lambda n: W[g.node_index("mixamorig:" + n)][:3, 3]
    hips = g.node_index("mixamorig:Hips")
    head = g.node_index("mixamorig:Head")
    hc = wp("Hips")

    # ------------------------------------------------------------------ skirt detection
    segs = []
    for s in ("Left", "Right"):
        segs += [(wp(s + "UpLeg"), wp(s + "Leg")), (wp(s + "Leg"), wp(s + "Foot")), (wp(s + "Foot"), wp(s + "ToeBase"))]
    dleg = np.min([seg_dist(P, a, b) for a, b in segs], axis=0)
    # boot heels stick out behind the foot bone: never skirt
    heel = np.zeros(len(P), bool)
    for s in ("Left", "Right"):
        f = wp(s + "Foot")
        heel |= (P[:, 1] < 0.2) & (np.hypot(P[:, 0] - f[0], P[:, 2] - f[2]) < 0.12)
    cand = (dleg > 0.08) & (P[:, 1] < 1.0) & (P[:, 1] > 0.04) & ~heel
    skirt_hard = (dleg > 0.10) & (P[:, 1] < 1.0) & (P[:, 1] > 0.04) & ~heel
    y_top = float(np.percentile(P[skirt_hard, 1], 99.5))
    y_bot = float(P[skirt_hard, 1].min())
    ang = np.degrees(np.arctan2(P[:, 0] - hc[0], P[:, 2] - hc[2])) % 360.0
    rad = np.hypot(P[:, 0] - hc[0], P[:, 2] - hc[2])

    thetas = np.linspace(THETA0, THETA1, NA)
    ys = np.linspace(y_top, y_bot, NV)
    dth, dy = thetas[1] - thetas[0], ys[0] - ys[1]

    # rest radius of each particle = median radius of skirt verts around it
    Rr = np.full((NA, NV), np.nan)
    for c in range(NA):
        for k in range(NV):
            da = np.abs((ang - thetas[c] + 180) % 360 - 180)
            m = skirt_hard & (da < dth * 0.75) & (np.abs(P[:, 1] - ys[k]) < dy * 0.75)
            if m.sum() >= 4:
                Rr[c, k] = np.percentile(rad[m], 70)
    for k in range(NV):                                   # fill holes along each ring
        row = Rr[:, k]
        ok = ~np.isnan(row)
        Rr[:, k] = np.interp(np.arange(NA), np.where(ok)[0], row[ok]) if ok.any() else 0.2
    for k in range(1, NV):                                # skirt never narrows going down
        Rr[:, k] = np.maximum(Rr[:, k], Rr[:, k - 1])
    rest = np.zeros((NA, NV, 3))
    for c in range(NA):
        t = np.radians(thetas[c])
        for k in range(NV):
            rest[c, k] = [hc[0] + np.sin(t) * Rr[c, k], ys[k], hc[2] + np.cos(t) * Rr[c, k]]

    # ------------------------------------------------------------------ new joints
    joints = list(skin["joints"])
    ibm = list(g.read(skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1))

    def add_bone(name, parent, world_m):
        L = np.linalg.inv(W[parent]) @ world_m
        sc = np.linalg.norm(L[:3, :3], axis=0)
        q = mat_to_quat(L[:3, :3] / sc)
        nodes.append({"name": name, "translation": L[:3, 3].tolist(), "rotation": q.tolist(), "scale": sc.tolist()})
        ni = len(nodes) - 1
        nodes[parent].setdefault("children", []).append(ni)
        joints.append(ni)
        ibm.append(np.linalg.inv(world_m))
        W[ni] = world_m
        return len(joints) - 1, ni

    S = np.diag([BONE_SCALE, BONE_SCALE, BONE_SCALE, 1.0])
    skirt_j = np.zeros((NA, NV), int)
    skirt_names = []
    for c in range(NA):
        for k in range(NV):
            name = f"Skirt_c{c:02d}_r{k}"
            jidx, _ = add_bone(name, hips, particle_frame(rest, c, k) @ S)
            skirt_j[c, k] = jidx
            skirt_names.append(name)

    # ears: base at the side of the head, oriented like the head bone
    ear = (np.abs(P[:, 0]) > 0.09) & (P[:, 1] > 1.52) & (P[:, 1] < 1.595) & (P[:, 2] > -0.03) & (P[:, 2] < 0.07)
    col = None
    try:
        from glb import vertex_colors
        col = vertex_colors(g)
        ear &= (col[:, 0] - col[:, 2] > 20) & (col[:, 2] > 120) & (col[:, 0] > col[:, 1] + 10)
    except Exception:
        pass
    ear_j = {}
    for side, sgn in (("L", 1), ("R", -1)):
        m = ear & (np.sign(P[:, 0]) == sgn)
        base = np.array([sgn * 0.092, P[m, 1].mean(), P[m, 2].mean()])
        Mh = W[head].copy()
        Mh[:3, 3] = base
        ear_j[side], _ = add_bone(f"Ear_{side}", head, Mh)

    # ------------------------------------------------------------------ re-weight
    infl = [dict() for _ in range(len(P))]
    for v in range(len(P)):
        for k in range(4):
            if WO[v, k] > 0:
                infl[v][JO[v, k]] = infl[v].get(JO[v, k], 0) + WO[v, k]

    f_skirt = smoothstep(0.08, 0.12, dleg) * cand
    for v in np.where(f_skirt > 0)[0]:
        u = np.clip((ang[v] - THETA0) / dth, 0, NA - 1 - 1e-6)
        w = np.clip((y_top - P[v, 1]) / dy, 0, NV - 1 - 1e-6)
        c0, k0 = int(u), int(w)
        fu, fw = u - c0, w - k0
        sk = {skirt_j[c0, k0]: (1 - fu) * (1 - fw), skirt_j[c0 + 1, k0]: fu * (1 - fw),
              skirt_j[c0, k0 + 1]: (1 - fu) * fw, skirt_j[c0 + 1, k0 + 1]: fu * fw}
        f = f_skirt[v]
        new = {j: x * (1 - f) for j, x in infl[v].items()}
        for j, x in sk.items():
            new[j] = new.get(j, 0) + x * f
        infl[v] = new

    for side, sgn in (("L", 1), ("R", -1)):
        m = ear & (np.sign(P[:, 0]) == sgn)
        for v in np.where(m)[0]:
            f = float(smoothstep(0.093, 0.105, abs(P[v, 0])))
            new = {j: x * (1 - f) for j, x in infl[v].items()}
            new[ear_j[side]] = new.get(ear_j[side], 0) + f
            infl[v] = new

    JN = np.zeros((len(P), 4), np.uint8)
    WN = np.zeros((len(P), 4), np.float32)
    for v in range(len(P)):
        top = sorted(infl[v].items(), key=lambda kv: -kv[1])[:4]
        s = sum(x for _, x in top)
        for i, (j, x) in enumerate(top):
            JN[v, i] = j
            WN[v, i] = x / s
    prim["attributes"]["JOINTS_0"] = g.add(JN, 5121, "VEC4", 34962)
    prim["attributes"]["WEIGHTS_0"] = g.add(WN, 5126, "VEC4", 34962)
    skin["joints"] = joints
    skin["inverseBindMatrices"] = g.add(np.stack(ibm).transpose(0, 2, 1).reshape(-1, 16), 5126, "MAT4")

    # ------------------------------------------------------------------ animations
    add_animations(g, ear_j_nodes={s: joints[ear_j[s]] for s in ear_j})

    J["asset"]["generator"] = "elf-cloth add_bones.py (from Meshy / Blender export)"
    g.save(dst)

    rig = {
        "hipsBone": "mixamorig:Hips",
        "chains": NA, "rings": NV,
        "thetaRangeDeg": [THETA0, THETA1],
        "boneScale": BONE_SCALE,
        "bones": skirt_names,                                  # index = c * rings + k
        "restPositions": rest.reshape(-1, 3).round(5).tolist(),   # model space, metres
        "pinned": [c * NV for c in range(NA)],                 # top ring follows the hips
        "colliders": [                                         # bone capsules for the cloth
            {"a": "mixamorig:LeftUpLeg", "b": "mixamorig:LeftLeg", "r": 0.075, "trimA": 0.15},
            {"a": "mixamorig:LeftLeg", "b": "mixamorig:LeftFoot", "r": 0.055, "trimA": 0.0},
            {"a": "mixamorig:RightUpLeg", "b": "mixamorig:RightLeg", "r": 0.075, "trimA": 0.15},
            {"a": "mixamorig:RightLeg", "b": "mixamorig:RightFoot", "r": 0.055, "trimA": 0.0},
            {"a": "mixamorig:LeftFoot", "b": "mixamorig:LeftToeBase", "r": 0.045, "trimA": 0.0},
            {"a": "mixamorig:RightFoot", "b": "mixamorig:RightToeBase", "r": 0.045, "trimA": 0.0},
        ],
        "earBones": ["Ear_L", "Ear_R"],
    }
    json.dump(rig, open(rig_path, "w"), indent=1)
    print(f"skirt verts: {(f_skirt > 0).sum()}  ear verts: {ear.sum()}  joints: {len(joints)}  y_top={y_top:.3f} y_bot={y_bot:.3f}")


# ====================================================================== animation authoring
BONES = ["Hips", "Spine", "Spine1", "Spine2", "Neck", "Head", "LeftShoulder", "LeftArm", "LeftForeArm", "LeftHand",
         "RightShoulder", "RightArm", "RightForeArm", "RightHand", "LeftUpLeg", "LeftLeg", "LeftFoot", "LeftToeBase",
         "RightUpLeg", "RightLeg", "RightFoot", "RightToeBase"]
X, Y, Z = (1, 0, 0), (0, 1, 0), (0, 0, 1)
D = np.radians


def arms_down(p, amt=1.0, elbow=12):
    """From the T-pose to relaxed arms. +X is the character's left side, +Z its front."""
    p["LeftArm"] = [(Z, D(-72 * amt))]
    p["RightArm"] = [(Z, D(72 * amt))]
    p["LeftForeArm"] = [(Y, D(-elbow))]
    p["RightForeArm"] = [(Y, D(elbow))]
    return p


def pose_idle(t, T):
    s = np.sin(2 * np.pi * t / T)
    p = arms_down({}, elbow=14 + 4 * s)
    p["Spine1"] = [(X, D(1.5 * s))]
    p["Spine2"] = [(X, D(1.5 * s))]
    p["Head"] = [(Y, D(6 * np.sin(2 * np.pi * t / T * 0.5))), (X, D(-2 * s))]
    p["LeftArm"].append((X, D(3 * s)))
    p["RightArm"].append((X, D(-3 * s)))
    twitch = np.exp(-((t - 1.9) / 0.08) ** 2) + np.exp(-((t - 2.2) / 0.08) ** 2)
    p["Ear_L"] = [(Z, D(14 * twitch))]
    p["Ear_R"] = [(Z, D(-14 * twitch))]
    return p, (0, -0.4 * (1 - s) * 0.5, 0)


def pose_wave(t, T):
    w = np.sin(2 * np.pi * t / T * 2)
    p = arms_down({})
    p["RightArm"] = [(Z, D(-25)), (Y, D(15))]             # upper arm a bit above horizontal
    p["RightForeArm"] = [(Z, D(-75 + 28 * w))]            # forearm up, waving
    p["RightHand"] = [(Z, D(10 * w))]
    p["Spine2"] = [(Z, D(4)), (Y, D(-8))]
    p["Head"] = [(Z, D(-6 + 3 * w)), (Y, D(-10))]
    p["Ear_L"] = [(Z, D(8 * max(0, w)))]
    p["Ear_R"] = [(Z, D(-8 * max(0, w)))]
    return p, (0, 0, 0)


def pose_attack(t, T):
    # wind up (0-0.35) -> strike (0.35-0.5) -> hold -> recover
    def env(a, b, x):
        return float(smoothstep(a, b, x))
    wind = env(0.0, 0.35, t / T) * (1 - env(0.38, 0.5, t / T))
    hit = env(0.38, 0.5, t / T) * (1 - env(0.75, 1.0, t / T))
    p = arms_down({})
    p["Spine"] = [(Y, D(-25 * wind + 30 * hit))]
    p["Spine2"] = [(Y, D(-10 * wind + 12 * hit))]
    p["Head"] = [(Y, D(25 * wind - 35 * hit))]
    p["RightArm"] = [(Z, D(72 * (1 - wind - hit) + 10 * wind)), (Y, D(-50 * wind + 90 * hit))]
    p["RightForeArm"] = [(Y, D(12 + 90 * wind - 5 * hit))]
    p["LeftArm"] = [(Z, D(-72 + 40 * hit)), (Y, D(-30 * hit))]
    p["LeftForeArm"] = [(Y, D(-12 - 60 * hit))]
    p["LeftUpLeg"] = [(X, D(-25 * hit))]
    p["LeftLeg"] = [(X, D(35 * hit))]
    p["RightUpLeg"] = [(X, D(18 * hit))]
    p["Ear_L"] = [(Z, D(-12 * hit))]
    p["Ear_R"] = [(Z, D(12 * hit))]
    return p, (0, -8 * hit, 6 * hit)


def pose_spin(t, T):
    a = 2 * np.pi * t / T
    p = arms_down({}, amt=0.55, elbow=20)
    p["Hips"] = [(Y, a)]
    p["Spine"] = [(Z, D(-4))]
    p["Head"] = [(Y, D(-20)), (X, D(-6))]
    p["LeftUpLeg"] = [(Z, D(4))]
    p["RightUpLeg"] = [(Z, D(-4))]
    p["Ear_L"] = [(Y, D(-15))]
    p["Ear_R"] = [(Y, D(15))]
    return p, (0, 2 * np.sin(2 * a), 0)


def pose_jump(t, T):
    u = t / T
    crouch = float(smoothstep(0.0, 0.25, u) * (1 - smoothstep(0.28, 0.36, u)) + smoothstep(0.78, 0.86, u) * (1 - smoothstep(0.88, 1.0, u)))
    air = float(np.clip(np.sin(np.pi * (u - 0.32) / 0.5), 0, 1)) if 0.32 < u < 0.82 else 0.0
    p = arms_down({}, amt=1 - 0.9 * air, elbow=12 + 30 * crouch)
    p["LeftArm"].append((X, D(-30 * crouch + 20 * air)))
    p["RightArm"].append((X, D(-30 * crouch + 20 * air)))
    for s in ("Left", "Right"):
        p[s + "UpLeg"] = [(X, D(-45 * crouch - 20 * air))]
        p[s + "Leg"] = [(X, D(90 * crouch + 45 * air))]
        p[s + "Foot"] = [(X, D(-45 * crouch - 15 * air))]
    p["Spine"] = [(X, D(18 * crouch - 6 * air))]
    p["Head"] = [(X, D(-10 * crouch - 8 * air))]
    p["Ear_L"] = [(Z, D(-18 * air))]
    p["Ear_R"] = [(Z, D(18 * air))]
    # hips offset in Armature units (cm)
    return p, (0, -17 * crouch + 45 * air, 0)


def add_animations(g, ear_j_nodes):
    J = g.j
    nodes = J["nodes"]
    W = g.world()
    idx = {b: g.node_index("mixamorig:" + b) for b in BONES}
    idx["Ear_L"], idx["Ear_R"] = ear_j_nodes["L"], ear_j_nodes["R"]
    par = g.parents()

    def rot_of(M):
        R = M[:3, :3]
        return mat_to_quat(R / np.linalg.norm(R, axis=0))

    rest_world_q = {b: rot_of(W[par[i]]) for b, i in idx.items()}       # parent rest rotation
    rest_local_q = {b: np.array(nodes[i].get("rotation", [0, 0, 0, 1]), float) for b, i in idx.items()}
    hips_t = np.array(nodes[idx["Hips"]]["translation"], float)

    def inv(q):
        return np.array([-q[0], -q[1], -q[2], q[3]])

    for name, fn, T in (("Idle", pose_idle, 3.0), ("Wave", pose_wave, 1.6), ("Attack", pose_attack, 1.4),
                        ("Spin", pose_spin, 1.4), ("Jump", pose_jump, 1.6)):
        times = np.arange(0, T + 1e-6, 1 / 30.0).astype(np.float32)
        tracks = {b: [] for b in idx}
        hips_tr = []
        for t in times:
            pose, off = fn(float(t), T)
            for b in idx:
                dq = np.array([0, 0, 0, 1.0])
                for ax, a in pose.get(b, []):
                    dq = qmul(axis_angle(ax, a), dq)
                Pq = rest_world_q[b]
                q = qmul(qmul(qmul(inv(Pq), dq), Pq), rest_local_q[b])
                if tracks[b] and np.dot(tracks[b][-1], q) < 0:
                    q = -q
                tracks[b].append(q / np.linalg.norm(q))
            hips_tr.append(hips_t + np.array(off))
        tin = g.add(times[:, None], 5126, "SCALAR", minmax=True)
        anim = {"name": name, "channels": [], "samplers": []}
        for b, qs in tracks.items():
            out = g.add(np.array(qs), 5126, "VEC4")
            anim["samplers"].append({"input": tin, "output": out, "interpolation": "LINEAR"})
            anim["channels"].append({"sampler": len(anim["samplers"]) - 1, "target": {"node": idx[b], "path": "rotation"}})
        out = g.add(np.array(hips_tr), 5126, "VEC3")
        anim["samplers"].append({"input": tin, "output": out, "interpolation": "LINEAR"})
        anim["channels"].append({"sampler": len(anim["samplers"]) - 1, "target": {"node": idx["Hips"], "path": "translation"}})
        J["animations"].append(anim)


if __name__ == "__main__":
    main(*sys.argv[1:4])
