#!/usr/bin/env python3
"""Unpack / repack ZTE Amazing X5 (MediaTek MT6752) Android v0 boot images.

Layout: [header page][MTK hdr + zImage][MTK hdr + gzip cpio ramdisk]   (page 2048, no second, no dt,
no signature). Each MTK header is 512 bytes: magic 0x58881688 (LE), payload size, 32-byte name
("KERNEL", "ROOTFS", "RECOVERY"), rest 0xFF.

Adapted from the J2's bootimg.py; the ramdisk (gzip'd newc cpio) is handled in Python so ownership
and modes survive without root:

  unpack IMG DIR   -> DIR/{header.bin,kernel (zImage),ramdisk.name,ramdisk/,ramdisk.json}
  repack DIR IMG   -> rebuild; ramdisk/ edits are picked up, new files become root-owned with the
                      filesystem mode, deleted files are dropped.
  selftest IMG     -> check id algorithm and that unpack+repack reproduces IMG byte for byte.
"""
import argparse, gzip, hashlib, json, os, stat, struct, sys, tempfile

HDR = struct.Struct("<8s10I16s512s32s1024s")
MTK_MAGIC = 0x58881688


def pad(n, ps):
    return (n + ps - 1) // ps * ps


def mtk_unwrap(blob):
    magic, size = struct.unpack_from("<II", blob)
    assert magic == MTK_MAGIC, "no MTK header"
    name = blob[8:40].rstrip(b"\0").decode()
    assert len(blob) == 512 + size, (len(blob), size)
    return name, blob[512:]


def mtk_wrap(name, payload):
    h = struct.pack("<II", MTK_MAGIC, len(payload)) + name.encode().ljust(32, b"\0")
    return h + b"\xff" * (512 - len(h)) + payload


def parse(img):
    (magic, ks, ka, rs, ra, ss, sa, ta, ps, _u0, _u1,
     name, cmdline, _id, extra) = HDR.unpack_from(img)
    assert magic == b"ANDROID!", "not an android boot image"
    assert ss == 0, "second stage not supported"
    o = ps
    kernel = img[o:o + ks]; o += pad(ks, ps)
    ramdisk = img[o:o + rs]; o += pad(rs, ps)
    return dict(ps=ps, kernel=kernel, ramdisk=ramdisk, header=img[:ps], id=_id, end=o, total=len(img))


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
    open(os.path.join(out, "header.bin"), "wb").write(p["header"])
    kname, zimage = mtk_unwrap(p["kernel"])
    assert kname == "KERNEL", kname
    open(os.path.join(out, "kernel"), "wb").write(zimage)
    rname, rd = mtk_unwrap(p["ramdisk"])
    open(os.path.join(out, "ramdisk.name"), "w").write(rname)
    entries = cpio_read(gzip.decompress(rd))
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
    print(f"unpacked {len(entries)} ramdisk entries ({rname}), zImage {len(zimage)} B -> {out}")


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
    return cpio_write(entries)  # manifest order + top-down walk keep parents first


def repack(d, img_path, ramdisk_gz=None, quiet=False):
    hdr = bytearray(open(os.path.join(d, "header.bin"), "rb").read())
    ps = struct.unpack_from("<I", hdr, 36)[0]
    kernel = mtk_wrap("KERNEL", open(os.path.join(d, "kernel"), "rb").read())
    rname = open(os.path.join(d, "ramdisk.name")).read().strip()
    if ramdisk_gz is None:
        ramdisk_gz = gzip.compress(build_ramdisk(d), compresslevel=9, mtime=0)
    ramdisk = mtk_wrap(rname, ramdisk_gz)
    struct.pack_into("<I", hdr, 8, len(kernel))
    struct.pack_into("<I", hdr, 16, len(ramdisk))
    struct.pack_into("<I", hdr, 24, 0)
    hdr[576:608] = boot_id([kernel, ramdisk, b""])
    out = bytearray(hdr)
    for part in (kernel, ramdisk):
        out += part + b"\0" * (pad(len(part), ps) - len(part))
    os.makedirs(os.path.dirname(img_path) or ".", exist_ok=True)
    open(img_path, "wb").write(out)
    if not quiet:
        print(f"wrote {img_path}: {len(out)} B (ramdisk {len(ramdisk)} B)")
    return bytes(out)


def selftest(img_path):
    """Our id algorithm and an unpack+repack (with the original compressed ramdisk) must reproduce
    the stock image byte for byte, apart from the zero padding of the partition dump."""
    img = open(img_path, "rb").read()
    p = parse(img)
    ok_id = boot_id([p["kernel"], p["ramdisk"], b""]) == p["id"]
    with tempfile.TemporaryDirectory() as t:
        unpack(img_path, t)
        rebuilt = repack(t, os.path.join(t, "x.img"), ramdisk_gz=mtk_unwrap(p["ramdisk"])[1], quiet=True)
    same = rebuilt == img[:p["end"]] and not any(img[p["end"]:])
    print(f"id matches stock: {ok_id}; repack identical: {same}")
    return ok_id and same


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    sp = ap.add_subparsers(dest="cmd", required=True)
    a = sp.add_parser("unpack"); a.add_argument("img"); a.add_argument("dir")
    a = sp.add_parser("repack"); a.add_argument("dir"); a.add_argument("img")
    a = sp.add_parser("selftest"); a.add_argument("img")
    a = sp.add_parser("ramdisk-name"); a.add_argument("img")
    args = ap.parse_args()
    if args.cmd == "unpack":
        unpack(args.img, args.dir)
    elif args.cmd == "repack":
        repack(args.dir, args.img)
    elif args.cmd == "ramdisk-name":
        print(mtk_unwrap(parse(open(args.img, "rb").read())["ramdisk"])[0])
    else:
        sys.exit(0 if selftest(args.img) else 1)
