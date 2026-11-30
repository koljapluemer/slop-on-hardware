#!/usr/bin/env python3
"""Unpack / repack Samsung SM-J200H (Spreadtrum) Android v0 boot images.

Layout: [header page][kernel][ramdisk][second][dt][SEANDROIDENFORCE + sig]
Samsung stores the device-tree size in the header field at 0x28.

The ramdisk (gzip'd newc cpio) is handled in Python so ownership/modes from the
original archive survive without needing root:

  unpack IMG DIR   -> DIR/{header.bin,kernel,dt.img,tail.bin,ramdisk/,ramdisk.json}
  repack DIR IMG   -> rebuild; ramdisk/ edits are picked up, new files become
                      root-owned with the filesystem mode, deleted files are dropped.
"""
import argparse, gzip, hashlib, json, os, stat, struct, sys

HDR = struct.Struct("<8s10I16s512s32s1024s")
SEANDROID = b"SEANDROIDENFORCE"


def pad(n, ps):
    return (n + ps - 1) // ps * ps


def parse(img):
    (magic, ks, ka, rs, ra, ss, sa, ta, ps, dts, _unused,
     name, cmdline, _id, extra) = HDR.unpack_from(img)
    assert magic == b"ANDROID!", "not an android boot image"
    o = ps
    kernel = img[o:o + ks]; o += pad(ks, ps)
    ramdisk = img[o:o + rs]; o += pad(rs, ps)
    second = img[o:o + ss]; o += pad(ss, ps)
    dt = img[o:o + dts]; o += pad(dts, ps)
    return dict(ps=ps, kernel=kernel, ramdisk=ramdisk, second=second, dt=dt,
                tail=img[o:], header=img[:ps], id=_id)


def boot_id(parts):
    h = hashlib.sha1()
    for p in parts:
        h.update(p)
        h.update(struct.pack("<I", len(p)))
    return h.digest().ljust(32, b"\0")


# ---- newc cpio -------------------------------------------------------------
FIELDS = ("ino mode uid gid nlink mtime filesize devmajor devminor "
          "rdevmajor rdevminor namesize check").split()


def cpio_read(data):
    o, out = 0, []
    while True:
        assert data[o:o + 6] == b"070701", f"bad cpio magic at {o}"
        f = {k: int(data[o + 6 + 8 * i:o + 14 + 8 * i], 16) for i, k in enumerate(FIELDS)}
        o += 110
        name = data[o:o + f["namesize"] - 1].decode()
        o = pad(o + f["namesize"], 4)
        body = data[o:o + f["filesize"]]
        o = pad(o + f["filesize"], 4)
        if name == "TRAILER!!!":
            return out
        f["name"] = name
        out.append((f, body))


def cpio_write(entries):
    buf = bytearray()
    for i, (f, body) in enumerate(entries + [({"mode": 0, "nlink": 1}, b"")], 1):
        name = (f.get("name") or "TRAILER!!!").encode() + b"\0"
        vals = dict.fromkeys(FIELDS, 0)
        vals.update({k: v for k, v in f.items() if k in FIELDS})
        vals.update(ino=i if f.get("name") else 0, filesize=len(body), namesize=len(name), check=0)
        buf += b"070701" + b"".join(b"%08X" % vals[k] for k in FIELDS) + name
        buf += b"\0" * (pad(len(buf), 4) - len(buf))
        buf += body
        buf += b"\0" * (pad(len(buf), 4) - len(buf))
    buf += b"\0" * (pad(len(buf), 512) - len(buf))
    return bytes(buf)


# ---- commands --------------------------------------------------------------
def unpack(img_path, out):
    p = parse(open(img_path, "rb").read())
    os.makedirs(out, exist_ok=True)
    for k in ("header", "kernel", "dt", "second", "tail"):
        open(os.path.join(out, k + (".bin" if k in ("header", "tail") else ".img" if k == "dt" else "")), "wb").write(p[k])
    entries = cpio_read(gzip.decompress(p["ramdisk"]))
    root = os.path.join(out, "ramdisk")
    manifest = []
    for f, body in entries:
        path = os.path.join(root, f["name"])
        t = stat.S_IFMT(f["mode"])
        os.makedirs(os.path.dirname(path), exist_ok=True)
        if t == stat.S_IFDIR:
            os.makedirs(path, exist_ok=True)
        elif t == stat.S_IFREG:
            open(path, "wb").write(body)
            os.chmod(path, (f["mode"] & 0o7777) | 0o600)
        elif t == stat.S_IFLNK:
            if os.path.lexists(path): os.remove(path)
            os.symlink(body.decode(), path)
        manifest.append({k: f[k] for k in ("name", "mode", "uid", "gid", "mtime", "nlink",
                                           "devmajor", "devminor", "rdevmajor", "rdevminor")})
    json.dump(manifest, open(os.path.join(out, "ramdisk.json"), "w"), indent=1)
    print(f"unpacked {len(entries)} ramdisk entries, kernel {len(p['kernel'])} B, "
          f"dt {len(p['dt'])} B, tail {len(p['tail'])} B -> {out}")


