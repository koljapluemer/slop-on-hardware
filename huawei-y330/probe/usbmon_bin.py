#!/usr/bin/env python3
"""Decode a raw read() stream of /dev/usbmonN (48-byte usbmon_packet + len_cap data)."""
import struct, sys, datetime
HDR = struct.Struct('<QcBBBHccqiiII8s')
XT = {0: 'Z', 1: 'I', 2: 'C', 3: 'B'}
buf = open(sys.argv[1], 'rb').read()
dev = int(sys.argv[2]) if len(sys.argv) > 2 else None
o = 0
while o + 48 <= len(buf):
    (id_, typ, xt, ep, devnum, bus, fs, fd, sec, usec, st, ln, cap, setup) = HDR.unpack_from(buf, o)
    data = buf[o + 48:o + 48 + cap]; o += 48 + cap
    if dev is not None and devnum != dev:
        continue
    t = datetime.datetime.fromtimestamp(sec + usec / 1e6).strftime('%H:%M:%S.%f')
    d = 'i' if ep & 0x80 else 'o'
    extra = setup.hex() if fs == b'\0' and typ == b'S' else ''
    print(f"{t} {typ.decode()} {XT.get(xt,'?')}{d}:{bus}:{devnum:03d}:{ep & 0x7f} st={st} len={ln} {extra} {data[:32].hex()}")
