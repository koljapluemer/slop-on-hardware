# UMS9117 boot-ROM: how it reads flash (route 2, checkpoint A)

Desk analysis of `dumps/brom.bin` (32 KiB at `0xffff0000`, sha256 `1c633df8…2e7c`), cross-checked
against the decompiled Nokia 2660 FDL2/boot0 (`lovelytingy/Nokia-2660-RE`, `ghidra/exports/`).
Plan: `route2-checkpoint-A.md`. Tools: `objdump -M force-thumb` plus a small script that resolves
`ldr rX,[pc,#]` literals. All addresses below are in the ROM unless marked as RAM.

**Verdict: GO.** The flash controller, its init, and the SPI-NAND read sequence are fully readable from
the ROM. The Nokia FDL2 programs **the same controller with byte-identical init values** and adds the
READ ID sequence. Details are in the "Checkpoint B plan" section below.

## ROM map

| Addr | What |
|---|---|
| `0xffff0000` | Vectors. Reset → `0xffff0024` (ARM): clear regs, SVC mode, SP=`0x1ff0`, call `0xffff1fb6` |
| `0xffff1fb6` | Warm-boot check: if `0x402e002c` bit5 is set, jump to `*(0x402e3110)` |
| `0xffff00a8` | ARM-compiler `__scatterload` (copies `.data` `0xffff6e28`→RAM `0x2000` (0xb4 B), zeroes RAM `0x20b4..0x59b4` and `0x6000..0x600c`) → `__rt_entry` `0xffff0124` |
| `0xffff2090` | **main**: init (`0x22d0`: clocks, UART, keypad), keypad scan (`0x2410`); key held → USB download `0xffff201e`. Then boot-mode index `0x2462` → `blx [RAM 0x2008 + 4*idx]` |
| `0xffff2462` | Boot strap: `v = 0x402e002c & 3`. `v==1` → idx 0 (download only). `v==2` → idx 1, RAM `0x2028`=1 (**SPI NAND**). `v==0/3` → idx 1, `0x2028`=0 (**parallel NAND**) |
| `0xffff201e` | idx 0: USB/UART download (`0x51ec`, answers `SPRD3`), then run `0x6200` |
| `0xffff2050` | idx 1: flash boot `0x2d52`; on fail → download `0x1ff0` |
| `0xffff2d52` | **Flash boot**: ctx on stack, `ctx.mode = (0x2028 ? 3 : 0)`; `probe(ctx, cfgtab 0xffff6a1c, 8)` → `load(ctx)`, two tries |
| `0xffff2b6a` | `probe`: for each of 8 geometry cfgs × 9 candidate pages, read 512 B header, check `DHTB` v1, take geometry from header |
| `0xffff2cea` / `0xffff2c44` | `load`: read the SPL (≤ 32 KiB) page by page with ECC into `0x6200`, 2 copies |
| `0xffff1ef0` | Verify image (secure-boot hash/sig when fused) and jump to `0x6200+0x200` |
| `0xffff2eb4` | **`nand_init(mode)`** → `0x2dc0` (AHB enable/reset), `0x2df0` (pins), `0x2e9c` (clock), controller regs |
| `0xffff305a` | **`nand_reset(mode)`** |
| `0xffff300c` | SPI `set_feature(addr, val)` |
| `0xffff3662` | **`read_header_sector(ctx, row)`**: read one 512 B sector of page `row` to `ctx->buf` |
| `0xffff319a` | `read_page(ctx, row, nsect)`: full page read with ECC (used by `load`) |
| `0xffff2f52` / `0xffff2f5a` | microcode buffer: reset index (RAM `0x202a`=0) / append 16-bit instruction |
| `0xffff2f98` | `wait_done(timeout)`: poll `+0x10` bit24, then clear; return 2 on timeout |
| `0xffff2f8a` | clear int status: `+0x10 |= 0x7f00` |
| `0xffff2fd0` | ECC status of sector i (9-bit field in `+0x40..`; `0x1ff` = uncorrectable → 5) |
| `0xffff29d8` / `0xffff37e0` | build data-randomizer seed table (RAM `0x2884`, 0x110 B) / load it into the controller |
| `0xffff220c` | timer: `*(0x4023000c)` (free-running) |

ROM data: geometry cfg table `0xffff6a1c` (8 × 8 B), candidate header pages `0xffff6a5c`:
`0, 0x20, 0x40, 0x80, 0x100, 0x200, 0x400, 0x800, 0x1000`.

### MMIO seen in the ROM

