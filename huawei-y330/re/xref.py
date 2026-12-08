"""Find Thumb/ARM instructions whose computed PC-relative address hits a target.
usage: uv run xref.py FILE BASE 'string or 0xADDR' ..."""
import struct, sys, capstone as c
from capstone import arm
d = open(sys.argv[1], 'rb').read(); base = int(sys.argv[2], 0)
targets = {}
for t in sys.argv[3:]:
    targets[int(t, 0) if t.startswith('0x') else base + d.index(t.encode())] = t
for mode, name, step in ((c.CS_MODE_THUMB, 'thumb', 2), (c.CS_MODE_ARM, 'arm', 4)):
    md = c.Cs(c.CS_ARCH_ARM, mode); md.detail = True; md.skipdata = True
    for i in md.disasm(d, base):
        if i.id in (arm.ARM_INS_ADR, arm.ARM_INS_LDR, arm.ARM_INS_ADD, arm.ARM_INS_ADDW):
            for op in i.operands:
                hit = None
                if op.type == arm.ARM_OP_MEM and op.mem.base == arm.ARM_REG_PC:
                    a = ((i.address + (4 if name == 'thumb' else 8)) & ~3) + op.mem.disp
                    if 0 <= a - base < len(d) - 3:
                        v = struct.unpack_from('<I', d, a - base)[0]
                        hit = v if v in targets else (a if a in targets else None)
                elif op.type == arm.ARM_OP_IMM and i.id == arm.ARM_INS_ADR:
                    a = ((i.address + (4 if name == 'thumb' else 8)) & ~3) + op.imm
                    hit = a if a in targets else None
                if hit:
                    print(f'{name} {i.address:#x}: {i.mnemonic} {i.op_str}  -> {targets[hit]!r}')
