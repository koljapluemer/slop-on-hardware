"""Disassemble a slice. usage: uv run dis.py FILE BASE START COUNT [arm|thumb]"""
import sys, capstone as c
d = open(sys.argv[1], 'rb').read(); base = int(sys.argv[2], 0); start = int(sys.argv[3], 0); n = int(sys.argv[4], 0)
mode = c.CS_MODE_THUMB if (sys.argv[5:] or ['arm'])[0] == 'thumb' else c.CS_MODE_ARM
md = c.Cs(c.CS_ARCH_ARM, mode); md.skipdata = True
for k, i in enumerate(md.disasm(d[start - base:], start)):
    if k >= n: break
    print(f'{i.address:#010x}  {i.bytes.hex():<10} {i.mnemonic} {i.op_str}')