| Base | Use (as seen in the code) |
|---|---|
| `0x21a00000` | **NAND controller** ("NANDCTL"; does both SPI and parallel NAND, has an ECC engine and a randomizer) |
| `0x20e00000` | AP AHB: `+0` bit9 = NAND controller enable, `+4` bit7 = its soft reset |
| `0x21500000` | AP clock: `+0x60` NAND clock select, `+0x24` |
| `0x402a0000` | Pin controller (NAND pads `0x402a0554..0594`, function select `0x402a0154..0194`) |
| `0x402e0000` | AON APB: `+0x2c` boot strap / status, `+0xb0`, `+0x568` |
| `0x40230000` | Timer (`+0xc` counter) |
| `0x40250000` | Keypad (boot-key detect) |
| `0x70000000`, `0x70100000`, `0x71300000` | UARTs (ROM log, tag table at `0xffff6948`) |
| `0x20e03000` | read in early init (`0x228a`) |

## Flash interface: both, selected by strap

The ROM drives one controller at `0x21a00000` in two modes:

- **SPI NAND** (`ctx.mode=3`, strap `0x402e002c[1:0] == 2`): instructions use standard SPI-NAND
  opcodes `0xFF` reset, `0x1F`/`0x0F` set/get feature, `0x13` page-read-to-cache, `0xC0` status poll,
  `0x6B` quad-output read from cache. The ROM never sends `0x9F`; it doesn't read the ID.
- **Parallel NAND** (`ctx.mode=0`, strap `0` or `3`): microcode `0x??CD` = CMD, `0x??A0` = ADDR, `0xB0`
  = wait R/B, `0xD0`/`0xD2` = read main/spare, `0x00FF` = end. Reads are `00 / col / row / 30` (large page)
  or `00 / col / row` (512 B page).

**Evidence for SPI NAND on this platform:** the Nokia 2660 FDL2 (same SoC) contains only the SPI path.
Its `NANDCTL_Open` (`FUN_801084f8`) writes the same values as the ROM's SPI branch of `0x2eb4`
(`+0x34=0x81000000`, `+0xb0/b4/b8=0x1004/0x1004/0x4013`, `+0xdc..ec=6/0x100/0x100/0xbf/0xc80`,
`+0x180=0x680`, `+0x188=3`, `+0x12c=0x548a`). Its pin setup (`FUN_80108276`) matches ROM `0x2df0`
register by register. It also uses the same reset program. **Our phone's strap is still unread**:
that's the first step of checkpoint B.

The emulator repo (`Nokia-2660-Emulator`) is not reliable here. Its "SFC" register map and `SPRD` header
magic don't match the ROM; its docs give both `0x21A00000` and `0x500A0000` as the base. Don't use it.

## Read sequence (SPI NAND), as the ROM does it

Microcode: 16-bit words packed two per 32-bit register from `0x21a00220` (even index = low half).
Meaning is inferred from use:
`0x00xx` = send byte xx · `0x1000` = read 1 byte into a result register · `0x3200`/`0x5200` = data phase
(to DMA) · `0x6000` = dummy · `0xE000` = end of SPI transaction · `0xE001` = repeat previous status read
until ready · `0xF000` = end of program.

