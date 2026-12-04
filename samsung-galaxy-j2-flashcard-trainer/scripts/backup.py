#!/usr/bin/env python3
"""Back up the phone's small/irreplaceable eMMC partitions.

Each partition is dd'd to the SD card (/mnt/sd/backup/), then pulled to
firmware/backup/ over the fcinit serial shell; MD5s are checked at every step.
SYSTEM, userdata and CACHE are skipped (large, and restorable from stock firmware).
"""
import hashlib, os, re, sys, time
sys.path.insert(0, os.path.dirname(__file__))
from fcsh import open_port, run

SKIP = {"SYSTEM", "userdata", "CACHE"}
OUT = os.path.join(os.path.dirname(__file__), "..", "firmware", "backup")


def pull(s, remote, size, timeout=300):
    """Copy a remote file over the tty in raw mode; returns its bytes."""
    s.reset_input_buffer()
    s.write(f"\x15stty raw -echo; echo __FC\"\"BEGIN__; cat {remote}; stty -raw; "
            f"echo; echo __FC\"\"DONE__$?\n".encode())
    buf, end = b"", time.time() + timeout
    while b"__FCBEGIN__\n" not in buf:
        if time.time() > end:
            raise TimeoutError("no BEGIN marker")
        buf += s.read(65536)
    data = buf.split(b"__FCBEGIN__\n", 1)[1]
    while len(data) < size:
        if time.time() > end:
            raise TimeoutError(f"got {len(data)}/{size} bytes")
        data += s.read(min(1 << 20, size - len(data)))
    tail = data[size:]
    while b"__FCDONE__" not in tail:
        tail += s.read(4096)
    return data[:size]


def main():
    os.makedirs(OUT, exist_ok=True)
    s = open_port()
    st, out = run(s, "for p in /sys/block/mmcblk0/mmcblk0p*; do echo $(basename $p) "
                     "$(sed -n s/PARTNAME=//p $p/uevent) $(cat $p/size); done")
    parts = [l.split() for l in out.strip().splitlines()]
    todo = [(d, n, int(sz) * 512) for d, n, sz in parts if n not in SKIP]
    todo += [("mmcblk0boot0", "mmcblk0boot0", 4 << 20), ("mmcblk0boot1", "mmcblk0boot1", 4 << 20)]
    print(f"{len(todo)} partitions, {sum(t[2] for t in todo) / 1e6:.1f} MB")

    st, out = run(s, "mountpoint -q /mnt/sd || mount -t vfat /dev/mmcblk1p1 /mnt/sd; mkdir -p /mnt/sd/backup")
    sums = []
    for dev, name, size in todo:
        remote = f"/mnt/sd/backup/{name}.img"
        st, out = run(s, f"dd if=/dev/{dev} of={remote} bs=1M 2>/dev/null && md5sum {remote}", timeout=120)
        rsum = out.split()[0] if st == 0 else None
        if not rsum:
            sys.exit(f"{name}: dd failed: {out}")
        t0 = time.time()
        data = pull(s, remote, size)
        lsum = hashlib.md5(data).hexdigest()
        if lsum != rsum:
            sys.exit(f"{name}: checksum mismatch after pull ({lsum} vs {rsum})")
        open(os.path.join(OUT, f"{name}.img"), "wb").write(data)
        sums.append(f"{lsum}  {name}.img  ({dev})")
        print(f"  {name:14} {dev:14} {size / 1e6:7.2f} MB  {size / 1e6 / (time.time() - t0):5.1f} MB/s  ok")
    open(os.path.join(OUT, "MD5SUMS"), "w").write("\n".join(sums) + "\n")
    run(s, "sync; umount /mnt/sd")
    print(f"done -> {os.path.normpath(OUT)}")


if __name__ == "__main__":
    main()
