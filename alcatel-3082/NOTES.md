# Alcatel 3082X 4G — hardware notes

Goal: run custom code on a Unisoc feature phone (no Android; stock OS is Unisoc's own RTOS).
Route: boot-ROM download mode → unsigned loader in RAM (ilyakurdyukov/spreadtrum_flash, later fpdoom).

## Device facts

| | |
|---|---|
| Model | Alcatel **3082X** 4G (label under battery; X = EU/UK variant) |
| SoC | Unisoc **UMS9117 (T117)**, CHIP ID `0x98180001` (reported by custom FDL1) |
| USB, normal | `1782:4d01` "Spreadtrum / Alcatel 3082 4G", mass storage only, 18 MB user area |
| USB, boot-ROM | `1782:4d00`, no strings. Also appears ~2–10 s on every power-up — that one does **not** answer |

## Boot-ROM access (verified 2026-12-07)

- **Both volume keys held while plugging in: not the boot key.** `4d00` appears but the BROM never answers
  `check baud` (`ver expected`, see upstream issues #2/#36/#40).
- **Boot key: `*` (star).** Battery out/in, hold `*`, plug USB → BROM answers. (Same key as the Maxwest NEO 4G in upstream #40.)
- Boot-ROM replies `SPRD3\0` → **secure boot off**; unsigned `t117_fdl1.bin` (release 1.20260403,
  sha256 `062d5e1a…7414`) loads at `0x6200` and runs.
- Read-only command that worked:
  `spd_dump --wait 300 fdl t117_fdl1.bin 0x6200 read_mem 0xffff0000 0x8000 brom.bin`
  → 32 KiB boot-ROM, sha256 `1c633df8…2e7c`, kept in `dumps/` (gitignored).

## Next

1. Full flash backup (needs an FDL2; original or `t117_fdl` FDL2 — custom one can't read NAND yet).
2. Boot fpdoom / a hello-world from RAM.

## FDL2 / firmware hunt (2026-12-07)

- No 3082X/3082T `.pac` found publicly. firmwarefile.com (lists 3088X/3088T "SPD") blocks automated fetches.
- Community T117 repos (Nokia-2660-RE, nokia-3210-mod, Nokia-2660-Emulator, Nokia-225-RE) carry FDL1 only, no FDL2.
- Donor FDL2s are hit-or-miss: they must know the NAND chip (error `0x84` otherwise, upstream #32).
- FDL2 is on the critical path for fpdoom too: it needs `pinmap`/`keymap` from the stock kernel.
- Upstream issue drafted: `upstream-issue-draft.md`.

## fpdoom from RAM with donor maps (2026-12-07)

Prebuilt fpdoom release 1.20251101 (`usb_t117/retris.bin`), loaded as
`spd_dump fdl t117_fdl1.bin 0x6200 fdl retris.bin 0x801M`, then `libc_server -- <args> retris`
with donor `pinmap.bin`/`keymap.bin` (fpdoom release `t117_maps.7z`) in the working dir.

- **Our code runs**: runtime starts, maps load, 64 MB heap. Every attempt needs battery pull + `*` + replug.
- Donor pinmaps split at the LCD pin regs `0x402a00b8..c8`: SPI boards `0` (Nokias, Philips, CAT),
  parallel-LCM boards `0x10` (iPro K6, i-TOP P100, Inoi 140/240/244/284, BQ 1800L).
- SPI-type donor (Nokia TA-1618): SPI1 id `0x00ff00`, SPI0 id `0`, LCM cs0 id `0` → no panel there.
- LCM-type donor (i-TOP P100, Inoi 284): bus alive, `cmd 0x04` id = `0x444444` (not a real id).
- **Forced `--lcd 0x009307` / `0x009306` with i-TOP P100 maps → backlight on, solid white screen**,
  app keeps running. Panel isn't accepting the init/pixels.
- Best guess: GalaxyCore GC9305 like older Alcatels (fpdoom's SC6531 table has `cmd9305_alcatel`,
  id read via `0xd3` = `0x10009305`, slow timings 25,250,255,50,60,60). Not in the T117 table → needs a build.
- Custom retris build (fpdoom HEAD + `patches/fpdoom-t117-gc9305-probe.patch`: GC9305 Alcatel entry in the
  T117 table, ID read via both `0x04` and `0xd3`), cross-built with `arm-linux-gnueabi-gcc` 15,
  `make T117=1 TOOLCHAIN=/usr/bin/arm-linux-gnueabi`.
  With i-TOP P100 maps: `cmd04 = 0x44444444`, `cmdd3 = 0xc1c1c1c1`, so every byte is the same and it changes
  with the command sent. **The panel never drives the bus**: we read back bus residue. It's likely not
  selected / not reset / not powered on this board → donor maps don't match our LCD chip-select/reset/power pins.
  Forced GC9305 run didn't load (handshake `timeout reached`, flaky connect; happens ~1 in 4 attempts).
- Conclusion: donor guessing has hit its limit. Next real step is this phone's own pinmap
  (flash reader, route 2), or opening the phone to read the display chip/FPC markings.
- Chip-select sweep (i-TOP P100 maps, custom build): `--lcd_cs 1` and `--lcd_cs 2` hang the phone at the
  first LCD bus access (USB drops right after `clk_rate`, before any ID is logged). `--lcd_cs 3` didn't
  connect (`ver expected`). So CS0 is the only usable LCM chip-select, and the panel doesn't answer on it.
  **Route 1 (donor maps) is exhausted**; the missing piece is board-specific (LCD reset/power GPIO or pin mux)
  → needs this phone's own pinmap (route 2).

## Next: route 2 (own flash reader)

Plan for checkpoint A (desk-only, boot-ROM analysis): `doc/route2-checkpoint-A.md`.

### Checkpoint A result (2026-12-07): GO

Boot-ROM analysed (`doc/brom-notes.md`): NAND controller at `0x21a00000`, does SPI or parallel NAND
by boot strap `0x402e002c[1:0]`. ROM SPI-NAND init/read sequence written down; the Nokia FDL2 uses the
same controller with identical values and adds READ ID (`0x9F`). Next: checkpoint B, read the strap,
then add ID + page read to `t117_fdl`.
Board flex markings: `-KEY-V0.1`, `FF606-` / `CF8-LS0…` (Nokia 2660 NV is `FF618V01_…`, maybe same ODM family).

### Route 2 result (2026-12-07): full NAND dump, own pinmap/keymap

Own SPI-NAND reader in `t117_fdl` (`patches/t117_fdl-spinand-read.patch`): 128 MiB dump in 3 replugs
(ESMT F50D1G41LB). `fphelper_t117` extracts this phone's `pinmap.bin`/`keymap.bin` from the kernel;
the display is a **GC9305 on SPI1** (not parallel LCM, which is why the donor maps failed). Details: `doc/brom-notes.md`.
Runner: `work/fpdoom-run/go.sh [app] [args]` (gitignored; prebuilt fpdoom 1.20251101 + own maps).

### Display works (2026-12-07)

**retris shows on screen** with this phone's own maps (from the NAND dump) and prebuilt fpdoom 1.20251101:
`libc_server -- --bright 50 --spi_mode 1 --lcd 0x009305 --bl_extra rgbw=0x16 retris`
(same options as the Nokia 225 4G entry). The ID read over SPI gives `0x00ff00` (DA=00 DB=FF DC=00), so
the panel must be forced with `--lcd 0x009305`. Runner: `work/fpdoom-run/go.sh [app]` (these options built in).

## State 2026-12-07 evening: mathtrain (own app), open problem = white screen

**Goal:** `apps/mathtrain/` — adaptive mental arithmetic trainer (21 levels, staircase to 75%, 20 s limit,
number-key input). Source committed; `apps/mathtrain/build.sh` copies it into `work/fpdoom/mathtrain` and builds.

**What works**
- Prebuilt fpdoom (`prebuilt_fix19.7z`, built from fpdoom `0311a6d` = our source) retris shows on screen with
  `--spi_mode 1 --lcd 0x009305 --bl_extra rgbw=0x16` and own maps.
- mathtrain *runs* (log: `mathtrain: 240x320, 21 levels`, then `6+2 = 8 … TIMEOUT` lines with the GCC build), so
  app logic, keys loop and timer are fine.

**What fails:** everything built *here* gives **white screen + backlight**:
- GCC 15 (`arm-linux-gnueabi`, LTO on): retris_head and mathtrain → white. LTO off → still white.
- The GC9305 init bytes are identical in prebuilt and our binaries → it's the compiled code, not the table.
- clang 21 (`CC="clang --target=arm-linux-gnueabi" LTO=0`): mathtrain_clang started but logged **no exercise lines
  for ~90 s** (should time out after 20 s), then `LIBUSB_ERROR_IO`. Unclear: user says the replug order may
  have been off; what the screen showed is unknown. retris_clang never connected (`ver expected`).

**Next steps (pick up here)**
1. Re-run `tools/fpdoom-sweep.sh` (copy into `work/fpdoom-run/`; binaries `usb_t117/mathtrain_clang.bin`,
   `retris_clang.bin` are there) with a clean replug for each, and note the screen: is the clang build still white?
2. If clang is white too: the toolchain upstream uses is NDK clang/GCC 4.9 or cross GCC 11.4. Options: get an NDK
   (ask the user first, it's a big download), or diff the compiled `lcd_init`/`spi`/`lcdc_init` code of the
   prebuilt retris against ours (both disassemble: prebuilt part2 starts at the beginning of `retris.bin`).
3. Cheap test of whether it's the runtime or the app: run a prebuilt app (e.g. `usb_t117/fptest.bin`, with argument
   `display`) via `tools/fpdoom-go.sh fptest display` → colour bars expected.
4. Once the display works: `apps/mathtrain/build.sh` with the working compiler, run `fpdoom-go.sh mathtrain`,
   then tune (text size, difficulty steps; the log prints one line per exercise).

**Runner layout (`work/`, gitignored, rebuildable):** `work/spreadtrum_flash` (spd_dump, t117_fdl + NAND patch),
`work/fpdoom` (upstream `0311a6d`, clean, plus `mathtrain/`), `work/fpdoom-run/` (`t117_fdl1_rel.bin` = release
FDL1 `062d5e1a…`, `libc_server`, `usb_t117/` prebuilt apps + our builds, `workdir/` = own pinmap/keymap).
Copies of the runner scripts are in `tools/`. If `work/` is lost: re-clone both repos, apply
`patches/t117_fdl-spinand-read.patch`, take prebuilt + libc_server from the fpdoom release, maps from `dumps/fw/`
(fphelper_t117 on `kernel.bin`).

**Replug procedure:** unplug USB → battery out/in → hold `*` → plug in → release after ~3 s. The scripts wait for
the unplug first (a still-running loader answers `ver expected` otherwise).

## SOLVED 2026-12-08: white screen = wrong SPI mode, use `--spi_mode 3`

**Working options:** `libc_server -- --bright 50 --spi_mode 3 --lcd 0x009305 --bl_extra rgbw=0x16 <app>`
(now in `tools/fpdoom-go.sh`). Prebuilt retris **and our own GCC 15 build of mathtrain** both display; mathtrain
played 20 exercises with real key input. The compiler was never the problem.

**Why `--spi_mode 1` failed:** the panel is wired for 4-wire SPI (separate CD line), but mode 1 is 3-wire 9-bit.
The one success yesterday was a fluke. Upstream fpdoom #60 (Nokia 3210 4G) has the same white screen and is unsolved.
`--spi_mode 3` *without* `--lcd` dies at the ID read (`0x00ff00`, "invalid LCD ID"), which is why mode 3 looked dead.
Things that made no difference: `--gpio_init`, warm start from stock, an extra ID read before init, the replug timing.

**How it was found:** `tools/boot1-emu.py` runs the stock `boot1.bin` in Unicorn (pip `unicorn`) and logs all MMIO.
- boot1 is linked at **0x80100200** (the DHTB 0x200 header was stripped from the dump; vector → 0x80100220).
- Its normal path never touches the LCD. The FOTA update screen does: stub `0x80113c06` (FTL load) → 0 and
  `0x80114218` (package found) → 1, then `0x8010abe0` = LCD init, `0x8010826e`/`0x80108278`/`0x80108282` =
  cmd/data/delay. Usage: `boot1-emu.py boot1.bin <max_insns> <log> 80113c06,80114218:1 <mark addrs>`.
- What boot1 does: same 6 PMIC writes as our pinmap (no extra LDO), reset pulse `0x402e160c/260c/160c` (= fpdoom
  `lcm_reset`), SPI1 `0x70b00000`, ID read in mode 4 at clkd 0x5f (~1 MHz), then **init in mode 3 (`ctl7=0x18`),
  clkd 1 (48 MHz)**, CS toggled per byte, CD via `ctl8` bit 15.
- Stock GC9305 init (boot1 = kernel, byte-identical) differs from fpdoom's `cmd9305_nokia`; not needed for now.
  Decoded: fe, ef, 36:48, 3a:05, 35:00, 44:00 10, a4:44 44, a5:42 42, aa:88 88, e8:11 71, e3:01 10, ff:61,
  ac:00, ae:2b, ad:33, af:55, a6:2a 2a, a7:2b 2b, a8:18 18, a9:2a 2a, 2a..2c, f0–f5 gamma, 11, delay 120, 29.

### Lid (flip) sensor: GPIO45 (2026-12-08)

Hall sensor on **GPIO45** (bank 2 = `0x40280100`, bit 13): 1 = open, 0 = closed. It's the one input in the pinmap's
GPIO table. Readable after `APB_CR(0x1000) = 8` (GPIO clock; reading with the clock off hangs) and setting DMSK (+4)
and INEN (+0x28) for the bit. Found by logging every GPIO/EIC bit while working the lid. GPIO121 pulses every ~50 ms
(not the lid). mathtrain freezes its clock while the lid is closed and resumes on the first key after opening.