```c
#define NC 0x21a00000
/* nand_init(mode=3)  — ROM 0x2eb4 */
W(0x20e00000) |= 0x200;  W(0x20e00004) |= 0x80; delay; W(0x20e00004) &= ~0x80;   // enable + reset
W(0x402e0000) |= 0x100000; W(0x402e00b0) |= 0x1000; W(0x402a0024) |= 0x1000;
for r in 0x402a0154..0x402a0194 step 4: W(r) = 0;                                 // 17 regs, pin func 0
for r in 0x402a0554..0x402a0594 step 4: W(r) = 0x300000;                         // pad config
W(0x402a0574) = 0x00300080; W(0x402a0558) = 0x00301000;
W(0x21500060) = 8 | 0x300;  W(0x21500024) = 2;                                    // NAND clock (Nokia FDL2: 3)
memset(NC+0x200, 0, 0x80);                                                         // DMA addr regs
W(NC+0x14)=0x3a493146; W(NC+0x18)=0x192a0000; W(NC+0x34)=0x81000000; W(NC+0x38)=0x00030005;
W(NC+0xb0)=0x1004; W(NC+0xb4)=0x1004; W(NC+0xb8)=0x4013; W(NC+0xbc)=0x00400010;
W(NC+0xdc)=6; W(NC+0xe0)=0x100; W(NC+0xe4)=0x100; W(NC+0xe8)=0xbf; W(NC+0xec)=0xc80;
W(NC+0x180)=0x680; W(NC+0x188)=3; W(NC+0x12c)=0x548a;

/* run(prog, timeout) */
idx=0; emit(...); W(NC+0x10) |= 0x7f00; W(NC+0) |= 1;                              // start
poll W(NC+0x10) bit24 (done); bit27 = error; afterwards W(NC+0x10) |= 0x7f00

/* nand_reset — ROM 0x305a */
W(NC+4)=0x01008176; W(NC+8)=0x0a1f33ff; W(NC+0xc)=0x2101000b; W(NC+0xec)=0x40002; W(NC+0xf8)|=2;
run{ 0x00FF, 0xE000, 0x000F, 0x00C0, 0x1000, 0xE001, 0xF000 }   // RESET; GET FEATURE C0 until !OIP

/* read ID — Nokia FDL2 FUN_8010866c (not in ROM) */
W(NC+4)=2; W(NC+0xf8)|=2; W(NC+8)=0x3000;
run{ 0x009F, 0x0000, 0x1000, 0x1000, 0xE000, 0xF000 }
id = W(NC+0x19c);  // first byte (MID) = bits 7:0, second (DID) = bits 15:8 (verified: 0x11c8)

/* set_feature(0xB0, 0x09) — ROM 0x300c */
W(NC+4)=2; W(NC+0xf8)|=2; run{ 0x001F, 0x00B0, 0x0009, 0xE000, 0xF000 }

/* read first 512 B of page `row` — ROM 0x3662 */
W(NC+8) = (512-1) | (3<<12); W(NC+0xf8) = 0x3a; set_feature(0xB0, 0x09);
W(NC+0x200)=0; W(NC+0x204)=buf; W(NC+0x208..0x214)=0xffffffff;                   // main DMA only
emit{ 0x0013, row>>16 & 0xff, row>>8 & 0xff, row & 0xff, 0xE000,                  // PAGE READ
      0x000F, 0x00C0, 0x1000, 0xE001,                                              // wait !OIP
      0x006B, 0x0000, 0x0000, 0x6000, 0x3200, 0xE000, 0xF000 }                     // READ x4, col 0
W(NC+4)=0x50; W(NC+0)=1; wait_done(50);
```

Before this read, the ROM's `probe` also calls `0x29d8(0)` and `0x37e0(0x2884)`, which switch on the
data randomizer (`NC+0x38=3`, seed table address in `NC+0x21c`). The full-page path (`0x319a`) adds
sector count (`NC+4` bits 24+), spare DMA (`NC+0x208/0x20c`), and ECC status in `NC+0x40..`. The Nokia
FDL2 builds the same program with a variable column and a second `0x6B…0x5200` spare read.

### Boot image layout (from `probe`/`load`)

- The SPL is a `DHTB` v1 image at one of the candidate pages above (normally page 0, with a backup).
- The 512 B header carries the NAND geometry (`0x2aa6`): `hdr+0x14c` sector size, `+0x150` address
  cycles, `+0x154` bus width, `+0x158..0x170` ECC/page params, `+0x168` sectors per page,
  `+0x1e0`/`+0x1e4` page/block shift, `+0x1e8` 20 B of block list. Header bytes `0x174..0x1e0` are
  separately BCH-protected (`0x2b00`).
- `load` reads up to 32 KiB into `0x6200` and jumps to `0x6400` after verification.

## Can we call the ROM directly?

Yes, from Thumb with `blx (addr|1)` and standard AAPCS:

| Function | Args | Returns |
|---|---|---|
| `0xffff2eb4` `nand_init` | `r0 = mode` (3 = SPI) | — |
| `0xffff305a` `nand_reset` | `r0 = mode` | 0 ok, 2 timeout |
| `0xffff3662` `read_header_sector` | `r0 = ctx`, `r1 = row` | 0 ok, 2 timeout |

`ctx` needs only `+0x00` buf (u32), `+0x12` sector size (u16, 0x200), `+0x30` mode (u16, 3). The
parallel path also uses `+0x08`/`+0x09`. Side effects in RAM: the microcode index halfword at **`0x202a`**.
The randomizer helpers also use **`0x2884..0x2994`**. Our FDL1's `.bss` area is `0x40..0x6000`, so it can
overlap these. Save and restore them around ROM calls, or call from FDL2 (runs in DRAM).

The Nokia FDL2 does **not** call into the ROM. It carries its own copy of the driver.

## Nokia FDL2 cross-check

- Same controller and register values (above). The Nokia FDL2 sets clock `0x21500060=3`; the ROM uses `8|0x300`.
- `NANDCTL_ReadID` → 2 bytes, looked up in a table of 0x38 B entries keyed by (MID, DID) (`FUN_80100418`).
  The table holds page/spare/sector/block sizes. Without that table the FDL2 fails with
  "not fand NandFlash ID" (= error `0x84` seen with donor FDL2s).
- The table contents are not in the repo: the decompile shows only `DAT_` pointers and the binary isn't
  included. **So no chip list is available.** If needed, geometry can come from our own `DHTB` header or
  from the chip's ONFI-like parameter page (SPI NAND: feature/`0x13` page `0x01` with OTP mode).
