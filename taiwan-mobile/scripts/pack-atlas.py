#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = ["numpy", "fast-simplification", "pyyaml"]
# ///
"""Pack theadoc's brain atlas for the phone: geometry, best views, curriculum order.

    uv run scripts/pack-atlas.py <theadoc>/src/datasets work/brain.bin [--shell 0.3]

Reads brain-atlas/files/{mesh.bin,regions.json} and brain-lessons/curriculum.yml. The glass shell
(cortex, cerebellum) is decimated to the given fraction of its triangles: on a 480-px screen most of
them are sub-pixel slivers, and it is drawn translucent anyway. Other regions keep full resolution.

Output "BRX2" (little-endian; str = u8 length + utf-8):
    u32 vertices, u32 regions
    f32[3 * vertices]   positions in mm (RAS: x right, y anterior, z superior)
    per region (index = position in this list):
        str id, str label, str category
        u8 kind            0 other, 1 shell (cortex/cerebellum), 2 anchor
        u16 order          position in the curriculum (introduction order)
        u8 parts; per part: u8 side (0 median, 1 left, 2 right), u32 triangles, u32[3 * triangles] vertex indices
        u8 members; u16[members] region indices (composites only; they have no parts of their own)
        view (the region's best view, views[0]):
            f32[3] dir (from the brain towards the camera), f32[3] up,
            u8 hemi (0 both, 1 left, 2 right), u8 fades; u16[fades] region indices (shell hidden in this view)
Normals are computed on the phone.
"""
import argparse
import json
import re
import struct

import fast_simplification
import numpy as np
import yaml

ap = argparse.ArgumentParser()
ap.add_argument("datasets", help="theadoc src/datasets directory")
ap.add_argument("out")
ap.add_argument("--shell", type=float, default=0.3, help="fraction of shell triangles to keep (1 = all)")
args = ap.parse_args()
src = f"{args.datasets}/brain-atlas/files"

raw = open(f"{src}/mesh.bin", "rb").read()
assert raw[:4] == b"BRM1", "not a brain mesh"
nv, ni = struct.unpack_from("<II", raw, 4)
off = np.array(struct.unpack_from("<3f", raw, 12), dtype=np.float32)
scale = struct.unpack_from("<f", raw, 24)[0]
q = np.frombuffer(raw, dtype="<i2", count=nv * 3, offset=28).reshape(-1, 3)
idx = np.frombuffer(raw, dtype="<u2", count=ni, offset=28 + nv * 6)
pos = off + q.astype(np.float32) * np.float32(scale)

atlas = json.load(open(f"{src}/regions.json"))
regions = atlas["regions"]
anchors = set(atlas["anchors"])
index = {r["id"]: i for i, r in enumerate(regions)}


def kind_of(r):
    return 2 if r["id"] in anchors else 1 if r["category"] in ("cortex", "cerebellum") else 0


# ---- curriculum order: same rules as theadoc's src/views/brain-atlas/lesson.mjs
cur = yaml.safe_load(open(f"{args.datasets}/brain-lessons/curriculum.yml"))
groups = [[] for _ in cur["groups"]]
assigned = set()


def take(g, rid):
    assert rid in index, f"unknown region {rid}"
    assert rid not in assigned, f"{rid} in two groups"
    assigned.add(rid)
    groups[g].append(rid)


by_size = lambda r: -r["area"]
for g, grp in enumerate(cur["groups"]):
    for rid in grp.get("regions", []):
        take(g, rid)
for g, grp in enumerate(cur["groups"]):
    sel = grp.get("select")
    if sel:
        ex = re.compile(sel["exclude"]) if sel.get("exclude") else None
        for r in sorted(regions, key=by_size):
            if r["id"] not in assigned and r["category"] == sel["category"] and not (ex and ex.search(r["id"])):
                take(g, r["id"])
for g, grp in enumerate(cur["groups"]):
    if grp.get("rest"):
        for r in sorted(regions, key=by_size):
            if r["id"] not in assigned:
                take(g, r["id"])
order = [rid for grp in groups for rid in grp]
assert len(order) == len(regions), set(index) - set(order)
order_of = {rid: i for i, rid in enumerate(order)}

# ---- geometry: re-emit every part into a fresh vertex array, decimating shell parts
SIDE = {"median": 0, "left": 1, "right": 2}
out_pos, nverts, parts_of = [], 0, {}
before = after = 0
for r in regions:
    plist = []
    for part in r.get("mesh", []):
        p = pos[part["v0"]:part["v0"] + part["vn"]]
        f = idx[part["i0"]:part["i0"] + part["in"]].astype(np.int64).reshape(-1, 3)
        if kind_of(r) == 1 and args.shell < 1:
            before += len(f)
            p2, f2 = fast_simplification.simplify(p, f, target_reduction=1 - args.shell)
            if len(f2) >= 60:  # keep tiny parts as they are
                p, f = p2.astype(np.float32), f2
            after += len(f)
        out_pos.append(p)
        plist.append((SIDE[part["side"]], f + nverts))
        nverts += len(p)
    parts_of[r["id"]] = plist

HEMI = {"both": 0, "left": 1, "right": 2}


def s(x):
    b = x.encode()
    return struct.pack("<B", len(b)) + b


total = 0
with open(args.out, "wb") as fh:
    fh.write(b"BRX2" + struct.pack("<II", nverts, len(regions)))
    fh.write(np.concatenate(out_pos).astype("<f4").tobytes())
    for r in regions:
        fh.write(s(r["id"]) + s(r["label"]) + s(r["category"]))
        fh.write(struct.pack("<BH", kind_of(r), order_of[r["id"]]))
        plist = parts_of[r["id"]]
        fh.write(struct.pack("<B", len(plist)))
        for side, t in plist:
            total += len(t)
            fh.write(struct.pack("<BI", side, len(t)) + t.astype("<u4").tobytes())
        members = [index[m] for m in r.get("members", [])]
        fh.write(struct.pack(f"<B{len(members)}H", len(members), *members))
        v = r["views"][0]
        fades = [index[x] for x in v.get("fade", []) if x in index]
        fh.write(struct.pack("<6f", *v["dir"], *v["up"]))
        fh.write(struct.pack(f"<BB{len(fades)}H", HEMI[v["hemi"]], len(fades), *fades))
print(f"{args.out}: {nverts} vertices, {len(regions)} regions, {total} triangles, curriculum {len(order)}"
      + (f"; shell {before} -> {after} triangles" if before else ""))
