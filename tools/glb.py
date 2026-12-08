"""Minimal glTF/GLB helpers: read/write, accessors, world matrices, CPU skinning, preview render."""
import json, struct, io
import numpy as np

CT = {5120: np.int8, 5121: np.uint8, 5122: np.int16, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
NC = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}


class GLB:
    def __init__(self, path):
        d = open(path, "rb").read()
        jl = struct.unpack("<I", d[12:16])[0]
        self.j = json.loads(d[20:20 + jl])
        bl = struct.unpack("<I", d[20 + jl:24 + jl])[0]
        self.bin = bytearray(d[28 + jl:28 + jl + bl])

    # ---------- accessors ----------
    def read(self, ai):
        a = self.j["accessors"][ai]
        bv = self.j["bufferViews"][a["bufferView"]]
        dt = np.dtype(CT[a["componentType"]])
        n = NC[a["type"]]
        off = bv.get("byteOffset", 0) + a.get("byteOffset", 0)
        stride = bv.get("byteStride", 0)
        if stride and stride != dt.itemsize * n:
            raw = np.frombuffer(self.bin, np.uint8, count=stride * a["count"], offset=off).reshape(a["count"], stride)
            arr = raw[:, : dt.itemsize * n].copy().view(dt).reshape(a["count"], n)
        else:
            arr = np.frombuffer(self.bin, dt, count=a["count"] * n, offset=off).reshape(a["count"], n).copy()
        return arr

    def add(self, arr, ctype, atype, target=None, minmax=False):
        """Append data as new bufferView+accessor; returns accessor index."""
        arr = np.ascontiguousarray(arr.astype(CT[ctype]))
        while len(self.bin) % 4:
            self.bin.append(0)
        off = len(self.bin)
        self.bin += arr.tobytes()
        bv = {"buffer": 0, "byteOffset": off, "byteLength": arr.nbytes}
        if target:
            bv["target"] = target
        self.j["bufferViews"].append(bv)
        acc = {"bufferView": len(self.j["bufferViews"]) - 1, "componentType": ctype,
               "count": int(arr.shape[0]), "type": atype}
        if minmax:
            acc["min"] = arr.min(0).tolist()
            acc["max"] = arr.max(0).tolist()
        self.j["accessors"].append(acc)
        return len(self.j["accessors"]) - 1

    def save(self, path):
        while len(self.bin) % 4:
            self.bin.append(0)
        self.j["buffers"][0]["byteLength"] = len(self.bin)
        js = json.dumps(self.j, separators=(",", ":")).encode()
        while len(js) % 4:
            js += b" "
        out = io.BytesIO()
        total = 12 + 8 + len(js) + 8 + len(self.bin)
        out.write(struct.pack("<III", 0x46546C67, 2, total))
        out.write(struct.pack("<II", len(js), 0x4E4F534A)); out.write(js)
        out.write(struct.pack("<II", len(self.bin), 0x004E4942)); out.write(self.bin)
        open(path, "wb").write(out.getvalue())

    # ---------- nodes ----------
    def node_index(self, name):
        for i, n in enumerate(self.j["nodes"]):
            if n.get("name") == name:
                return i
        raise KeyError(name)

    def parents(self):
        p = {}
        for i, n in enumerate(self.j["nodes"]):
            for c in n.get("children", []):
                p[c] = i
        return p

    def world(self, overrides=None):
        """World matrices of all nodes. overrides: {node: (t, r, s)} local TRS."""
        overrides = overrides or {}
        par = self.parents()
        W = {}

        def get(i):
            if i in W:
                return W[i]
            n = self.j["nodes"][i]
            t, r, s = overrides.get(i, (n.get("translation", [0, 0, 0]), n.get("rotation", [0, 0, 0, 1]), n.get("scale", [1, 1, 1])))
            L = trs(t, r, s)
            W[i] = get(par[i]) @ L if i in par else L
            return W[i]

        for i in range(len(self.j["nodes"])):
            get(i)
        return W


