#!/usr/bin/env python3
"""Run mtkclient (/data/x5/mtkclient) with its legacy DA path adapted to the Huawei MT6572 Secboot DA.

That DA (v4.2) sends SYNC 0xC0 followed directly by DA_MAJOR, DA_MINOR, BBCHIP (04 02 88) and then
waits for the stage-2 config. mtkclient (like SP Flash Tool v5) expects a NAND/eMMC info block and a
host ACK before those three bytes. This wrapper swaps that one block in memory; the checkout is not
modified. All other arguments go to mtk.py unchanged.

usage: <mtkclient venv python> -I mtk_oldda.py ro 0x1d80000 0x1800000 OUT --loader DA --stock --noreconnect
"""
import inspect, os, re, sys, textwrap, time

MTK = '/data/x5/mtkclient'
sys.path.insert(0, MTK)
from mtkclient.Library.DA.legacy import dalegacy_lib as m  # noqa: E402

src = textwrap.dedent(inspect.getsource(m.DALegacy.upload_da1))
pat = re.compile(r'( *)self\.info\("Reading nand info"\).*?self\.info\(f"ACK: \{hexlify\(ackval\)\.decode\(\'utf-8\'\)\}"\)\n', re.S)
assert len(pat.findall(src)) == 1, 'patch anchor not found exactly once'
new = (r'\1ackval = self.usbread(3)\n'
       r'\1self.info("Old-DA version/chip: " + hexlify(ackval).decode())\n'
       r'\1self.daconfig.storage.flashtype = "emmc"\n')
src = pat.sub(new, src, count=1)
ns = {}
exec(compile(src, m.__file__ + ' [oldda patch]', 'exec'), m.__dict__, ns)
m.DALegacy.upload_da1 = ns['upload_da1']

# Stage-2 packet size is announced by the host in the DA2 header. Default 0x1000 is an exact multiple of
# the 512 B USB packet, so the DA never sees a short packet ending a block; Y330_PKT=0x3f0 avoids that.
PKT = int(os.environ.get('Y330_PKT', '0x1000'), 0)
_send = m.DALegacy.brom_send
# Y330_PAD=N appends N zero bytes to stage 2 and announces the longer length, so that len % PKT != 0:
# DA1 then never issues a 0-byte read, which blocks (DA2 0x21740 is a multiple of 4).
PAD = int(os.environ.get('Y330_PAD', '0'), 0)
# Y330_WAIT=S sleeps S seconds before the stage-2 header. The probe that got packets ACKed (A/B) waited ~8 s
# after the config reply, while DA1 runs its DRAM size test; mtkclient waits ~0.35 s.
WAIT = float(os.environ.get('Y330_WAIT', '0'))
def brom_send(self, dasetup, dadata, stage, packetsize=0x1000):
    self.info(f'stage {stage} packet size {PKT:#x}, pad {PAD}, wait {WAIT}s')
    time.sleep(WAIT)
    region = dasetup.da_loader.region[stage]
    region.m_len += PAD
    try:
        return _send(self, dasetup, dadata + b'\0' * PAD, stage, packetsize=PKT)
    finally:
        region.m_len -= PAD
m.DALegacy.brom_send = brom_send

# Y330_PROBE_FLOW=1: put on the wire exactly what probe/oldda_probe.py sends, the one flow that got stage-2
# packets ACKed (2026-12-08 tests A/B). The stage-2 config is one 18 B write (bmtflag 1, bmtpartsize 0, extclock 2,
# msdc 0); mtkclient's field-by-field config delivered only 16 B (bmtflag 0, 0xa8) and the DA refused the rest.
# The stage-2 header is one 12 B write. Then the packets as usual.
if os.environ.get('Y330_PROBE_FLOW') == '1':
    from struct import pack
    def set_stage2_config(self, hwcode):
        cfg = (pack('B', self.mtk.config.bromver) + pack('B', self.mtk.config.blver) + pack('>H', 0x08) + b'\x00'
               + pack('>I', 0x7007FFFF) + b'\x01' + pack('>I', 0) + b'\x01\x01\x02\x00')
        self.info(f'stage-2 config (probe flow) {cfg.hex()}')
        self.usbwrite(cfg)
        ret = self.usbread(4)
        self.info(f'stage-2 config reply {ret.hex()}')
        return ret == b'\x00\x00\x00\x00'
    m.DALegacy.set_stage2_config = set_stage2_config

    def brom_send(self, dasetup, dadata, stage, packetsize=0x1000):
        region = dasetup.da_loader.region[stage]
        data = dadata + b'\0' * PAD
        size = region.m_len + PAD
        self.info(f'stage {stage} (probe flow) {size:#x} B to {region.m_start_addr:#x}, packet {PKT:#x}, wait {WAIT}s')
        if size % PKT == 0:
            self.error('size is a multiple of the packet size; DA1 would block on a 0-byte read'); return False
        time.sleep(WAIT)
        self.usbwrite(pack('>III', region.m_start_addr, size, PKT))
        if self.usbread(1) != self.Rsp.ACK:
            self.error('stage-2 header not ACKed'); return False
        for pos in range(0, size, PKT):
            self.usbwrite(data[pos:pos + PKT])
            ack = self.usbread(1)
            if ack != self.Rsp.ACK:
                self.error(f'stage {stage}: no ACK after {pos:#x}: {ack.hex()}'); return False
        # DA1 has jumped to DA2; mtkclient's usual closing exchange with DA2 (host ACK, DA2 ACK)
        time.sleep(0.5)
        self.usbwrite(self.Rsp.ACK)
        ack = self.usbread(1)
        self.info(f'DA2 answer to host ACK: {ack.hex()}')
        if ack == self.Rsp.ACK:
            self.info(f'Successfully uploaded stage {stage}')
            return True
        return False
    m.DALegacy.brom_send = brom_send

