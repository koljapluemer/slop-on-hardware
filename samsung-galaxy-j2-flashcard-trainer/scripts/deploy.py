#!/usr/bin/env python3
"""Push an image to the phone over the fcinit serial shell, write it to a
partition (default KERNEL, i.e. the normal boot slot) and reboot into it.

  scripts/deploy.py build/recovery-fcinit.img
  scripts/deploy.py --part RECOVERY build/recovery-fcinit.img   # update the fallback slot
  scripts/deploy.py --no-reboot build/recovery-fcinit.img
"""
import argparse, hashlib, os, sys, time
sys.path.insert(0, os.path.dirname(__file__))
from fcsh import open_port, run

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
s.reset_input_buffer()
# Don't send anything else until the phone says the transfer is done: switching
# the tty back out of raw mode discards pending input.
s.write(f"stty raw -echo; head -c {len(data)} > /tmp/new.img; stty -raw; echo __FC\"\"XFER__\n".encode())
time.sleep(1.0)
t0 = time.time()
for i in range(0, len(data), 16384):
    s.write(data[i:i + 16384])
buf = b""
while b"__FCXFER__" not in buf:
    if time.time() - t0 > 300:
        sys.exit("transfer timed out")
    buf += s.read(4096)
print(f"  {len(data) / (time.time() - t0) / 1e6:.2f} MB/s")
st, out = run(s, "md5sum /tmp/new.img", timeout=120)
if out.split()[:1] != [md5]:
    sys.exit(f"checksum mismatch: local {md5}, phone {out.strip()!r}")

st, out = run(s, f"dd if=/tmp/new.img of=/dev/{dev} bs=1M conv=fsync 2>&1 && sync && "
                 f"head -c {len(data)} /dev/{dev} | md5sum", timeout=120)
if md5 not in out:
    sys.exit(f"readback mismatch after dd!\n{out}")
print(f"written to {a.part} ({dev}), readback ok")

if not a.no_reboot:
    s.write(f"/init reboot {reboot_arg}\n".encode())
    print(f"rebooting ({reboot_arg or 'normal'})")
