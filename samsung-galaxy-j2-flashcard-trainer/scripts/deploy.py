#!/usr/bin/env python3
"""Push an image to the phone over the fcinit serial shell, write it to a
partition (default KERNEL, i.e. the normal boot slot) and reboot into it.

  scripts/deploy.py build/recovery-fcinit.img
  scripts/deploy.py --part RECOVERY build/recovery-fcinit.img   # update the fallback slot
  scripts/deploy.py --no-reboot build/recovery-fcinit.img
"""
import argparse, hashlib, os, sys
sys.path.insert(0, os.path.dirname(__file__))
from fcsh import open_port, push, run

PARTS = {"RECOVERY": ("mmcblk0p21", "recovery"), "KERNEL": ("mmcblk0p20", "")}

ap = argparse.ArgumentParser()
ap.add_argument("img")
ap.add_argument("--part", default="KERNEL", choices=PARTS)
ap.add_argument("--no-reboot", action="store_true")
a = ap.parse_args()

data = open(a.img, "rb").read()
md5 = hashlib.md5(data).hexdigest()
dev, reboot_arg = PARTS[a.part]
s = open_port()

st, out = run(s, f"grep PARTNAME /sys/block/mmcblk0/{dev}/uevent")
if out.strip() != f"PARTNAME={a.part}":
    sys.exit(f"refusing: {dev} reports {out.strip()!r}, expected {a.part}")

print(f"sending {len(data)} bytes ...")
secs = push(s, "/tmp/new.img", data)
print(f"  {len(data) / secs / 1e6:.2f} MB/s, checksum ok")

st, out = run(s, f"dd if=/tmp/new.img of=/dev/{dev} bs=1M conv=fsync 2>&1 && sync && "
                 f"head -c {len(data)} /dev/{dev} | md5sum", timeout=120)
if md5 not in out:
    sys.exit(f"readback mismatch after dd!\n{out}")
print(f"written to {a.part} ({dev}), readback ok")

if not a.no_reboot:
    s.write(f"/init reboot {reboot_arg}\n".encode())
    print(f"rebooting ({reboot_arg or 'normal'})")