# ---------- math ----------
def quat_to_mat(q):
    x, y, z, w = q
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)]])


def mat_to_quat(m):
    t = np.trace(m)
    if t > 0:
        s = np.sqrt(t + 1.0) * 2
        w = 0.25 * s; x = (m[2, 1] - m[1, 2]) / s; y = (m[0, 2] - m[2, 0]) / s; z = (m[1, 0] - m[0, 1]) / s
    elif m[0, 0] > m[1, 1] and m[0, 0] > m[2, 2]:
        s = np.sqrt(1.0 + m[0, 0] - m[1, 1] - m[2, 2]) * 2
        w = (m[2, 1] - m[1, 2]) / s; x = 0.25 * s; y = (m[0, 1] + m[1, 0]) / s; z = (m[0, 2] + m[2, 0]) / s
    elif m[1, 1] > m[2, 2]:
        s = np.sqrt(1.0 + m[1, 1] - m[0, 0] - m[2, 2]) * 2
        w = (m[0, 2] - m[2, 0]) / s; x = (m[0, 1] + m[1, 0]) / s; y = 0.25 * s; z = (m[1, 2] + m[2, 1]) / s
    else:
        s = np.sqrt(1.0 + m[2, 2] - m[0, 0] - m[1, 1]) * 2
        w = (m[1, 0] - m[0, 1]) / s; x = (m[0, 2] + m[2, 0]) / s; y = (m[1, 2] + m[2, 1]) / s; z = 0.25 * s
    q = np.array([x, y, z, w]); return q / np.linalg.norm(q)


def axis_angle(axis, ang):
    axis = np.asarray(axis, float); axis /= np.linalg.norm(axis)
    s = np.sin(ang / 2)
    return np.array([axis[0] * s, axis[1] * s, axis[2] * s, np.cos(ang / 2)])


def qmul(a, b):
    ax, ay, az, aw = a; bx, by, bz, bw = b
    return np.array([aw * bx + ax * bw + ay * bz - az * by,
                     aw * by - ax * bz + ay * bw + az * bx,
                     aw * bz + ax * by - ay * bx + az * bw,
                     aw * bw - ax * bx - ay * by - az * bz])


def trs(t, r, s):
    M = np.eye(4)
    M[:3, :3] = quat_to_mat(r) * np.asarray(s)[None, :]
    M[:3, 3] = t
    return M


# ---------- skinning + render ----------
def skin_positions(g, overrides=None):
    prim = g.j["meshes"][0]["primitives"][0]
    P = g.read(prim["attributes"]["POSITION"]).astype(float)
    J = g.read(prim["attributes"]["JOINTS_0"]).astype(int)
    Wt = g.read(prim["attributes"]["WEIGHTS_0"]).astype(float)
    skin = g.j["skins"][0]
    IBM = g.read(skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)
    W = g.world(overrides)
    JM = np.stack([W[n] @ IBM[k] for k, n in enumerate(skin["joints"])])
    Ph = np.c_[P, np.ones(len(P))]
    out = np.zeros((len(P), 3))
    for k in range(4):
        m = JM[J[:, k]]
        out += Wt[:, k:k + 1] * np.einsum("nij,nj->ni", m, Ph)[:, :3]
    return out


