Title: Alcatel 3082X 4G (UMS9117): boot key `*`, custom FDL1 works — looking for a compatible FDL2

Hi, thanks for spreadtrum_flash and fpdoom.

**Device:** Alcatel 3082X 4G (EU variant of the 3082; 3082T also exists), 240x320, 64 MB RAM / 128 MB flash.

**What works:**
- Boot key is `*` (battery out/in, hold `*`, plug USB). Holding both volume keys only gives the short-lived `4d00` that doesn't answer (`ver expected`).
- BROM replies `SPRD3\0`, so no secure boot.
- `spd_dump fdl t117_fdl1.bin 0x6200 read_mem 0xffff0000 0x8000 brom.bin` (release 1.20260403) works. The FDL1 reports `CHIP ID = 0x98180001`.

**What's missing:** I can't find a firmware `.pac` for the 3082X/3082T anywhere, so I have no FDL1/FDL2 to read the NAND (for a backup and to extract `pinmap`/`keymap` for fpdoom).

Do you know a UMS9117 FDL2 likely to support the NAND in this phone? Or is there a way to read the NAND chip ID with the custom FDL so I can pick a donor? I'm happy to test anything you suggest and report back. The phone is a spare, so some risk is fine.
