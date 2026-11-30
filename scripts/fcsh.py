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


def put(s, remote, data: bytes):
    """Write a small file on the phone (chunked base64 through the shell)."""
    import base64
    b = base64.b64encode(data).decode()
    run(s, f": > {remote}.b64")
    for i in range(0, len(b), 600):
        run(s, f"echo {b[i:i + 600]} >> {remote}.b64")
    st, out = run(s, f"base64 -d {remote}.b64 > {remote} && rm {remote}.b64 && md5sum {remote}")
    import hashlib
    if hashlib.md5(data).hexdigest() not in out:
        raise IOError(f"put {remote} failed: {out}")


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd")
    ap.add_argument("-p", "--port", default="/dev/ttyACM0")
    ap.add_argument("-t", "--timeout", type=float, default=30)
    a = ap.parse_args()
    status, out = run(open_port(a.port), a.cmd, a.timeout)
    sys.stdout.write(out)
    sys.exit(status)
