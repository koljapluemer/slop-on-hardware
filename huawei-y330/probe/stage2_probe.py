#!/usr/bin/env python3
"""Upload the Huawei Secboot MT6572 DA (DA1 + stage 2) with the framing SP Flash Tool v3.1324 uses.

Replays the host side of the 2026-12-08 Windows USB capture (probe/20261208/win-run8/timeline.txt) up to
DA2's storage-info report, then stops. Read-only: no storage command is sent; the only writes are the
watchdog register and DRAM (DA upload).

Y330_CFG selects the stage-2 config:
  win   (default) 15 B as 8 writes: ff 01 0008 00 7007ffff 00000000 02 00   (what v3.1324 sends)
  linux 18 B as 1 write:            ff 01 0008 00 7007ffff 01 00000000 01 01 02 00  (oldda_probe.py, stalls)

Works on Windows (COM port of 0e8d:2000, MediaTek VCOM driver) and Linux (ttyACM via sysfs).
Start it first, then make the preloader appear (plug in the powered-off phone, or `adb reboot`).

usage: stage2_probe.py MTK_AllInOne_DA.bin LOGFILE
"""
import glob, os, struct, sys, time
import serial

DA_FILE, LOG = sys.argv[1], sys.argv[2]
CFG = os.environ.get('Y330_CFG', 'win')
log = open(LOG, 'w', buffering=1)


def say(*a):
    s = f"{time.strftime('%H:%M:%S')}.{int(time.time() * 1000) % 1000:03d} " + ' '.join(str(x) for x in a)
    print(s, flush=True); log.write(s + '\n')


def regions(path):
    d = open(path, 'rb').read()
    for i in range(struct.unpack_from('<I', d, 0x68)[0]):
        o = 0x6c + i * 0xdc
        magic, hw = struct.unpack_from('<HH', d, o)
        if magic == 0xdada and hw == 0x6572:
            out = []
            for r in (1, 2):
                buf, ln, start, sigoff, siglen = struct.unpack_from('<5I', d, o + 0x14 + r * 0x14)
                out.append((d[buf:buf + ln], start, siglen))
            return out
    raise SystemExit('no MT6572 entry')


def find_port():
    if os.name == 'nt':
        from serial.tools import list_ports
        for p in list_ports.comports():
            if p.vid == 0x0e8d and p.pid == 0x2000:
                return p.device
        return None
    for dev in glob.glob('/sys/bus/usb/devices/*'):
        try:
            if open(dev + '/idVendor').read().strip() == '0e8d' and open(dev + '/idProduct').read().strip() == '2000':
                tty = glob.glob(dev + '/*/tty/tty*')
                if tty:
                    return '/dev/' + os.path.basename(tty[0])
        except OSError:
            pass


class P:
    # Timeouts are set once at open. On Windows every pyserial timeout change calls SetCommState, which can put
    # class control requests (SET_LINE_CODING, DTR/RTS) on the bus mid-protocol; v3.1324 sends none after open.
    def __init__(self, port):
        self.s = serial.Serial(port, 115200, timeout=0.02, write_timeout=5)

    def w(self, b):
        self.s.write(b)

    def r(self, n, t=2.0):
        b = b''
        end = time.time() + t
        while len(b) < n and time.time() < end:
            b += self.s.read(n - len(b))
        if len(b) != n:
            say(f'  short read {len(b)}/{n}: {b.hex()}')
        return b

    def drain(self, t):
        """Read whatever arrives until t s of silence."""
        got = b''
        end = time.time() + t
        while time.time() < end:
            b = self.s.read(65536)
            if b:
                got += b; end = time.time() + t
        return got

    def echo(self, b):
        self.w(b)
        got = self.r(len(b))
        if got != b:
            raise RuntimeError(f'echo mismatch sent {b.hex()} got {got.hex()}')

    def status(self, what):
        st = struct.unpack('>H', self.r(2))[0]
        say(f'  {what} status 0x{st:04x}')
        if st >= 0x1000:
            raise RuntimeError(f'{what} failed 0x{st:04x}')
        return st


