#!/usr/bin/env python3
"""Probe the Huawei Secboot MT6572 DA (v4.2, old post-sync handshake) over the preloader port.

Read-only: handshake, disable watchdog, upload the signed DA1 unmodified, jump, then send the
legacy stage-2 config and log whatever the DA answers. Issues no storage commands.
Run with the phone in Android; it waits for 0e8d:2000 and must be started before `adb reboot`.

usage: oldda_probe.py MTK_AllInOne_DA.bin LOGFILE
Y330_LOOP_AT=0x81000000 also sends a 4-byte `b .` as stage 2 there (DRAM write test).
"""
import glob, os, struct, sys, time
import serial

DA_FILE, LOG = sys.argv[1], sys.argv[2]
log = open(LOG, 'w', buffering=1)


def say(*a):
    s = f"{time.strftime('%H:%M:%S')}.{int(time.time() * 1000) % 1000:03d} " + ' '.join(str(x) for x in a)
    print(s); log.write(s + '\n')


def da1_from_file(path):
    d = open(path, 'rb').read()
    count = struct.unpack_from('<I', d, 0x68)[0]
    for i in range(count):
        o = 0x6c + i * 0xdc
        magic, hw = struct.unpack_from('<HH', d, o)
        if magic == 0xdada and hw == 0x6572:
            buf, ln, start, sigoff, siglen = struct.unpack_from('<5I', d, o + 0x14 + 0x14)
            return d[buf:buf + ln], start, siglen
    raise SystemExit('no MT6572 entry')


def find_port():
    for dev in glob.glob('/sys/bus/usb/devices/*'):
        try:
            if open(dev + '/idVendor').read().strip() == '0e8d' and open(dev + '/idProduct').read().strip() == '2000':
                tty = glob.glob(dev + '/*/tty/tty*')
                if tty:
                    return '/dev/' + os.path.basename(tty[0])
        except OSError:
            pass


class P:
    def __init__(self, port):
        self.s = serial.Serial(port, 115200, timeout=1)

    def w(self, b):
        self.s.write(b)

    def r(self, n, t=2.0):
        self.s.timeout = t
        b = self.s.read(n)
        if len(b) != n:
            say(f'  short read {len(b)}/{n}: {b.hex()}')
        return b

    def echo(self, b):
        self.w(b)
        got = self.r(len(b))
        if got != b:
            raise RuntimeError(f'echo mismatch sent {b.hex()} got {got.hex()}')

    def status(self, what):
        st = struct.unpack('>H', self.r(2))[0]
        say(f'  {what} status 0x{st:04x}')
        if st >= 0x1000:  # 0x0000..0x0003 are OK/warnings in preloader replies
            raise RuntimeError(f'{what} failed 0x{st:04x}')
        return st


def main():
    da1, addr, siglen = da1_from_file(DA_FILE)
    say(f'DA1 {len(da1)} bytes -> 0x{addr:08x}, sig {siglen}')
    say('waiting for preloader 0e8d:2000 ...')
    while not (port := find_port()):
        time.sleep(0.02)
    say('port', port)
    for _ in range(100):
        try:
            p = P(port); break
        except serial.SerialException:
            time.sleep(0.01)
    # handshake: the preloader spams READY; keep sending A0 until it answers 5F
    t0 = time.time()
    while True:
        p.s.reset_input_buffer(); p.w(b'\xa0')
        p.s.timeout = 0.05
        if p.s.read(1) == b'\x5f':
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
    # disable watchdog: WRITE32 0x10007000 = 0x22000000
    p.echo(b'\xd4'); p.echo(struct.pack('>I', 0x10007000)); p.echo(struct.pack('>I', 1)); p.status('WRITE32 setup')
    p.echo(struct.pack('>I', 0x22000000)); p.status('WRITE32 data')
    # SEND_DA
    p.echo(b'\xd7'); p.echo(struct.pack('>I', addr)); p.echo(struct.pack('>I', len(da1))); p.echo(struct.pack('>I', siglen))
    p.status('SEND_DA setup')
    for i in range(0, len(da1), 1024):
        p.w(da1[i:i + 1024])
    ck = p.r(2).hex()
    x = 0
    for i in range(0, len(da1) - 1, 2):
        x ^= struct.unpack_from('<H', da1, i)[0]
    say(f'  SEND_DA checksum target {ck} host {struct.pack(">H", x).hex()}/{struct.pack("<H", x).hex()}')
    p.status('SEND_DA')
    p.echo(b'\xd5'); p.echo(struct.pack('>I', addr)); p.status('JUMP_DA')
    sync = p.r(1, 5)
    say('DA sync', sync.hex())
    ver = p.r(3, 3)
    say('DA version/chip bytes', ver.hex())
    # extra bytes, if any, before we speak
    extra = p.r(64, 1.0)
    say('unsolicited after version:', extra.hex() or '(none)')
    # legacy stage-2 config (mtkclient set_stage2_config, base fields, MT6572 defaults)
    cfg = (struct.pack('B', bromver) + struct.pack('B', blver) + struct.pack('>H', 0x08) + b'\x00'
           + struct.pack('>I', 0x7007FFFF) + b'\x01' + struct.pack('>I', 0) + b'\x01' + b'\x01' + b'\x02' + b'\x00')
    say('sending stage-2 config', cfg.hex())
    p.w(cfg)
    resp = b''
    t0 = time.time()
    while time.time() - t0 < 8:
        b = p.r(256, 0.5)
        if b:
            resp += b; say('  DA ->', b.hex())
    say('total DA reply after config:', len(resp), 'bytes')
    if (at := os.environ.get('Y330_LOOP_AT')):
        # LoadDAToDRAM (DA1 0x20071b6): base, len, pkt -> 5a; read(base, pkt) -> 5a; read(rest=0) -> 5a; bx base.
        # Payload is ARM `b .`, so after the jump the DA just spins in RAM.
        base = int(at, 0)
        say(f'stage-2 header: 4-byte `b .` at {base:#010x}, packet 4')
        p.w(struct.pack('>III', base, 4, 4))
        say('  header ->', p.r(1, 3).hex() or '(none)')
        p.w(b'\xfe\xff\xff\xea')
        say('  packet ->', p.r(1, 5).hex() or '(none)')
        say('  final  ->', p.r(1, 5).hex() or '(none)')
    say('done; DA left waiting. Power-cycle the phone to return to Android.')


if __name__ == '__main__':
    try:
        main()
    except Exception as e:
        say('ABORT', repr(e))
        raise
