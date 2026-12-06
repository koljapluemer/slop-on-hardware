#!/usr/bin/env python3
"""Run mtkclient (/data/x5/mtkclient) with its legacy DA path adapted to the Huawei MT6572 Secboot DA.

That DA (v4.2) sends SYNC 0xC0 followed directly by DA_MAJOR, DA_MINOR, BBCHIP (04 02 88) and then
waits for the stage-2 config. mtkclient (like SP Flash Tool v5) expects a NAND/eMMC info block and a
host ACK before those three bytes. This wrapper swaps that one block in memory; the checkout is not
modified. All other arguments go to mtk.py unchanged.

usage: <mtkclient venv python> -I mtk_oldda.py ro 0x1d80000 0x1800000 OUT --loader DA --stock --noreconnect
"""
import inspect, re, sys, textwrap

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

sys.argv = [MTK + '/mtk.py'] + sys.argv[1:]
import runpy  # noqa: E402
runpy.run_path(MTK + '/mtk.py', run_name='__main__')