- boot0 (Nokia SPL) uses the same ID → table → read flow and loads boot1 from block 2 on.

## Checkpoint B plan

0. **Read the strap (1 replug, no risk).** Custom FDL1 as before, then
   `read_mem 0x402e0000 0x100` (look at `+0x2c` bits 1:0; `2` = SPI NAND). Also dump `0x21a00000 0x400`
   (controller state is untouched in download mode, which is expected).
1. **Add a NAND window to `t117_fdl` FDL1**, reachable through unmodified `spd_dump read_mem`:
   - `read_mem 0xB0000000 0x10` → run init + reset + READ ID, return `{status, id, strap, int-status}`.
   - `read_mem 0xC0000000+page*0x1000 len` → SPI read of `page`, column 0, `len ≤ 0x840` (start with 512,
     using exactly the ROM's 0x3662 config: randomizer off first, then on).
   Port the register sequence above into C (~150 lines). Fallback: call the ROM functions, saving
   `0x202a` / `0x2884`.
2. **Success check:** a non-`00`/`FF` ID (SPI NAND makers: `C8` GigaDevice, `EF` Winbond, `2C` Micron,
   `0B` XTX, `A1`/`C2`…), and `DHTB\1\0\0\0` at page 0 (or 0x40 / …).
3. Then read the DHTB header (geometry at `+0x14c`) and dump forward to find the partition data with
   `pinmap`/`keymap`.

Expect about 5–15 replugs; a wrong value hangs the controller but not the phone (re-plug recovers).
If the strap says parallel NAND (`0`/`3`), steps 1–2 change to the parallel microcode; that path's READ
ID instruction (`0x90` + IDST) is not in the ROM and would need more work.

## Side note: board markings (user, 2026-12-07)

Flex cables on the opened phone: `-KEY-V0.1` (keypad), `FF606-` / `CF8-LS0…`. The Nokia 2660 firmware's
NV image is named `FF618V01_…`. Similar `FF6xx` codes hint (not proof) at the same ODM/platform family.

## Checkpoint B results

**Step 1 (2026-12-07, 1 replug, `patches/t117_fdl-spinand-read.patch`):** works on the first try.
- Strap `0x402e002c = 0x1e` → bits 1:0 = 2 → **SPI NAND**.
- Reset and READ ID done without timeouts. ID register `0x000011c8` → **MID `0xC8`, DID `0x11`**:
  ESMT **F50D1G41LB** (1 Gbit / 128 MiB, 1.8 V, 2048+64 B pages, 64 pages/block, 1024 blocks).
  The maker ID `0xC8` is shared with GigaDevice; we identified the part from the device ID.
- Features: `A0 = 0x7c` (block-protect bits set; doesn't matter for reads), `B0 = 0x10` (on-die ECC on,
  chip default), `C0 = 0` (ready).
- Pages `0` and `0x40` (512 B, ROM sequence, randomizer off, `B0 = 0x09`) both start with
  `DHTB`, version 1, payload size `0x7660` (30304 B). That's the SPL and its backup copy. No scrambling.

**Step 2 (1 replug):** the 0x840 B read gave only 64 B per page: the sector-size field `NC+8[10:0]` is 11 bits.
The fix reads the main area (0x800, col 0) and the spare (0x40, col 0x800) as two reads.

**Step 3 (1 replug, 57 min): full dump** `dumps/nand_full_raw.bin` (65536 × 0x840, main+spare, on-die ECC off
as in the ROM), split into `nand_main.bin` (128 MiB, sha256 `fcde8afa…d145`) / `nand_spare.bin`.
Verified: pages 0/0x40 match step 1, a separate 2-block sample matches, and no page is short.
The main read never raises the done bit (`+0x10` bit24) with len 0x800, so every page waits out the 50 ms
timeout. That's why it ran at 40 KB/s; the data is complete anyway. To fix later: sector count in `NC+4[31:24]`,
the Nokia way.

Layout (DHTB images, 128 KiB blocks): blk 0/1 SPL (0x7660), blk 2 boot1 (0x2ab20, has `lcd_if_spi.c`,
GC9305 driver), blk 4–11 + 13–20 two NV copies, blk 12 phasecheck/SN, **blk 205 kernel** (0xbe2c40,
uncompressed MOCOR), **blk 317 user** (0xacf270). 41795 pages erased.

`fphelper_t117 kernel.bin unpack` (spreadtrum_flash) → **`pinmap.bin`, `keymap.bin`** (in `dumps/fw/`):
LCD configs for ids `0x009305/0x009306/0x009307`, "SPI1 display", boot key `*`.
fpdoom's T117 table already has `0x009305` (Nokia 225 4G, SPI, `--spi_mode 1`).
