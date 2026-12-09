# Huawei Ascend Y330-U01 — hardware notes

Goal: one custom single-purpose app straight on the firmware (same recipe as
`../samsung-galaxy-j2-flashcard-trainer/` and `../taiwan-mobile/`), Android userspace never started.
Roadmap: `doc/roadmap.md`. Raw probe output: `probe/<date>/`.

## Bring-up survey (verified 2026-12-06, adb + fastboot, no root)

App purpose: a wall-mounted **photo-gallery appliance for a makerspace** (rotating gallery; lift it
off the wall, photograph a project, annotate, it joins the rotation). Camera + storage matter more
than usual — see `doc/camera-plan.md`.

**How we write our image:** the stock LK bootloader only offers a reduced fastboot command set (no
image upload via fastboot on this build), so images go on through the SoC's download mode
(BROM/preloader) with the standard MediaTek flashing tools (SP Flash Tool or `mtkclient`) — the same
read/write/restore path proven on the MT6752 device in `../taiwan-mobile/`. Targets: `bootimg`,
`recovery`. The old stack helps us: Android 4.2.2 / kernel 3.4.5 with **no SELinux**, so our PID-1
init runs unconstrained.
- **Download mode, first contact (2026-12-06)** with `/data/x5/mtkclient` (f591dcf, `uv run python mtk.py …`):
  the phone powered off with USB plugged in, no keys → **preloader** `0e8d:2000`, caught every time. Target
  config `0x0`: **SBC, SLA, DAA, mem read/write auth all off**.
  **But the stock (Huawei) preloader rejects mtkclient's bundled DA** (`MTK_AllInOne_DA_mt6590.bin`):
  `DA_IMAGE_SIG_VERIFY_FAIL (0x2001)`. `--crash` / `mtk.py crash` could not crash the preloader into BROM
  either. Holding a volume key while plugging in **still gives the preloader**, not BROM `0e8d:0003`
  (Vol Up, Vol Down and both together all tried, 2026-12-06 → BROM is not reachable by keys on this board). Holding a key at a normal power-on
  instead enters LK fastboot.
  After any mtkclient session the phone **hangs on a dead preloader port** (mtkclient disables the
  watchdog; Power does nothing) → **pull the battery** to reset.
  Options: a MediaTek-signed DA (SP Flash Tool's `MTK_AllInOne_DA.bin`, via `--loader`), or a BROM
  test point on the board.
- Superseded note: confirm the download-mode port enumerates (`0e8d:xxxx`, phone off + hold a volume key
  while plugging in) and that the flashing tool talks to it. First step before any write.

## Device facts

| | |
|---|---|
| Model | **HUAWEI Y330-U01** (Ascend Y330), codename `hwY330-U01`, product `HUAWEI72_WE_JB3`, build `Y330-U01 V100R001C00B133` |
| SoC | MediaTek **MT6572** (`ro.hardware=mt6572`, chip_ver S01), ARMv7 `armeabi-v7a` (+`armeabi`). MTK `ALPS.JB3.MP.V1.37` |
| Kernel | `3.4.5 #1 SMP PREEMPT Thu Aug 14 2014`, gcc 4.6. No `/proc/config.gz` |
| Android | **4.2.2** (API 17), `user` build, `release-keys`. **No SELinux** (predates it: no `getenforce`, no enforce node) |
| Security | `ro.secure=1`, `ro.debuggable=0`. adb shell = uid 2000 (shell), no `su` anywhere. `kptr_restrict=2`, `dmesg_restrict=1` |
| Display | `/dev/graphics/fb0` **mtkfb**, **480×800**, 32 bpp, stride 1920, virtual 480×2400 (3 buffers) |
| Backlight | `/sys/class/leds/lcd-backlight/brightness` 0–255 |
| Touch | **mtk-tpd** (event3), coords in px 0–480 / 0–800, **MT protocol A** (`ABS_MT_TRACKING_ID` max 0, no SLOT) — like the X5. Also BTN_TOUCH + capacitive MENU/BACK/HOMEPAGE. `mtk-tpd-kpd` (event4) = the cap keys |
| Keys | **mtk-kpd** (event0): HOME, VOLUMEDOWN, VOLUMEUP, **POWER**, MENU, BACK, CAMERA, SEND, + dpad. `ACCDET` (event1) = headset media keys |
| USB gadget | normal `12d1:1038` (mass_storage,adb); fastboot reports product `mt6572v1_phone` |
| adb | authorized for this PC. Toolbox is minimal (no `getenforce`/`wm`/`basename`/`which`) → push busybox for a real survey |

## Camera (Stage 0, 2026-12-06): details in `doc/camera-plan.md`

- Main camera = **Samsung S5K5CAGX** 3 MP YUV (2040×1530 full, 1020×765 preview, MIPI, MCLK 26 MHz,
  fixed focus). Stock app saves 2048×1536 JPEGs to `/sdcard/DCIM/Camera`.
- Camera nodes need `system:camera` (kd_camera_hw 0660) or root (ion, M4U_device) → nothing camera-side
  runs from adb shell. Test code needs our own boot image.
- `/proc/driver/camsensor` (world-readable) returns uninitialised kernel memory: harmless, just noise.
- Sensor init tables are in the kernel driver, so no userspace tables are needed.

## Partitions (`/proc/dumchar_info`, legacy MTK dumchar — all mapped to `mmcblk0` by offset, type 2/EMMC)

No GPT `by-name`. Sizes from fastboot `getvar all`.

| name | size | notes |
|---|---|---|
| preloader | 20 MB | eMMC boot area (`/dev/misc-sd`). **Never write** except via BROM |
| mbr / ebr1 / ebr2 | 512 KB ea | partition table |
| pro_info | 3 MB | **never write** (factory info) |
| nvram | 5 MB | **never write** (IMEI, calibration). Back up first |
| protect_f / protect_s | 10 MB ea | **never write** (modem NV) |
| seccfg | 128 KB | lock state |
| uboot | 384 KB | bootloader / LK (fastboot lives here). **Never write** unless BROM recovery proven |
| **bootimg** | 8 MB | our target |
| **recovery** | 16 MB | fallback slot |
| sec_ro | 6 MB | |
| misc | 512 KB | BCB (boot-mode messages) |
| uart_log | 6 MB | |
| logo | 3 MB | boot logo — could become our splash |
| expdb | 10 MB | crash dumps |
| android | 1 GB | system (`mmcblk0p5`) — unused once we boot our init |
| cust | 192 MB | `mmcblk0p6` |
| cache | 126 MB | `mmcblk0p7` |
| usrdata | ~2.3 GB | `mmcblk0p8`, ext4 — could hold our app's data |
| bmtpool | 21 MB | bad-block management. **Never write** |

## Bootloader / fastboot (2026-12-06)

- `adb reboot bootloader` → MTK LK fastboot, screen "**FASTBOOT&RESCUE MODE**". `fastboot devices` works
  (`mt6572v1_phone`), `getvar all` OK (`version 0.5`, `kernel lk`, `product HUAWEI72_WE_JB3`).
- **Locked, and no way out over USB:** `getvar` has no `unlocked`/`secure`/`max-download-size`.
  `fastboot oem unlock` **hangs with no response** (LK doesn't implement it). `fastboot continue` →
  **`FAILED (remote: 'not support on security')`**. `fastboot reboot` did not leave fastboot either.
  → to exit the bootloader, **power-cycle physically** (hold Power ~10 s, or pull the battery) then boot
  normally. (2026-12-06: `fastboot reboot`/`continue` both failed; battery pull → clean boot to Android.)
- Expect `fastboot flash`/`boot` to be refused too (not tested, to avoid thrashing). ⇒ don't rely on
  fastboot; use the BROM path.

SP Flash Tool v5.1648 on Linux caught the preloader on `/dev/ttyACM0`
with its own `MTK_AllInOne_DA.bin` (2026-12-06). The device returned
`0x2001` during SEND_DA, before the boot or recovery readback began.
The console exited with code 0 despite the error in the GLB log. Neither
backup file was created. Reconnecting with this same agent repeats the
configuration that failed.

## Stock boot image identification (2026-12-06)

The live handset reports `hw/eu` in `/data/custom.bin`, customization `C432D001`,
and kernel build `Thu Aug 14 21:28:23 CST 2014`. ADB shell gets EACCES when
reading both `/dev/bootimg` and `/dev/block/mmcblk0`.

The [AndroidFileHost B133 archive](https://androidfilehost.com/?fid=11410963190603900808)
matches the mirror's published MD5 `c6bf9d7a8866de14a2b583098248e086`.
Its `boot-sign.img` contains an Android boot header at byte 16448, MTK KERNEL and
ROOTFS wrappers, and a kernel built `Sat Sep 20 14:45:21 CST 2014`. It is a
format reference. The August kernel was backed up by handset readback on 2026-12-08 (see "Windows bare-metal
readback attempt" below).

Windows v3.1324 readback in VirtualBox: the MediaTek VCOM driver bound to COM3
and the tool detected the Y330. The console log in `C:\Y330\readback.log`
reports `S_BROM_CMD_STARTCMD_FAIL (2005)` during the initial USB handshake.
No agent transfer or partition read followed. Both expected output files were
absent on inspection of the powered-off VM disk.

Native Linux address-based SP Flash Tool readback (v5.1648, Secboot agent):
an ADB reboot exposed the preloader, the tool opened ttyACM0 and sent 100%
of the agent, then returned S_FT_DA_NO_RESPONSE (4001) before either read.
The Windows tool's detailed trace instead shows COM3 opening at 115200,
followed by Windows error 31 on its initial write. These failures occurred
at different stages.

## Readback diagnosis (2026-12-06 evening, traced with usbmon)

- **VirtualBox guest cannot do it.** The preloader stays about 2.6 s without a handshake. The VBox capture and reset
  use about 2.2 s, and the guest opens COM 140 ms before the preloader leaves. No byte reaches the phone (error 31 / 2005).
- **Linux host interference:** ModemManager probes the MTK ACM port (it advertises AT commands). It is now ignored via
  `/etc/udev/rules.d/53-mtk-no-modemmanager.rules`. VBoxSVC or fwupd reset the phone during SEND_DA once. Stop both
  before runs.
- **The Huawei Secboot DA runs** (signed DA1 at 0x02007000 accepted, sync `c0`). It uses an **older post-sync handshake**:
  `04 02 88` (DA v4.2, BBCHIP 0x88 = MT6572) immediately. SP Flash Tool v5.1648 and mtkclient expect a
  flash-info block first. v5 then stalls with 4001.
- With that handled (`probe/mtk_oldda.py`), the DA accepts the legacy stage-2 config (`00000000`) and ACKs the
  stage-2 header. It then stays silent after the first 4 KiB block of stage 2. That per-block protocol is the open item.
- Details, traces and paths are in `doc/roadmap.md` → Resume here.

## Windows bare-metal readback attempt (2026-12-08 evening)

Logs from all runs, traces and config edits are in `/shared/y330/result/`. No partition was read, and nothing was written.

- **Port matters:** on port 7 of hub 2, the phone fails enumeration (`VID_0000&PID_0002`, Code 43). Port 10 enumerates
  `0E8D:2000` "MT65xx Preloader". The preloader stays about 7 s there.
- **No inbox driver:** the device reports `Class_0A` compat IDs, so inbox `usbser.inf` does not match it. A manual pick
  in Device Manager does not stick because the device is non-present when picked.
- **Signed driver:** Microsoft Update Catalog update `8aec9af1-27cc-4c97-8ed5-9db7afeb499a`, "MediaTek PreLoader USB VCOM
  (Android)", Win10+. It is MediaTek `cdc-acm.inf` 3.0.1504.0 (`usb2ser.sys`, service `wdm_usb`), Ports class, and lists
  `USB\Vid_0e8d&Pid_2000`. It is WHQL-signed (cab SHA-1 `fdc6bb5a…`). It binds as COM3 but **never loads**:
  **Memory Integrity (HVCI) blocks `usb2ser.sys`** (CodeIntegrity 3111, "not compatible with hypervisor enforcement";
  Kernel-PnP 219, `0xC000026C`). COM3 exists only as a name, so `CreateFile` returns error 2.
- **SP Flash Tool 3.1324 port search:** `port-guid-interface` (`a5dcbf10`) never matches. Windows registers only the
  COMPORT interface for the preloader. `port-guid-class` matches immediately. `<com-port>3</com-port>` opens COM3 once
  at startup, without waiting. `C:\Y330\wait-and-run.ps1` starts the tool when COM3 appears in SERIALCOMM; it needs
  the driver to load.
- **With Memory Integrity off (run 6, 22:00):** the tool synced, sent the DA, and read both ranges ("Readback succeeded")
  in about 20 s. The old DA works on bare-metal Windows.
- **The `dumchar_info` starts are 20 MiB (the `preloader` entry) short of physical addresses.** `ANDROID!` is at physical
  **0x03180000** (= 0x01d80000 + 0x01400000). Header: kernel 4151816 B @0x10008000, ramdisk 708093 B @0x11000000, page
  2048, so `bootimg` is physical 0x03180000 and `recovery` is physical 0x03980000. The run-6 dumps of the wrong ranges are
  kept as `result/run6-0x01d80000.bin` and `run6-0x02580000.bin`. The latter holds the first 4 MiB of `bootimg` at +12 MiB.
- **Backups taken (run 7, 22:03):** `/shared/y330/result/`. Two reads agree: the first 4 MiB of `bootimg` are
  byte-identical in runs 6 and 7. Checksums are in `SHA256SUMS`.
  - `bootimg-0x03180000.bin` (8 MiB, sha256 `1a60576a…`): `ANDROID!`, MTK `KERNEL` header, **Linux 3.4.5
    (z00182893@ubuntu) #1 SMP PREEMPT Thu Aug 14 21:28:23 CST 2014** (the August kernel). Ramdisk 708093 B, MTK
    `ROOTFS` header + gzip newc cpio (`init.rc`, `default.prop`, `sbin/adbd`).
  - `recovery-0x03980000.bin` (16 MiB, sha256 `2f7e79ef…`): the same kernel (identical size and version). Ramdisk
    1630068 B, MTK `RECOVERY` header (`sbin/recovery`, `recovery.fstab`, `res/images`).
- Working Windows recipe: Memory Integrity off; MediaTek VCOM 3.0.1504.0 from the Microsoft Update Catalog;
  `usb_setting.xml` `PRELOADER_VCOM` → `port-guid-class`; `read.xml` `<com-port>3</com-port>`; start the tool with
  `wait-and-run.ps1` once COM3 appears; phone on port 10. Turn Memory Integrity back on afterwards.
- **All MTK physical addresses from `dumchar_info` need +0x01400000** (for example, writes later).
- **Run 8 (USBPcap on USBPcap2):** both images are byte-identical to run 7. Capture: `/shared/y330/result/run8.pcap`
  (read with `tshark --disable-protocol usbcom`). Timeline: `probe/20261208/win-run8/timeline.txt`. What the paired
  v3.1324 host sends after the preloader handshake and SEND_DA/JUMP_DA:
  - DA1 → `c0`, `04 02 88`.
  - **Stage-2 config: 15 B as 8 separate writes `ff` `01` `0008` `00` `7007ffff` `00000000` `02` `00`**.
    The DA answers `00000000`. Linux sent 18 B (`… 7007ffff 01 00000000 01 01 02 00`), and mtkclient sent 16 B.
    **Windows has no bmtflag byte and no `01 01` pair. The 3 extra bytes on Linux are the prime suspect for the
    stage-2 stall.**
  - About 1 s pause, then the header as 3×4 B writes `80000000` `00021740` `00001000`. DA `5a`.
  - Stage 2: 33×4096 B + 1×1856 B, **each one write, each ACKed `5a`**. After the last, the DA sends `5a` twice and the
    host answers `5a`. DA2 then sends `00000bc3`… (EMMC info, CID `ec…`).
  - Readback: host `f0` (DA `00000bfa`), `60` (DA `5a`), `00` (DA `5a`), then `d6`, `02`. Address and length are written as
    8 B BE each. DA `5a`. Packet length is `00000400`. Then per block **1024 B data + 2 B BE sum16** (arrives as 1025 + 1 B).
    The host ACKs `5a`. Address 0x03180000/len 0x800000 ran from t=15.78 s; recovery used the same command again from 21.4 s.

## Own host reaches DA2 (2026-12-09, `probe/stage2_probe.py`)

`probe/stage2_probe.py` replays the v3.1324 host side from run 8 up to DA2's storage report, then stops. It sends no
storage command. Runs used pyserial on bare-metal Windows (VCOM driver, Memory Integrity off), with the phone off and
plugged into port 10. Logs: `probe/20261209/win15/`.

- **Run 1 (14:15):** the 15 B config (8 writes) got `00000000`. The DA then gave no `5a` to the 3×4 B stage-2 header,
  and Windows lost the device about 15 s later (error 31). That version changed the pyserial timeout before each
  read. On Windows each change calls `SetCommState`, which can put CDC control requests on the bus mid-protocol.
- **Run 2 (14:16), timeouts set once at open:** header `5a`, **all 34 stage-2 packets (33×4096 + 1856) ACKed**, final
  `5a`, host `5a`. DA2 then sent its 194 B report (`00000bc3`…, eMMC CID `ec…`, ending `00000c06 00000409 c1`),
  the same report as in run 8. **This is the first time our own code has had DA2 running.**
- Two changes from the Linux stall happened at once: the 15 B config (no bmtflag, no `01 01`) and no
  port reconfiguration between reads. Run 1 failed with the correct config, so the reconfiguration alone
  can break the session. Run 2 shows that the config together with no reconfiguration works. A
  control run with `Y330_CFG=linux` (the 18 B config, otherwise the same as run 2) would show whether
  the config bytes matter on their own.
- Next for readback with our own host: after the `c1`, send v3.1324's readback sequence as captured in run 8 (`f0`,
  `60`, `00`, `d6 02`, address and length as 8 B BE, packet `00000400`, blocks of 1024 B + BE sum16, host ACK `5a`).
  Check it against the run-7 `bootimg` SHA-256.

## Next steps

1. Located the service tool named in the [Y330-U01 USB update guide](https://www.scribd.com/document/362002226/HUAWEI-Y330-U01-V100R001C00B129CUSTKENC18D001-Update-Guide-2-2-G-doc):
   `SP_Flash_Tool_exe_v3.1324.0.177_Secboot.rar`. The guide describes the B129 Kenya
   package, product code `05012KVP`. Its firmware is a different regional build from this handset.
   The [archived Huawei ZIP](https://web.archive.org/web/20180206205800id_/http://download-c.huawei.com/download/downloadCenter?downloadId=42048&version=78411&siteCode=ke)
   lists SD/USB firmware, two USB driver archives and the guide. The named Secboot archive
   has no entry in its ZIP directory. A [generic 3.1324 distribution](https://spflashtools.com/windows/sp-flash-tool-v3-1324/)
   includes MT6572 agents and a saved configuration for a Spice Mi-520. Its Huawei signing provenance
   is unverified. It has not been used on the handset.
   Tested the [Secboot archive](https://www.mediafire.com/download/aa577aliv2h7mgt/SP_Flash_Tool_exe_v3.1324.0.177_Secboot.rar)
   on the handset. Its MTK_AllInOne_DA.bin (SHA-256
   `440e54ba23ad397b434533b1bb86d70b40cbfd32cdf30af17208e4c94cd4e944`)
   uploaded and returned the first sync byte `c0` after the jump. Linux SP Flash Tool
   v5.1648 timed out on SPECIAL_CMD_SETUP_ENVIRONMENT. Neither partition was read.
2. Use the paired v3.1324 host for readback of `bootimg` and `recovery`. Inspect the
   logs and the output files. Confirm the kernel build against the handset and retain the backups.
3. Build the first-boot ramdisk with `python3 bringup/build-ramdisk.py OUTPUT.gz` from this
   directory. Use the handset boot image to check its container format before repacking.
