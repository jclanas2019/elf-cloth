"""
Shrinks the GLB for the web: textures -> WebP (glTF extension EXT_texture_webp, supported by
Three.js' GLTFLoader) at a size that matches how big the character is on screen, and drops the
binary data no longer referenced (e.g. the original skin weights replaced by add_bones.py).

Usage:  python3 optimize_textures.py input.glb output.glb [--base 2048] [--normal 2048] [--mr 1024]
"""
import argparse, io, os, sys

import numpy as np
from PIL import Image

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from glb import GLB


def image_bytes(g, img):
    bv = g.j["bufferViews"][img["bufferView"]]
    off = bv.get("byteOffset", 0)
    return bytes(g.bin[off:off + bv["byteLength"]])


def add_raw(g, data):
    while len(g.bin) % 4:
        g.bin.append(0)
    off = len(g.bin)
    g.bin += data
    g.j["bufferViews"].append({"buffer": 0, "byteOffset": off, "byteLength": len(data)})
    return len(g.j["bufferViews"]) - 1


def compact(g):
    """Rebuild the binary chunk with only the buffer views still referenced."""
    used = sorted({a["bufferView"] for a in g.j["accessors"] if "bufferView" in a}
                  | {i["bufferView"] for i in g.j.get("images", []) if "bufferView" in i})
    remap, new_bin, views = {}, bytearray(), []
    for old in used:
        bv = dict(g.j["bufferViews"][old])
        off = bv.get("byteOffset", 0)
        while len(new_bin) % 4:
            new_bin.append(0)
        data = g.bin[off:off + bv["byteLength"]]
        bv["byteOffset"] = len(new_bin)
        new_bin += data
        remap[old] = len(views)
        views.append(bv)
    for a in g.j["accessors"]:
        if "bufferView" in a:
            a["bufferView"] = remap[a["bufferView"]]
    for i in g.j.get("images", []):
        if "bufferView" in i:
            i["bufferView"] = remap[i["bufferView"]]
    g.j["bufferViews"] = views
    g.bin = new_bin


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("src"); ap.add_argument("dst")
    ap.add_argument("--base", type=int, default=2048, help="base color size")
    ap.add_argument("--normal", type=int, default=2048, help="normal map size")
    ap.add_argument("--mr", type=int, default=1024, help="metallic-roughness size")
    a = ap.parse_args()

    g = GLB(a.src)
    before = len(g.bin)
    roles = {}
    for m in g.j["materials"]:
        pbr = m.get("pbrMetallicRoughness", {})
        if "baseColorTexture" in pbr: roles[pbr["baseColorTexture"]["index"]] = ("base", a.base, 90)
        if "normalTexture" in m: roles[m["normalTexture"]["index"]] = ("normal", a.normal, 95)
        if "metallicRoughnessTexture" in pbr: roles[pbr["metallicRoughnessTexture"]["index"]] = ("mr", a.mr, 90)

    gpu_before = gpu_after = 0
    for ti, tex in enumerate(g.j["textures"]):
        src = tex.get("source", tex.get("extensions", {}).get("EXT_texture_webp", {}).get("source"))
        img = g.j["images"][src]
        role, size, quality = roles.get(ti, ("other", 2048, 90))
        im = Image.open(io.BytesIO(image_bytes(g, img)))
        gpu_before += im.size[0] * im.size[1] * 4 * 4 // 3
        if max(im.size) > size:
            im = im.resize((size, size), Image.LANCZOS)
        gpu_after += im.size[0] * im.size[1] * 4 * 4 // 3
        buf = io.BytesIO()
        im.convert("RGB").save(buf, "WEBP", quality=quality, method=6)
        img["bufferView"] = add_raw(g, buf.getvalue())
        img["mimeType"] = "image/webp"
        tex.pop("source", None)
        tex.setdefault("extensions", {})["EXT_texture_webp"] = {"source": src}
        print(f"  {role:7s} -> {im.size[0]}x{im.size[1]} webp q{quality}: {len(buf.getvalue()) / 1e6:.2f} MB")

    for key in ("extensionsUsed", "extensionsRequired"):
        g.j[key] = sorted(set(g.j.get(key, [])) | {"EXT_texture_webp"})
    compact(g)
    g.save(a.dst)
    print(f"binary {before / 1e6:.1f} MB -> {len(g.bin) / 1e6:.1f} MB · GPU (RGBA + mips) "
          f"{gpu_before / 2**20:.0f} MiB -> {gpu_after / 2**20:.0f} MiB")


if __name__ == "__main__":
    main()
