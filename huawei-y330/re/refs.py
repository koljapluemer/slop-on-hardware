"""Find code that references a DA1 string. usage: uv run refs.py da1.bin LOADADDR 'string'"""
import struct, sys
d = open(sys.argv[1], 'rb').read(); base = int(sys.argv[2], 0)
for s in sys.argv[3:]:
    a = base + d.index(s.encode())
    pools = [i for i in range(0, len(d) - 3, 4) if struct.unpack_from('<I', d, i)[0] == a]
    print(f'{s!r} @ {a:#x}: literal words at', [hex(base + i) for i in pools])
