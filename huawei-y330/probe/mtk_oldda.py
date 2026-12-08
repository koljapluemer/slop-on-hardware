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

# Y330_CFG_EXT=1: end the stage-2 config the MT6580 way (slc_percent 00000001, then "FF" + 14x00 +
# FF000000, as in saleemrashid mtk_da.c). Only the tail branch of set_stage2_config depends on hwcode.
if os.environ.get('Y330_CFG_EXT') == '1':
    _cfg = m.DALegacy.set_stage2_config
    def set_stage2_config(self, hwcode):
        self.info('stage-2 config with MT6580 extension')
        return _cfg(self, 0x6580)
    m.DALegacy.set_stage2_config = set_stage2_config

sys.argv = [MTK + '/mtk.py'] + sys.argv[1:]
import runpy  # noqa: E402
runpy.run_path(MTK + '/mtk.py', run_name='__main__')
