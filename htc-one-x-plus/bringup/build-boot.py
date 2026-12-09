#!/usr/bin/env python3
"""Build a One X+ boot image: the kernel from a stock boot image plus our own ramdisk.

Usage: build-boot.py STOCK_BOOT.img OUT.img [--init PATH] [--busybox PATH] [--rebootto PATH] [--add SRC:DEST ...]

The One X+ uses a plain Android v0 boot image (page size 2048, no second stage). Kernel,
load addresses and the (empty) cmdline come from the stock header; HBOOT supplies the cmdline.
The ramdisk is a gzip newc cpio with /init (this folder's `init` shell script, or the gallery
binary with --init), busybox and rebootto.
"""
import argparse, gzip, hashlib, runpy, stat, struct
from pathlib import Path

here = Path(__file__).resolve().parent
repo = here.parents[1]
cpio_write = runpy.run_path(str(repo / "taiwan-mobile/scripts/bootimg.py"))["cpio_write"]


def pad(n, ps):
    return (n + ps - 1) // ps * ps


def ramdisk(init, busybox, rebootto, extra=()):
    entries = []
    dirs = ["bin", "dev", "proc", "sys", "cache", "data"]
    for dest, _ in extra:
        parts = dest.split("/")[:-1]
        dirs += ["/".join(parts[:i + 1]) for i in range(len(parts)) if "/".join(parts[:i + 1]) not in dirs]
    for name in dirs:
        entries.append((dict(name=name, mode=stat.S_IFDIR | 0o755, nlink=2), b""))
    entries.append((dict(name="dev/console", mode=stat.S_IFCHR | 0o600, nlink=1,
                         rdevmajor=5, rdevminor=1), b""))
    # HBOOT passes console=none, so PID 1 starts without fds 0-2; Rust's runtime then opens
    # /dev/null for them and aborts if it can't (PID 1 dies, the kernel panics and reboots).
    entries.append((dict(name="dev/null", mode=stat.S_IFCHR | 0o666, nlink=1,
                         rdevmajor=1, rdevminor=3), b""))
    for name, data in (("init", init), ("bin/busybox", busybox), ("bin/rebootto", rebootto), *extra):
        entries.append((dict(name=name, mode=stat.S_IFREG | 0o755, nlink=1), data))
    return gzip.compress(cpio_write(entries), compresslevel=9, mtime=0)


def build(stock, rd):
    hdr = bytearray(stock[:2048])
    assert hdr[:8] == b"ANDROID!"
    ks, _ka, _rs, _ra, ss = struct.unpack_from("<5I", hdr, 8)
    ps = struct.unpack_from("<I", hdr, 36)[0]
    assert ps == 2048 and ss == 0, (ps, ss)
    kernel = stock[ps:ps + ks]
    struct.pack_into("<I", hdr, 16, len(rd))
    sha = hashlib.sha1()
    for part in (kernel, rd, b""):
        sha.update(part); sha.update(struct.pack("<I", len(part)))
    hdr[576:608] = sha.digest().ljust(32, b"\0")
    out = bytearray(hdr)
    for part in (kernel, rd):
        out += part + b"\0" * (pad(len(part), ps) - len(part))
    assert len(out) <= 8 * 1024 * 1024, "does not fit the 8 MiB boot partition"
    return bytes(out)


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("stock", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--init", type=Path, default=here / "init", help="PID 1 (default: the witness shell script)")
    ap.add_argument("--busybox", type=Path, default=repo / "taiwan-mobile/vendor/busybox-armv7l")
    ap.add_argument("--rebootto", type=Path, default=Path("/data/enrc2b/kernel/rebootto"))
    ap.add_argument("--add", action="append", default=[], metavar="SRC:DEST",
                    help="extra file for the ramdisk, e.g. /data/enrc2b/carbon-system/bin/htcbatt:system/bin/htcbatt")
    a = ap.parse_args()
    extra = [(d, Path(s).read_bytes()) for s, d in (x.split(":", 1) for x in a.add)]
    rd = ramdisk(a.init.read_bytes(), a.busybox.read_bytes(), a.rebootto.read_bytes(), extra)
    img = build(a.stock.read_bytes(), rd)
    a.out.write_bytes(img)
    print(f"wrote {a.out}: {len(img)} B, ramdisk {len(rd)} B, sha256 {hashlib.sha256(img).hexdigest()}")
