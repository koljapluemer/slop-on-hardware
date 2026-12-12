"""Build the Y330 first-boot ramdisk. Usage: python3 build-ramdisk.py OUTPUT.gz"""
import argparse
import gzip
from pathlib import Path
import runpy
import stat

here = Path(__file__).resolve().parent
x5 = here.parents[1] / "taiwan-mobile"
cpio_write = runpy.run_path(str(x5 / "scripts/bootimg.py"))["cpio_write"]

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("output", type=Path)
args = parser.parse_args()
entries = []
for name in ("bin", "dev", "proc", "sys"):
    entries.append((dict(name=name, mode=stat.S_IFDIR | 0o755, nlink=2), b""))
for name, major, minor in (("console", 5, 1), ("zero", 1, 5), ("urandom", 1, 9), ("null", 1, 3)):
    entries.append((dict(name=f"dev/{name}", mode=stat.S_IFCHR | 0o600, nlink=1,
                         rdevmajor=major, rdevminor=minor), b""))
for name, path in (("init", here / "init"), ("bin/busybox", x5 / "vendor/busybox-armv7l")):
    entries.append((dict(name=name, mode=stat.S_IFREG | 0o755, nlink=1), path.read_bytes()))
args.output.write_bytes(gzip.compress(cpio_write(entries), mtime=0))
