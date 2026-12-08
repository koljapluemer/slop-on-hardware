import sys, collections
from unicorn import *
from unicorn.arm_const import *
B1=open(sys.argv[1],'rb').read(); BASE=0x80100200
MAXI=int(sys.argv[2]) if len(sys.argv)>2 else 20_000_000
mu=Uc(UC_ARCH_ARM, UC_MODE_ARM)
mu.mem_map(0x80000000, 64<<20)          # PSRAM
mu.mem_map(0x00000000, 0x200000)        # iram/rom area
mu.mem_write(BASE, B1)
mmio=collections.OrderedDict()
log=open(sys.argv[3] if len(sys.argv)>3 else '/dev/stdout','w')
regs={}; readcount=collections.Counter(); flip={}
def mm(uc, access, addr, size, value, ud):
    pc=uc.reg_read(UC_ARM_REG_PC)
    if access==UC_MEM_WRITE:
        regs[addr]=value; log.write(f"W {addr:08x} {value:08x} pc={pc:08x}\n")
    else:
        k=(pc,addr); readcount[k]+=1
        v=regs.get(addr,0)
        if readcount[k]>50: v=~v & 0xffffffff if readcount[k]%2 else v  # break polling loops
        if readcount[k]>5000: v=0xffffffff
        uc.mem_write(addr, (v & ((1<<(8*size))-1)).to_bytes(size,'little'))
        if readcount[k]<=3: log.write(f"R {addr:08x} -> {v:08x} pc={pc:08x}\n")
for base in range(0x20000000, 0x80000000, 0x01000000):
    mu.mem_map(base, 0x01000000)
    mu.hook_add(UC_HOOK_MEM_READ|UC_HOOK_MEM_WRITE, mm, begin=base, end=base+0xffffff)
mu.mem_map(0xe0000000, 0x10000000); mu.mem_map(0xfff00000,0x100000)
def bad(uc, access, addr, size, value, ud):
    log.write(f"UNMAPPED {access} {addr:08x} pc={uc.reg_read(UC_ARM_REG_PC):08x}\n"); return False
mu.hook_add(UC_HOOK_MEM_UNMAPPED, bad)
mu.reg_write(UC_ARM_REG_SP, 0x80f00000)
STUBS={int(x.split(':')[0],16):int((x.split(':')+['0'])[1],16) for x in (sys.argv[4].split(',') if len(sys.argv)>4 and sys.argv[4] else [])}
def code(uc, addr, size, ud):
    if addr in STUBS:
        log.write(f"STUB {addr:08x} lr={uc.reg_read(UC_ARM_REG_LR):08x}\n")
        uc.reg_write(UC_ARM_REG_R0, STUBS[addr]); uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))
for a in STUBS: mu.hook_add(UC_HOOK_CODE, code, begin=a, end=a)
MARKS=[int(x,16) for x in (sys.argv[5].split(',') if len(sys.argv)>5 else [])]
def mark(uc, addr, size, ud): log.write(f"MARK {addr:08x} r0={uc.reg_read(UC_ARM_REG_R0):x} r1={uc.reg_read(UC_ARM_REG_R1):x} lr={uc.reg_read(UC_ARM_REG_LR):08x}\n")
for a in MARKS: mu.hook_add(UC_HOOK_CODE, mark, begin=a, end=a)
try: mu.emu_start(BASE, 0xffffffff, count=MAXI)
except UcError as e: log.write(f"STOP {e} pc={mu.reg_read(UC_ARM_REG_PC):08x}\n")
log.write(f"END pc={mu.reg_read(UC_ARM_REG_PC):08x}\n")