def build_ramdisk(d):
    root = os.path.join(d, "ramdisk")
    manifest = json.load(open(os.path.join(d, "ramdisk.json")))
    seen, entries = set(), []
    for f in manifest:
        path = os.path.join(root, f["name"])
        t = stat.S_IFMT(f["mode"])
        seen.add(f["name"])
        if t == stat.S_IFREG:
            if not os.path.lexists(path):
                continue  # deleted
            entries.append((f, open(path, "rb").read()))
        elif t == stat.S_IFLNK:
            if not os.path.lexists(path):
                continue
            entries.append((f, os.readlink(path).encode()))
        else:
            entries.append((f, b""))
    for dp, dns, fns in os.walk(root):
        dns.sort()
        for n in sorted(dns) + sorted(fns):
            path = os.path.join(dp, n)
            rel = os.path.relpath(path, root)
            if rel in seen:
                continue
            st = os.lstat(path)
            f = dict(name=rel, mode=st.st_mode, uid=0, gid=0, mtime=0, nlink=1)
            if stat.S_ISLNK(st.st_mode):
                entries.append((f, os.readlink(path).encode()))
            elif stat.S_ISDIR(st.st_mode):
                f["nlink"] = 2
                entries.append((f, b""))
            else:
                entries.append((f, open(path, "rb").read()))
            print(f"  + new: {rel} ({oct(st.st_mode & 0o7777)})")
    return cpio_write(entries)  # manifest order + top-down walk keep parents first


def repack(d, img_path, seandroid=True):
    hdr = bytearray(open(os.path.join(d, "header.bin"), "rb").read())
    ps = struct.unpack_from("<I", hdr, 36)[0]
    kernel = open(os.path.join(d, "kernel"), "rb").read()
    second = open(os.path.join(d, "second"), "rb").read()
    dt = open(os.path.join(d, "dt.img"), "rb").read()
    ramdisk = gzip.compress(build_ramdisk(d), compresslevel=9, mtime=0)
    struct.pack_into("<I", hdr, 8, len(kernel))
    struct.pack_into("<I", hdr, 16, len(ramdisk))
    struct.pack_into("<I", hdr, 24, len(second))
    struct.pack_into("<I", hdr, 40, len(dt))
    hdr[576:608] = boot_id([kernel, ramdisk, second, dt])
    out = bytearray(hdr)
    for part in (kernel, ramdisk, second, dt):
        out += part + b"\0" * (pad(len(part), ps) - len(part))
    if seandroid:
        out += SEANDROID
    os.makedirs(os.path.dirname(img_path) or ".", exist_ok=True)
    open(img_path, "wb").write(out)
    print(f"wrote {img_path}: {len(out)} B (ramdisk {len(ramdisk)} B)")


def selftest(img_path):
    """Check our id algorithm and cpio round-trip against a stock image."""
    p = parse(open(img_path, "rb").read())
    ok_id = boot_id([p["kernel"], p["ramdisk"], p["second"], p["dt"]]) == p["id"]
    raw = gzip.decompress(p["ramdisk"])
    entries = cpio_read(raw)
    rt = cpio_write([(f, b) for f, b in entries])
    # inode numbers / trailing padding may differ; compare parsed content
    same = [(f["name"], f["mode"], f["uid"], f["gid"], b) for f, b in cpio_read(rt)] == \
           [(f["name"], f["mode"], f["uid"], f["gid"], b) for f, b in entries]
    print(f"id matches stock: {ok_id}; cpio round-trip identical: {same}; entries: {len(entries)}")
    return ok_id and same


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    sp = ap.add_subparsers(dest="cmd", required=True)
    a = sp.add_parser("unpack"); a.add_argument("img"); a.add_argument("dir")
    a = sp.add_parser("repack"); a.add_argument("dir"); a.add_argument("img")
    a.add_argument("--no-seandroid", action="store_true", help="don't append SEANDROIDENFORCE magic")
    a = sp.add_parser("selftest"); a.add_argument("img")
    args = ap.parse_args()
    if args.cmd == "unpack":
        unpack(args.img, args.dir)
    elif args.cmd == "repack":
        repack(args.dir, args.img, not args.no_seandroid)
    else:
        sys.exit(0 if selftest(args.img) else 1)
