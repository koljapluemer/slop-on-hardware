# iPad 1 (A1337) — research only

iPad 1 Wi-Fi + 3G, `iPad1,1`, Apple A4 (S5L8930), 256 MB RAM, last iOS 5.1.1. Not plugged in yet.

## Findings (2026-12-04)

- **Boot ROM is exploitable for good** (limera1n/SHAtter), so own code *can* be booted; the device
  can always be recovered from DFU.
- **No usable Linux for the A4.** The 2010–2012 iDroid/openiBoot work only ever reached "partially
  supported" for iPad 1 / iPhone 4 (RAM-only boots, no per-driver status, NAND writes warned against;
  kernel repo last touched 2016, "EXPERIMENTAL AND MOST LIKELY BROKEN").
- **New 2026 A4 work is on the iPhone 4, not the iPad:** `kpoxo6op/iphone4-linux` reports Linux
  6.17-rc1 booted into RAM on an iPhone3,1 (an `s5l8930` device tree exists in `archeYR/linux`), very
  early and partly contradictory. `SebE585/trognon` lists the iPhone 4 as "not tried". The iPad 1 would
  need its own device tree plus display/touch/Wi-Fi drivers.
- Project Cascadia (which runs the iPad 2) covers A5 and later only.

## Options

1. **Jailbroken iOS 5.1.1 + a native full-screen app** (redsn0w/limera1n jailbreak via
   [Legacy iOS Kit](https://github.com/LukeZGD/Legacy-iOS-Kit), app built with Theos on Linux,
   started from launchd or replacing SpringBoard). Realistic.
2. **Linux**: original kernel work on top of the iPhone 4 port. Only if that port matures.
