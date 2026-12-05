#!/usr/bin/env python3
"""Write a boot image to the boot or recovery partition from the x5init root shell (no mtkclient).

    scripts/deploy.py boot|recovery [IMG] [--reboot]

IMG defaults to build/x5init-<slot>.img. Checks the ramdisk name LK expects for the slot
(ROOTFS in boot, RECOVERY in recovery), uploads with x5push.py, writes with dd, syncs and compares
the md5 of what was read back from the partition. Undo (back to Android) is mtkclient only:
`mtk.py w boot /data/x5/backup/boot.bin` (see NOTES.md).
"""
import argparse, hashlib, os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../../samsung-galaxy-j2-flashcard-trainer/scripts"))
import fcsh  # noqa: E402

PART = {"boot": "/dev/mmcblk0p7", "recovery": "/dev/mmcblk0p8"}
NAME = {"boot": "ROOTFS", "recovery": "RECOVERY"}
LIMIT = 16 * 1024 * 1024

ap = argparse.ArgumentParser()
ap.add_argument("slot", choices=PART)
ap.add_argument("img", nargs="?")
ap.add_argument("--reboot", action="store_true")
ap.add_argument("-p", "--port", default="/dev/ttyACM0")
a = ap.parse_args()
img = a.img or os.path.join(HERE, f"../build/x5init-{a.slot}.img")
data = open(img, "rb").read()
name = subprocess.run([sys.executable, "-I", os.path.join(HERE, "bootimg.py"), "ramdisk-name", img],
                      capture_output=True, text=True, check=True).stdout.strip()
if name != NAME[a.slot]:
    sys.exit(f"{img}: ramdisk is named {name}, {a.slot} needs {NAME[a.slot]}")
if len(data) > LIMIT:
    sys.exit(f"{img}: {len(data)} B > {LIMIT}")

subprocess.run([sys.executable, os.path.join(HERE, "x5push.py"), img, "/tmp/deploy.img", "-p", a.port], check=True)
s = fcsh.open_port(a.port)
dev, n = PART[a.slot], len(data)
st, out = fcsh.run(s, f"grep -q PARTNAME={a.slot} /sys/block/mmcblk0/{dev[5:]}/uevent && "
                      f"dd if=/tmp/deploy.img of={dev} bs=65536 conv=fsync 2>&1 && sync && "
                      f"echo 3 > /proc/sys/vm/drop_caches && head -c {n} {dev} | md5sum && rm /tmp/deploy.img")
want = hashlib.md5(data).hexdigest()
if want not in out:
    sys.exit(f"read-back mismatch on {dev}:\n{out}")
print(f"{a.slot} ({dev}): {n} B written, read-back md5 ok")
if a.reboot:
    s.write(b"/init reboot\n")
    print("rebooting")