# Y330_CFG_EXT=1: end the stage-2 config the MT6580 way (slc_percent 00000001, then "FF" + 14x00 +
# FF000000, as in saleemrashid mtk_da.c). Only the tail branch of set_stage2_config depends on hwcode.
if os.environ.get('Y330_CFG_EXT') == '1':
    _cfg = m.DALegacy.set_stage2_config
    def set_stage2_config(self, hwcode):
        self.info('stage-2 config with MT6580 extension')
        return _cfg(self, 0x6580)
    m.DALegacy.set_stage2_config = set_stage2_config

# Y330_WIN_FLOW=1: replay what SP Flash Tool v3.1324 sent on bare-metal Windows (run 8, probe/20261208/win-run8/).
# Stage-2 config is 15 B in 8 writes: after nand_acccon the DA reads one 4-byte field, then extclock and msdc.
# The 18 B probe config had 3 bytes more (01 02 00), which DA1 then took as the start of the stage-2 header.
# Then 1 s pause, header as 3x4 B, DA2 in 0x1000 B writes each ACKed; after the remainder the DA sends one
# more 5a, the host answers 5a, and DA2 sends a 194 B info block ending in c1. This mode stops there:
# it logs the block and exits without sending any command to DA2 (nothing read from or written to storage).
if os.environ.get('Y330_WIN_FLOW') == '1':
    from struct import pack
    def set_stage2_config(self, hwcode):
        fields = [b'\xff', b'\x01', b'\x00\x08', b'\x00', pack('>I', 0x7007FFFF), pack('>I', 0), b'\x02', b'\x00']
        self.info('stage-2 config (Windows flow) ' + ' '.join(f.hex() for f in fields))
        for f in fields:
            self.usbwrite(f)
        ret = self.usbread(4)
        self.info(f'stage-2 config reply {ret.hex()}')
        time.sleep(1.0)
        return ret == b'\x00\x00\x00\x00'
    m.DALegacy.set_stage2_config = set_stage2_config

    def brom_send(self, dasetup, dadata, stage, packetsize=0x1000):
        region = dasetup.da_loader.region[stage]
        addr, size, pkt = region.m_start_addr, region.m_len, 0x1000
        self.info(f'stage {stage} (Windows flow) {size:#x} B to {addr:#x}, packet {pkt:#x}')
        for word in (addr, size, pkt):
            self.usbwrite(pack('>I', word))
        ack = self.usbread(1)
        if ack != self.Rsp.ACK:
            self.error(f'stage-2 header not ACKed: {ack.hex()}'); return False
        for pos in range(0, size, pkt):
            self.usbwrite(dadata[pos:pos + pkt])
            ack = self.usbread(1)
            if ack != self.Rsp.ACK:
                self.error(f'stage {stage}: no ACK after {pos:#x}: {ack.hex()}'); return False
        self.info(f'all {(size + pkt - 1) // pkt} packets ACKed')
        ack = self.usbread(1)
        self.info(f'DA after last packet: {ack.hex()} (Windows: 5a)')
        self.usbwrite(self.Rsp.ACK)
        info = self.usbread(194)
        self.info(f'DA2 info block {len(info)} B: {info.hex()}')
        ok = info[:4] == bytes.fromhex('00000bc3') and info[-1:] == b'\xc1'
        self.info('DA2 RUNNING: info block matches Windows (00000bc3 ... c1)' if ok else 'DA2 info differs from Windows')
        sys.stdout.flush()
        if ok and READ:
            ok = win_read(self, *READ)
        elif ok and WRITE:
            ok = win_write(self, *WRITE)
        os._exit(0 if ok else 3)
    m.DALegacy.brom_send = brom_send

    def win_read(self, addr, length, path):
        """Readback as SP Flash Tool v3.1324 does it (run 8 frames 856-884). Physical eMMC address."""
        def ask(cmd, n, expect=None):
            self.usbwrite(cmd)
            r = self.usbread(n)
            self.info(f'{cmd.hex()} -> {r.hex()}')
            return expect is None or r == expect
        if not (ask(b'\xf0', 4) and ask(b'\x60', 1, b'\x5a') and ask(b'\x00', 1, b'\x5a')):
            self.error('setup before read not ACKed'); return False
        self.usbwrite(b'\xd6'); self.usbwrite(b'\x02')
        self.usbwrite(pack('>Q', addr)); self.usbwrite(pack('>Q', length))
        r = self.usbread(1)
        if r != b'\x5a':
            self.error(f'read command not ACKed: {r.hex()}'); return False
        blk = 0x400
        self.usbwrite(pack('>I', blk))
        out = bytearray()
        t0 = time.time()
        while len(out) < length:
            d = self.usbread(blk + 2)
            data, ck = d[:blk], int.from_bytes(d[blk:], 'big')
            if len(d) != blk + 2 or sum(data) & 0xffff != ck:
                self.error(f'block at +{len(out):#x}: got {len(d)} B, checksum {sum(data) & 0xffff:#06x} vs {ck:#06x}')
                return False
            out += data
            self.usbwrite(b'\x5a')
        open(path, 'wb').write(out[:length])
        import hashlib
        self.info(f'read {length:#x} B from {addr:#x} in {time.time() - t0:.1f}s -> {path} '
                  f'sha256 {hashlib.sha256(out[:length]).hexdigest()}')
        return True

    def win_write(self, addr, path):
        """eMMC write as SP Flash Tool v3.1324 Write Memory does it (run 9b, probe/20261209/win-run9b/).
        Sent directly after the DA2 info block: 62 01 08, addr 8 B BE, len 8 B BE, packet 4 B BE -> 5a, host 5a;
        per packet: data + sum16 BE -> 69, host 5a before the next one; end: d9 -> 5a, 00000000 -> 5a."""
        import hashlib
        data = open(path, 'rb').read()
        pkt = 0x100000
        self.info(f'WRITE {len(data):#x} B from {path} (sha256 {hashlib.sha256(data).hexdigest()}) to {addr:#x}')
        for f in (b'\x62', b'\x01', b'\x08', pack('>Q', addr), pack('>Q', len(data)), pack('>I', pkt)):
            self.usbwrite(f)
        r = self.usbread(1)
        if r != b'\x5a':
            self.error(f'write command not ACKed: {r.hex()}'); return False
        self.usbwrite(b'\x5a')
        t0 = time.time()
        for pos in range(0, len(data), pkt):
            if pos:
                self.usbwrite(b'\x5a')
            chunk = data[pos:pos + pkt]
            self.usbwrite(chunk)
            self.usbwrite(pack('>H', sum(chunk) & 0xffff))
            r = self.usbread(1)
            if r != b'\x69':
                self.error(f'packet at +{pos:#x} answered {r.hex()} (expected 69)'); return False
            self.info(f'packet +{pos:#x} written')
        self.usbwrite(b'\xd9')
        r1 = self.usbread(1)
        self.usbwrite(pack('>I', 0))
        r2 = self.usbread(1)
        self.info(f'finish: d9 -> {r1.hex()}, 00000000 -> {r2.hex()} ({time.time() - t0:.1f}s)')
        return r1 == r2 == b'\x5a'

    # Y330_WRITE=ADDR:FILE writes FILE at a physical eMMC address. Guard: only addresses in Y330_WRITE_ALLOW
    # (default: bootimg 0x3180000, recovery 0x3980000), so a typo cannot hit preloader, nvram or partition tables.
    WRITE = os.environ.get('Y330_WRITE')
    if WRITE:
        a, p = WRITE.split(':', 1)
        allow = [int(x, 0) for x in os.environ.get('Y330_WRITE_ALLOW', '0x3180000,0x3980000').split(',')]
        assert int(a, 0) in allow, f'write address {a} not in Y330_WRITE_ALLOW'
        WRITE = (int(a, 0), p)
        assert not os.environ.get('Y330_READ'), 'Y330_READ and Y330_WRITE are separate runs'

    # Y330_READ=ADDR:LEN:FILE reads one range after DA2 starts (physical address = dumchar_info start + 0x01400000).
    READ = os.environ.get('Y330_READ')
    if READ:
        a, n, p = READ.split(':', 2)
        READ = (int(a, 0), int(n, 0), p)

sys.argv = [MTK + '/mtk.py'] + sys.argv[1:]
import runpy  # noqa: E402
runpy.run_path(MTK + '/mtk.py', run_name='__main__')