def main():
    (da1, addr, siglen), (da2, addr2, _) = regions(DA_FILE)
    say(f'config {CFG}; DA1 {len(da1):#x} B -> {addr:#010x} sig {siglen}; DA2 {len(da2):#x} B -> {addr2:#010x}')
    if find_port():
        say('stale preloader port present; waiting for it to go away (unplug the phone) ...')
        while find_port():
            time.sleep(0.1)
    say('waiting for preloader 0e8d:2000 ...')
    while not (port := find_port()):
        time.sleep(0.02)
    say('port', port)
    t0 = time.time()
    while True:
        try:
            p = P(port); break
        except serial.SerialException as e:
            if time.time() - t0 > 3:
                raise RuntimeError(f'cannot open {port}: {e}')
            time.sleep(0.02)
    say('opened')
    t0 = time.time()
    while True:
        p.s.reset_input_buffer(); p.w(b'\xa0')
        if p.r(1, 0.05) == b'\x5f':
            break
        if time.time() - t0 > 3:
            raise RuntimeError('no handshake')
    for a, b in ((0x0a, 0xf5), (0x50, 0xaf), (0x05, 0xfa)):
        p.w(bytes([a]))
        if p.r(1) != bytes([b]):
            raise RuntimeError('handshake mismatch')
    say('handshake ok')
    p.echo(b'\xfd'); hw = p.r(2).hex(); p.status('GET_HW_CODE'); say('  hwcode', hw)
    p.w(b'\xfe'); blver = p.r(1)[0]; say(f'  GET_BL_VER -> {blver:#04x}')
    p.w(b'\xff'); bromver = p.r(1)[0]; say(f'  GET_VERSION -> {bromver:#04x}')
    p.echo(b'\xd4'); p.echo(struct.pack('>I', 0x10007000)); p.echo(struct.pack('>I', 1)); p.status('WRITE32 setup')
    p.echo(struct.pack('>I', 0x22000000)); p.status('WRITE32 data')
    p.echo(b'\xd7'); p.echo(struct.pack('>I', addr)); p.echo(struct.pack('>I', len(da1))); p.echo(struct.pack('>I', siglen))
    p.status('SEND_DA setup')
    for i in range(0, len(da1), 1024):
        p.w(da1[i:i + 1024])
    say('  SEND_DA checksum', p.r(2).hex())
    p.status('SEND_DA')
    p.echo(b'\xd5'); p.echo(struct.pack('>I', addr)); p.status('JUMP_DA')
    say('DA sync', p.r(1, 5).hex())
    say('DA version/chip', p.r(3, 3).hex())

    if CFG == 'win':
        parts = [bytes([bromver]), bytes([blver]), struct.pack('>H', 8), b'\x00', struct.pack('>I', 0x7007FFFF),
                 struct.pack('>I', 0), b'\x02', b'\x00']
    elif CFG == 'linux':
        parts = [bytes([bromver, blver]) + struct.pack('>H', 8) + b'\x00' + struct.pack('>I', 0x7007FFFF)
                 + b'\x01' + struct.pack('>I', 0) + b'\x01\x01\x02\x00']
    else:
        raise SystemExit(f'unknown Y330_CFG {CFG}')
    say('stage-2 config', ' '.join(x.hex() for x in parts), f'({sum(map(len, parts))} B, {len(parts)} writes)')
    for x in parts:
        p.w(x)
    say('  config reply', p.r(4, 5).hex())
    time.sleep(1.0)  # v3.1324 pauses ~1 s here (DA1 DRAM size test)

    PKT = 0x1000
    say(f'stage-2 header {addr2:#010x} {len(da2):#x} {PKT:#x} (3x4 B)')
    for v in (addr2, len(da2), PKT):
        p.w(struct.pack('>I', v))
        say(f'  wrote {v:#x}')
    say('  header ->', p.r(1, 5).hex() or '(none)')
    n = 0
    for pos in range(0, len(da2), PKT):
        p.w(da2[pos:pos + PKT])
        ack = p.r(1, 5)
        n += 1
        if ack != b'\x5a':
            say(f'  packet {n} at {pos:#x}: no ACK ({ack.hex() or "none"})')
            say('  later:', p.drain(3).hex() or '(none)')
            say('STALL; power-cycle the phone.')
            return
    say(f'  all {n} packets ACKed')
    say('  after last packet:', p.r(1, 3).hex() or '(none)')
    p.w(b'\x5a')
    info = p.drain(2.0)
    say(f'DA2 report ({len(info)} B):', info.hex())
    if b'\xec\x00\x00\x00' in info or len(info) > 100:
        say('DA2 RUNNING')
    say('done; no storage command sent. Power-cycle the phone to return to Android.')


if __name__ == '__main__':
    try:
        main()
    except Exception as e:
        say('ABORT', repr(e))
        raise
