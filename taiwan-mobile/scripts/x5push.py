#!/usr/bin/env python3
"""Copy a file to the phone over the x5init USB serial shell, raw (no base64), and verify it.

    scripts/x5push.py LOCAL REMOTE [--mode 755] [-p /dev/ttyACM0]

The phone side puts its tty in raw mode, prints a marker, and reads exactly N bytes with
`head -c`; then md5sum is compared. Uses the J2's fcsh.py for the command protocol.
"""
import argparse, hashlib, os, sys, time

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "../../samsung-galaxy-j2-flashcard-trainer/scripts"))
import fcsh  # noqa: E402

ap = argparse.ArgumentParser()
ap.add_argument("local")
ap.add_argument("remote")
ap.add_argument("--mode")
ap.add_argument("-p", "--port", default="/dev/ttyACM0")
a = ap.parse_args()

data = open(a.local, "rb").read()
s = fcsh.open_port(a.port)
t0 = time.time()
s.reset_input_buffer()
# READY is printed by the phone only once the tty is raw; the bytes then go to head, not the shell.
s.write(f"\x15stty raw -echo; echo RE\"\"ADY; head -c {len(data)} > {a.remote}; stty sane; echo DO\"\"NE\n".encode())
buf, end = b"", time.time() + 10
while b"READY" not in buf:
    if time.time() > end:
        sys.exit(f"phone did not get ready: {buf[-200:]!r}")
    buf += s.read(4096)
time.sleep(0.05)
for i in range(0, len(data), 16384):
    s.write(data[i:i + 16384])
s.flush()
buf, end = b"", time.time() + 30 + len(data) / 200_000
while b"DONE" not in buf:
    if time.time() > end:
        sys.exit(f"transfer did not finish: {buf[-200:]!r}")
    buf += s.read(4096)
cmd = f"md5sum {a.remote}" + (f" && chmod {a.mode} {a.remote}" if a.mode else "")
st, out = fcsh.run(s, cmd)
want = hashlib.md5(data).hexdigest()
dt = time.time() - t0
if want not in out:
    sys.exit(f"md5 mismatch: phone says {out.strip()!r}, want {want}")
print(f"{a.remote}: {len(data)} B in {dt:.1f} s ({len(data) / dt / 1e6:.2f} MB/s), md5 ok")