def render(g, pos, path, view="front", size=420, colors=None, extra_pts=None):
    from PIL import Image
    prim = g.j["meshes"][0]["primitives"][0]
    idx = g.read(prim["indices"]).reshape(-1, 3)
    if colors is None:
        colors = np.full((len(pos), 3), 200.0)
    if view == "front":
        X, Y, Z = pos[:, 0], pos[:, 1], pos[:, 2]
    elif view == "back":
        X, Y, Z = -pos[:, 0], pos[:, 1], -pos[:, 2]
    elif view == "side":
        X, Y, Z = pos[:, 2], pos[:, 1], -pos[:, 0]
    else:  # side2
        X, Y, Z = -pos[:, 2], pos[:, 1], pos[:, 0]
    cx, cy = 0.0, 0.9
    sc = size / 2.1
    px = (X - cx) * sc + size / 2
    py = size - ((Y - cy) * sc + size / 2)
    img = np.full((size, size, 3), 30, np.uint8)
    zb = np.full((size, size), -1e9)
    tri = idx
    v0, v1, v2 = pos[tri[:, 0]], pos[tri[:, 1]], pos[tri[:, 2]]
    n = np.cross(v1 - v0, v2 - v0)
    n /= np.linalg.norm(n, axis=1, keepdims=True) + 1e-9
    vd = {"front": [0, 0, 1], "back": [0, 0, -1], "side": [1, 0, 0], "side2": [-1, 0, 0]}[view]
    shade = 0.35 + 0.65 * np.abs(n @ np.array(vd, float))
    tc = (colors[tri[:, 0]] + colors[tri[:, 1]] + colors[tri[:, 2]]) / 3
    for t in range(len(tri)):
        a, b, c = tri[t]
        xs = np.array([px[a], px[b], px[c]]); ys = np.array([py[a], py[b], py[c]])
        x0, x1 = int(max(0, xs.min())), int(min(size - 1, xs.max() + 1))
        y0, y1 = int(max(0, ys.min())), int(min(size - 1, ys.max() + 1))
        if x1 < x0 or y1 < y0:
            continue
        gx, gy = np.meshgrid(np.arange(x0, x1 + 1) + 0.5, np.arange(y0, y1 + 1) + 0.5)
        d = (ys[1] - ys[2]) * (xs[0] - xs[2]) + (xs[2] - xs[1]) * (ys[0] - ys[2])
        if abs(d) < 1e-9:
            continue
        l0 = ((ys[1] - ys[2]) * (gx - xs[2]) + (xs[2] - xs[1]) * (gy - ys[2])) / d
        l1 = ((ys[2] - ys[0]) * (gx - xs[2]) + (xs[0] - xs[2]) * (gy - ys[2])) / d
        l2 = 1 - l0 - l1
        m = (l0 >= 0) & (l1 >= 0) & (l2 >= 0)
        if not m.any():
            continue
        z = l0 * Z[a] + l1 * Z[b] + l2 * Z[c]
        sub = zb[y0:y1 + 1, x0:x1 + 1]
        upd = m & (z > sub)
        sub[upd] = z[upd]
        img[y0:y1 + 1, x0:x1 + 1][upd] = np.clip(tc[t] * shade[t], 0, 255)
    if extra_pts is not None:
        for p, col in extra_pts:
            pp = {"front": (p[0], p[1]), "back": (-p[0], p[1]), "side": (p[2], p[1]), "side2": (-p[2], p[1])}[view]
            x = int((pp[0] - cx) * sc + size / 2); y = int(size - ((pp[1] - cy) * sc + size / 2))
            img[max(0, y - 3):y + 4, max(0, x - 3):x + 4] = col
    Image.fromarray(img).save(path)


def vertex_colors(g):
    """Sample base color texture at vertex UVs."""
    from PIL import Image
    prim = g.j["meshes"][0]["primitives"][0]
    uv = g.read(prim["attributes"]["TEXCOORD_0"]).astype(float)
    mat = g.j["materials"][prim["material"]]
    tex = g.j["textures"][mat["pbrMetallicRoughness"]["baseColorTexture"]["index"]]
    im = g.j["images"][tex["source"]]
    bv = g.j["bufferViews"][im["bufferView"]]
    data = bytes(g.bin[bv.get("byteOffset", 0):bv.get("byteOffset", 0) + bv["byteLength"]])
    I = np.asarray(Image.open(io.BytesIO(data)).convert("RGB")).astype(float)
    h, w = I.shape[:2]
    x = np.clip((uv[:, 0] % 1) * (w - 1), 0, w - 1).astype(int)
    y = np.clip((uv[:, 1] % 1) * (h - 1), 0, h - 1).astype(int)
    return I[y, x]
