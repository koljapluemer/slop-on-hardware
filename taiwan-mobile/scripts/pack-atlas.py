#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = ["numpy", "fast-simplification"]
# ///
"""Pack theadoc's brain atlas (mesh.bin + regions.json) into one flat file for the phone.

    uv run scripts/pack-atlas.py <theadoc>/src/datasets/brain-atlas/files work/brain.bin [--shell 0.3]

The glass shell (cortex, cerebellum) is decimated to the given fraction of its triangles: on a
480-px screen most of its triangles are sub-pixel slivers, and it is drawn translucent anyway.
Other regions keep full resolution.

Output "BRX1" (little-endian):
    u32 vertices, u32 regions
    f32[3 * vertices]   positions in mm (RAS: x right, y anterior, z superior)
    per region:
        u8 id length, id (utf-8)
        u8 label length, label (utf-8)
        u8 kind   (0 other, 1 shell = cortex/cerebellum, 2 anchor)
        u32 triangles, u32[3 * triangles] global vertex indices
Composites (thalamus, …) get the triangles of their members. Normals are computed on the phone.
"""
import argparse
import json
import struct

import fast_simplification
import numpy as np

ap = argparse.ArgumentParser()
ap.add_argument("src")
ap.add_argument("out")
ap.add_argument("--shell", type=float, default=0.3, help="fraction of shell triangles to keep (1 = all)")
args = ap.parse_args()

raw = open(f"{args.src}/mesh.bin", "rb").read()
assert raw[:4] == b"BRM1", "not a brain mesh"
nv, ni = struct.unpack_from("<II", raw, 4)
off = np.array(struct.unpack_from("<3f", raw, 12), dtype=np.float32)
scale = struct.unpack_from("<f", raw, 24)[0]
q = np.frombuffer(raw, dtype="<i2", count=nv * 3, offset=28).reshape(-1, 3)
idx = np.frombuffer(raw, dtype="<u2", count=ni, offset=28 + nv * 6)
pos = off + q.astype(np.float32) * np.float32(scale)

atlas = json.load(open(f"{args.src}/regions.json"))
anchors = set(atlas["anchors"])
by_id = {r["id"]: r for r in atlas["regions"]}


def kind_of(r):
    return 2 if r["id"] in anchors else 1 if r["category"] in ("cortex", "cerebellum") else 0


# Re-emit every part into a fresh vertex array, decimating shell parts.
out_pos = []
nverts = 0
part_tris = {}  # (region id, part index) -> global triangle indices (n, 3)
before = after = 0
for r in atlas["regions"]:
    for k, part in enumerate(r.get("mesh", [])):
        p = pos[part["v0"]:part["v0"] + part["vn"]]
        f = idx[part["i0"]:part["i0"] + part["in"]].astype(np.int64).reshape(-1, 3)
        if kind_of(r) == 1 and args.shell < 1:
            before += len(f)
            p2, f2 = fast_simplification.simplify(p, f, target_reduction=1 - args.shell)
            if len(f2) >= 60:  # keep tiny parts as they are
                p, f = p2.astype(np.float32), f2
            after += len(f)
        out_pos.append(p)
        part_tris[(r["id"], k)] = f + nverts
        nverts += len(p)


def tris(r):
    if "members" in r:
        return np.concatenate([tris(by_id[m]) for m in r["members"]])
    return np.concatenate([part_tris[(r["id"], k)] for k in range(len(r["mesh"]))])


allpos = np.concatenate(out_pos).astype("<f4")
total = 0
with open(args.out, "wb") as fh:
    fh.write(b"BRX1" + struct.pack("<II", nverts, len(atlas["regions"])))
    fh.write(allpos.tobytes())
    for r in atlas["regions"]:
        t = tris(r).astype("<u4")
        total += len(t)
        for s in (r["id"], r["label"]):
            b = s.encode()
            fh.write(struct.pack("<B", len(b)) + b)
        fh.write(struct.pack("<BI", kind_of(r), len(t)))
        fh.write(t.tobytes())
print(f"{args.out}: {nverts} vertices, {len(atlas['regions'])} regions, {total} triangles"
      + (f"; shell {before} -> {after} triangles" if before else ""))
