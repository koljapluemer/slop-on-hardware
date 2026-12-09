#!/usr/bin/env python3
"""Run a shell command on the phone over the fcinit USB serial console.

  scripts/fcsh.py 'dmesg | tail'           # prints output, exits with remote status
  scripts/fcsh.py -t 120 'dd if=... | ...'   # longer timeout

Importable: open_port(), run(port, cmd, timeout) -> (status, output).
"""
import argparse, re, sys, time
import serial

# The "" inside the markers keeps busybox's echo of the typed command line
# from matching; only the executed `echo` produces the bare marker.
START, DONE = "__FC\"\"START__", "__FC\"\"DONE__"


def open_port(port="/dev/ttyACM0"):
    s = serial.Serial(port, 115200, timeout=0.2)
    s.reset_input_buffer()
    return s


def run(s, cmd, timeout=30):
    s.reset_input_buffer()
    # ^U first: clears anything already on the line (e.g. the prompt, echoed back
    # by the host tty before the port was opened in raw mode)
    s.write(f"\x15echo {START}; {cmd}\necho {DONE}$?\n".encode())
    buf, end = b"", time.time() + timeout
    while time.time() < end:
        buf += s.read(65536)
        m = re.search(rb"__FCSTART__\r?\n(.*?)__FCDONE__(\d+)", buf, re.S)
        if m:
            out = m.group(1).decode(errors="replace").replace("\r\n", "\n")
            out = re.sub(r"(?m)^fc:[^\n]*?# .*\n?", "", out)  # prompt + echoed lines
            return int(m.group(2)), out
    raise TimeoutError(buf.decode(errors="replace")[-2000:])


def push(s, remote, data: bytes, timeout=300):
    """Write a file on the phone: raw transfer to REMOTE.tmp, md5 check, then mv into place."""
    import hashlib
    tmp = f"{remote}.tmp"
    s.reset_input_buffer()
    # Send nothing else until the phone says the transfer is done: switching the
    # tty back out of raw mode discards pending input.
    s.write(f"stty raw -echo; head -c {len(data)} > {tmp}; stty -raw; echo __FC\"\"XFER__\n".encode())
    time.sleep(1.0)
    t0 = time.time()
    for i in range(0, len(data), 16384):
        s.write(data[i:i + 16384])
    buf = b""
    while b"__FCXFER__" not in buf:
        if time.time() - t0 > timeout:
            raise TimeoutError(f"push {remote}: transfer timed out")
        buf += s.read(4096)
    md5 = hashlib.md5(data).hexdigest()
    st, out = run(s, f"md5sum {tmp}", timeout=120)
    if out.split()[:1] != [md5]:
        raise IOError(f"push {remote}: checksum mismatch, local {md5}, phone {out.strip()!r}")
    st, out = run(s, f"mv {tmp} {remote} && sync")
    if st:
        raise IOError(f"push {remote}: mv failed: {out}")
    return time.time() - t0


def pull(s, remote, timeout=120):
    """Read a file from the phone (base64 through the shell). None if it doesn't exist."""
    import base64
    st, out = run(s, f"[ -f {remote} ] && base64 {remote}", timeout)
    if st:
        return None
    return base64.b64decode("".join(out.split()))


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd")
    ap.add_argument("-p", "--port", default="/dev/ttyACM0")
    ap.add_argument("-t", "--timeout", type=float, default=30)
    a = ap.parse_args()
    status, out = run(open_port(a.port), a.cmd, a.timeout)
    sys.stdout.write(out)
    sys.exit(status)
