# Roadmap

State (2026-12-09): stock `bootimg` and `recovery` backed up. Modified boot images produced
a roughly 30-second logo loop. The stock boot image was restored and a normal boot was
confirmed. The custom PID 1 has yet to boot.
App: wall-mounted **makerspace photo-gallery appliance** — camera bring-up is the main work, planned in
`camera-plan.md`. Target stack, bottom-up: download mode → preloader → LK (stock, untouched) →
**stock 3.4 kernel** → **our PID 1 (= the app)**. No Android userspace, `android` (system) partition
unused. No SELinux to work around. Images written via MediaTek download mode (LK fastboot is reduced:
no `oem unlock`, `continue` refused — exit the bootloader by power-cycling).

## Resume here — live serial capture

The goal is to boot the Y330 as a makerspace photo gallery with the stock kernel and our
own PID 1. Stock Android served as the control for the boot test. The Linux download agent
can read and write the boot partition. The latest session read the full 6 MiB `uart_log`
partition and found all zeros. That session made no flash writes. If the handset is still
in download mode, unplug USB and reseat the battery.

1. Get clear photos of both sides of the board and identify the physical UART test pads.
   The [FCC schematic](https://fccid.io/m/8c9af8f30d228e3653f42675f9af80a11817a8dd0bc5bbe5beb2cc17d77b4d33.pdf#page=1)
   labels TP1 as UART1 transmit and TP6/TP7 as ground. Confirm the pad locations and
   signal voltage before connecting a logic analyzer or a compatible USB-to-TTL adapter.
2. Capture a known-good boot with a receive-only connection. Start with `921600 baud,
   8N1` for `ttyMT1`, as specified in the kernel command line in LK. Verify that the
   capture shows readable early boot output before testing the custom image.
3. Use a failed boot capture to determine whether LK reports an image verification
   failure, the kernel starts and resets, or the trace ends before either is observable.
   The empty flash log and the logo loop leave the cause unresolved.

The known-good restore file is
`/data/y330/backup/20261208-windows/bootimg-0x03180000.bin`.
The current diagnostic build is `/tmp/y330-pid1-witness.img` with SHA-256
`f128ae06a393971edd30c8a7109e54acdb2688110d288a7873e8c166393e4b99`.
It was verified offline against the stock kernel and Android boot ID. Its ramdisk
contains executable `/init` and static ARM BusyBox. This build has yet to be flashed
or booted. If `/tmp` has been cleared, build the ramdisk with
`python3 bringup/build-ramdisk.py OUTPUT.gz`, then use `unpack` and the Python
`repack(..., ramdisk_gz=...)` function in
[the sibling boot-image tool](../../taiwan-mobile/scripts/bootimg.py) with the stock readback.
The diagnostic init includes conditional writes to the boot partition's tail for its trace.

## Download agent and readback history — 9 December 2026

**Done:** Windows v3.1324 read `bootimg` and `recovery` twice, byte-identical, and the USB capture (`run8.pcap`,
`../probe/20261208/win-run8/timeline.txt`) shows the whole old-DA flow. Backups: `/shared/y330/result/` and
`/data/y330/backup/20261208-windows/`. Physical address = `dumchar_info` start + 0x01400000.

**Stage-2 stall explained (from the capture, untested):** after `nand_acccon` the DA reads **one 4-byte field, then
extclock and msdc** (Windows: `… 7007ffff 00000000 02 00`, 15 B). The probe flow sent `… 7007ffff 01 00000000 01 01 02 00`
(18 B), so the DA read `01000000`, `00`, `01`, and the leftover `01 02 00` became the first bytes of the stage-2 header:
address 0x01020080, length 0, packet 0x02174200. That fits every result in the table below: header `5a`, one USB packet
taken, then nothing.

**Confirmed 2026-12-09 14:47 (`../probe/20261209/winflow/`, `mtk.out` + `usbmon0.bin`):** with the Windows config the
reply is `00000000`, **all 34 stage-2 packets are ACKed**, the DA sends the extra `5a`, and after the host `5a` DA2 sends its
194 B info block, identical in shape to Windows (`00000bc3 … ec000000 53000145 …` eMMC CID, ends `5a 00000c06 00000409 c1`).
**DA2 runs from Linux.** The Linux stage-2 stall is solved; the run sent no DA2 command.

**Linux readback works (2026-12-09 14:48, `../probe/20261209/read-boot/`):** `Y330_WIN_FLOW=1
Y330_READ=0x3180000:0x800000:FILE` read all of `bootimg` in 6.1 s, every 1 KiB block checksum OK. SHA-256 `1a60576a…`,
**byte-identical to the Windows backup.** Windows is no longer needed. Readback protocol: `f0`→4 B, `60`→`5a`, `00`→`5a`,
`d6 02` + addr 8 B BE + len 8 B BE → `5a`, block size `00000400`, then 1024 B + sum16 BE per block, host `5a` each.

**Write command captured (run 9b, 2026-12-09 14:48, Windows, `../probe/20261209/win-run9b/timeline.txt`).** The real
B133 scatter loads fine. The GUI's Write Memory (EMMC, physical `0x3180000`) wrote the stock `bootimg` in about 4 s, logged as
`CMD_SDMMC_WriteData`, and `CMD_Finish` returned OK. The full 8 MiB is in `/shared/y330/result/run9b.pcap` (sha256 `97705e97…`). Wire format, after the same
DA2 info block as the readback:
`62` · `01` · `08` · addr 8 B BE · len 8 B BE · packet size 4 B BE (`00100000`) → DA `5a` → host `5a`; then per packet:
1 MiB data · sum16 BE of the packet's bytes (verified for all 8 packets: `3119 99ba 137f c296 9ea6 0000 0000 0000`)
→ DA `69` → host `5a` before the next packet. End: host `d9` → `5a`, host `00000000` → `5a`.
An earlier attempt (14:44) with Memory Setting left on **Nand Flash** went to the NAND writer, sent no data and hung at 0%.
Its logs are in `result/run9-attempt2-nand-…`.
**Linux write works (2026-12-09 ~16:20, `../probe/20261209/{read-after-9b,write-stock,read-after-linux-write}/`).**
Read after run 9b: SHA-256 `1a60576a…`, unchanged. `Y330_WRITE=0x3180000:FILE` (in `probe/mtk_oldda.py`, guarded to
`Y330_WRITE_ALLOW`, default bootimg/recovery) wrote the stock `bootimg` in 3.6 s: 8 packets answered `69`, finish `5a 5a`.
Readback in a fresh session: `1a60576a…` again. **Linux can now read and write eMMC; Windows is not needed.**
**Next:** "From readback to a first boot" — build a modified boot image and write it to `bootimg` (recovery stays stock
as fallback).

*(Before run 9b:)* the write path. Its DA2 command was not in any capture yet (Windows only read).
Staged 2026-12-09 on `/shared/y330/` (`README-WRITE.txt`, `capture.ps1`, `write-bootimg-0x03180000.bin`): run 9, the
v3.1324 GUI's hidden Write Memory tab (Ctrl+Alt+V) writes the stock `bootimg` back to physical `0x03180000`, the same
bytes, under USBPcap. Console mode has no raw write (only scatter download), so this uses the GUI. Afterwards, read it back
on Linux to confirm it is unchanged, then implement the write in `probe/mtk_oldda.py`.

**Run 9 attempt (2026-12-09 14:20–14:31, Windows): blocked, nothing written.** The phone was never connected during the
attempt. It is off and has not been changed.
- GUI facts, now also in `/shared/y330/README-WRITE.txt`:
  - The File Path box is read-only. Fill it with the toolbar's **Open Raw Data** button.
  - Memory Setting defaults to **Nand Flash**. Pick **EMMC**.
  - **Options → USB Mode** must be ticked. The default is UART on COM1, and the COM Port list is garbage on Windows 11.
    With USB Mode on, the status bar shows `USB` and `DA DL All Without Battery (Full Speed)`.
  - **Begin Address silently resets to `0x0000000000000000` when you switch tabs.** A write there would hit the
    preloader area. Type it, press Tab, and check it right before clicking (UI Automation or a zoom).
- **Blocker:** Write Memory answers **"please select scatter file"**. Hand-made V1.1.1 scatters crash the tool on load:
  `FLASHTOOLLIB.DLL` 7.1320.0.0, exception `0xc0000417` (CRT invalid parameter), offset `0x1560ec`, twice (14:28, 14:30).
  Both scatters were tried: the 2-entry `../probe/20261206/probe_scatter.txt` and a 21-entry one generated from
  `dumchar_info` (all `is_download: false`, `file_name: NONE`, linear = start + 0x1400000). In both cases
  `DL_HANDLE::LoadScatter` logs all partitions but the last, then the process dies. The generated file was deleted.

**To do next on Linux (in order):**
1. Extract the **real** `MT6572_Android_scatter.txt` from `/data/y330/fw/b133.zip`. Record its format (V1.1.x YAML
   or the old text format), its partition list, and which entries are `is_download: true`. Compare its BOOTIMG
   address with physical `0x03180000`. Diff it against the generated layout to find the field the tool choked on.
2. Copy it unchanged to `/shared/y330/MT6572_Android_scatter.txt`. In the GUI it is only loaded, and only Write Memory
   is clicked, never Download, Firmware Upgrade or Format, so its download flags are harmless. Then hand back to
   Windows for run 9 with the corrected README.
3. If the real scatter also crashes the tool, or run 9 is dropped: get the write command from **DA2** instead (file
   offset `0x6d3e0`, `0x21740` B, loads at `0x80000000`, signature at `+0x21640`). Find the command dispatcher via the
   known readback bytes (`f0`, `60`, `d6`) with `../re/` (`disasm.py`, `xref.py`), then the write handler next to it.
   Implement it in `probe/mtk_oldda.py` only once its framing is fully known.
4. After any write, read `bootimg` with `Y330_READ=0x3180000:0x800000:FILE` and require SHA-256 `1a60576a…`
   before anything else.

**The run (kept for reference, read-only):** `Y330_WIN_FLOW=1` in `../probe/mtk_oldda.py` replays the Windows config, the 1 s pause,
the 3×4 B header and the 0x1000 B packets, then reads DA2's 194 B info block (`00000bc3 … c1`) and **exits before any
DA2 command**. Command as before: `Y330_WIN_FLOW=1 /data/x5/mtkclient/.venv/bin/python -I probe/mtk_oldda.py ro 0x3180000
0x800000 OUT --loader /data/y330/run-linux/MTK_AllInOne_DA_mt6590_huawei_secboot.bin --stock --noreconnect`, phone
off, then plug in. It ends with `DA2 RUNNING`, or with the packet where it stopped. After that, the DA2 readback commands
(`f0`, `60`, `00`, `d6 02`, address and length as 8 B BE, then 1024 B blocks + sum16, host ACK `5a`) are in the
capture. Then the write path.

## Earlier status — 6 December 2026

**Status 2026-12-06, paused.** Both readback failures are explained (table below), and no backup exists yet. **Next:** run v3.1324 (`~/VirtualBox VMs/share/y330-service/`) on a **bare-metal Windows PC**. A VM cannot work. Ideally capture a USB trace of it, which also shows the stage-2 protocol for the Linux path. Host prep for any Linux run: ModemManager ignore rule (installed), `sudo systemctl stop fwupd`, VirtualBox fully closed, `sudo chmod o+r /dev/usbmon3` for traces. The VM now also has a `Y330-agent` filter for 0e8d:2001 (added 22:48); remove it if unwanted. After each failed run, power-cycle the phone.

**Original objective:** obtain one trace that explains where the Windows readback loses the phone. The larger goal is a verified handset backup, then a first boot of the gallery appliance's own init. No partition has been written, neither backup exists, and custom boot is untested.

| Verified observation | Why it matters |
|---|---|
| The Huawei Secboot agent uploaded on Linux and returned its first sync byte, `0xc0`. Linux address-based readback later failed with error 4001. | Agent acceptance and storage access are separate milestones. Keep the known agent. Its hash and provenance are in [the hardware notes](../NOTES.md). |
| Windows v3.1324 opened COM3. Its first write failed with Windows error 31 about 280 ms after open completed. SP Flash Tool reported 2005. | The failure preceded agent transfer. Selecting COM3 manually has no demonstrated benefit. |
| VirtualBox logged three preloader attachments of about 2.3 seconds each. At the final host check, `lsusb` showed `0e8d:2001` on bus 003, while the VM filter covered only `0e8d:2000`. | The tool's USB settings identify 2001 as its high-speed agent port. The final sighting has no synchronized guest trace. Its cause and its relationship to the earlier failures are unknown. |
| The host loaded usbmon, but `/dev/usbmon3` was root-only. The final running-VM list was empty. | No paired capture was completed. Recheck permissions, bus number and VM state when resuming. |
| **2001 origin (survey 22:42, `../probe/20261206/agent2001-state.txt`).** After the ADB reboot at 22:30:43, the 2000 preloader appeared at 22:30:44 as host device 10. It stayed for 5½ minutes, unlike the normal ~2 s preloader timeout seen at 22:23. At 22:36:15 the VM started. Its 2000 filter captured device 10, and the host reset it. The kernel then logged "device firmware changed", and the device re-enumerated as 2001, device 11. The guest saw 2001 for 0.8 s. Its xHCI reset failed with ENODEV, VBox detached it, and host `cdc_acm` took it. At 22:42 no process held ttyACM0, and adb saw nothing. | The stale-device inference was **refuted** by the 23:08 trace (row below). The 2001 identity appeared only after an external reset. |
| **Windows/VM trace 22:50** (`../probe/20261206/trace-2249/`). The preloader enumerated at 27.71 and left at 30.35 (≈2.6 s window). The VirtualBox capture reset it at 28.28, and three resets then failed with -71 until 29.76. The guest enumerated it, opened the COM port at 30.11–30.21 (GET_LINE_CODING, then DTR), and the preloader disconnected 140 ms later. **No bulk transfer reached the phone.** | Error 31 is the VM passthrough losing a race against the preloader timeout. A VirtualBox guest cannot do this readback. |
| **Linux traced runs 23:03/23:08** (`../probe/20261206/trace-linux-run{1,2}/`, decoder `../probe/usbmon_bin.py`). Same v5.1648 + Secboot agent config (`/data/y330/run-linux/probe.xml`). ModemManager was now ignored via `/etc/udev/rules.d/53-mtk-no-modemmanager.rules`; it had probed ttyACM0 mid-handshake in every earlier run. In run 1, a third party (VBoxSVC or fwupd, both started after 22:30) reset the device during SEND_DA, giving 2004. In run 2 both were stopped. The preloader handshake was clean (hwcode 6572), SEND_DA reached 0x02007000 (35 008 B, checksum OK), and JUMP_DA returned OK. The agent sent `c0` and then `04 02 88`. The tool then stayed silent for 10 s, sent `d9`, and gave up with 4001. The device never re-enumerated. | **The agent runs, and USB is fine. The host protocol is wrong.** mtkclient's legacy flow, like v5, expects NAND/eMMC info right after `c0`. This agent sends its 3 version bytes at once, an older handshake. Readback needs a host that speaks it: v3.1324 on bare-metal Windows, or a patched mtkclient legacy path. Before a run, stop VirtualBox and fwupd and keep the MM rule. |
| **Old-DA probes 23:28/23:54** (`../probe/oldda_probe.py`, `../probe/mtk_oldda.py`, runs in `../probe/20261206/{oldda-run1,mtk-oldda-run2}/`). After the `04 02 88` the agent accepts mtkclient's legacy stage-2 config and answers `00000000` (no DRAM config needed). mtkclient, patched in memory to skip the newer flash-info preamble, then sends the stage-2 header (0x80000000, 0x21740, packet 0x1000). The agent ACKs it with `5a`. The first 4 KiB block was delivered on the bus, but the agent never answered: no ACK, no error. Gotcha: mtkclient ignores MT65xx entries unless the agent's filename contains `mt6590`; use `/data/y330/run-linux/MTK_AllInOne_DA_mt6590_huawei_secboot.bin` (same hash). | **Furthest point reached on Linux:** stage-2 upload, block 1. The old agent's per-block handshake for stage 2 is unknown (a block checksum, or an ACK only at the end?). Linux readback now needs that protocol. Get it by reverse-engineering DA1 (`LoadDAToDRAM`) or v3.1324's `FlashToolLib.dll`, or by tracing v3.1324 on bare-metal Windows, which also gives the backup. **Paused here 2026-12-06** pending a Windows machine. |

### One read-only experiment

1. **Check current state before touching the cable.** Record host time, `lsusb`, `VBoxManage list runningvms`, and the recent USB events for the handset's physical port. If 2001 is still present, first record which host process or guest owns it. Preserve any corresponding tool log before resetting it. The physical port changed between sessions.
2. **Prepare the known Windows setup.** Use VM `win11-mydrive` with its visible console. The paired v3.1324 Secboot tool, agent and `read.xml` were copied to `C:\Y330`. The host staging copy is under `~/VirtualBox VMs/share/y330-service/`. The MediaTek VCOM driver previously bound to 2000 as COM3. Check both device IDs in the VM filters. If adding a filter for 2001, record that change and check which driver binds if it appears. Keep the existing tool, driver and USB controller for this run.
3. **Arm and verify both traces.** On Linux capture USB requests and completions on the handset's bus with usbmon. Obtain the necessary host privilege for the capture. In Windows start a USB ETW trace with the providers for its xHCI controller. Verify both trace sessions are active and their output destinations writable. Record host and guest times. Save traces outside temporary directories and limit the capture window to this attempt. [Linux usbmon](https://docs.kernel.org/usb/usbmon.html) · [Microsoft USB tracing guide](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/how-to-capture-a-usb-event-trace)
4. **Trigger once.** With the phone in Android and ADB authorized, run `Flash_tool.exe -i read.xml -v` from `C:\Y330`, redirecting output to a fresh log. Verify it is searching for the USB COM port. Use `adb -s INI7OF7PSWTSCIIV reboot` from the host. A physical cycle is needed only if the handset cannot be returned to Android or restarted through ADB.
5. **Stop capture and report the timeline.** Correlate host enumeration, guest attach, COM open, first outbound transfer and completion, disconnect, and any 2001 enumeration. Preserve the console log and the matching run under `C:\ProgramData\SP_FT_Logs`. Record missing events explicitly. If the traces did not cover the attempt, fix instrumentation before another cycle.

| Trace finding | Next decision |
|---|---|
| Guest write fails while the phone remains present, with no corresponding host transfer in a verified capture | Investigate guest driver and passthrough. A Windows 7 guest with Huawei's documented service driver is a comparison if available. |
| Host reset or disconnect precedes the write | Take one direct-Linux control trace using the same port and reboot method. Compare event order before changing timing. |
| Agent starts, then 2001 appears | Check guest capture and driver binding for 2001. Establish whether the host and agent resume communication. |
| Tool reaches storage and produces files | Verify the backups below. A successful process exit alone has previously been misleading. |

### Shortest path to hello-world — does NOT need the backup or the DA write path (assessed 2026-12-07)

A visible first boot has three parts; two are ready.

1. **Payload — done.** `bringup/init` is a self-contained witness: waits for the kernel framebuffer,
   `mknod /dev/fb0`, backlight on, then loops static/black across all three fb pages. Needs only busybox
   and a kernel that brings up `mtkfb` (stock does, for Android). `build-ramdisk.py` packs it.
2. **Boot-image assembly — ~1 session, offline, low risk.** Reuse the X5 packer
   `../taiwan-mobile/scripts/bootimg.py` (`parse`/`unpack`/`repack`/`mtk_wrap`/`selftest`, proven on X5):
   unpack the **B133 `boot-sign.img`** (this is why the backup is not needed — the stock kernel comes from
   the package, not the handset), swap its ramdisk for ours, repack, round-trip verify. Wrinkle: B133 carries
   a signature wrapper the plain X5 layout lacks — strip/ignore for a RAM test.
3. **Loading path + signature posture — the only real unknowns.**
   - **`fastboot boot boot.img` (RAM-only, non-destructive, UNTESTED).** Cheapest shot at hello-world and
     **independent of the DA/Windows blocker entirely.** If the reduced LK implements temporary boot and
     doesn't re-verify the image, the screen flickers in one session — no backup, no DA, no Windows. Risk:
     locked LK (`continue` refused, no `oem unlock`) may have stripped `fastboot boot` or may reject an
     unsigned image.
   - **DA write to boot** — gated behind the same stage-2 protocol that is blocking everything else
     (Windows v3.1324 or finish the DA RE); destructive.
   - **Signature gate behind either path:** the preloader already rejected an unsigned DA with
     `DA_IMAGE_SIG_VERIFY_FAIL (0x2001)`. If LK verifies the boot partition the same way, a repacked image is
     refused regardless of how it is loaded — a possible hard wall on this locked unit.

   **Do first, before any Windows/DA investment:** build the repacked image offline, get the phone into LK,
   try `fastboot boot`. It either yields hello-world directly or reveals the lock/signature posture at near-zero
   cost. Only if that is refused does hello-world become gated behind the DA write path below.

**Result 2026-12-08: `fastboot boot` gives no hello-world.** The B133 package (`/data/y330/fw/b133.zip`, MD5 matches)
yields `boot-sign.img` = 16 KiB `BFBF` header + 64 B `SSSS` header + plain MTK boot image (`0x4a3800` B at
`0x4040`, page 2048, kernel `0x10008000`, ramdisk `0x11000000`) + 224 B signature trailer. The stripped image
round-trips byte-identically with the X5 packer. `witness-boot.img` (stock kernel + `bringup/` ramdisk, unsigned)
went up via `download:` → `OKAY`, and the screen showed "transmission OK". The `boot` command then **never
answered** (60 s timeout). The screen stayed on FASTBOOT&RESCUE MODE, the same silent hang as `oem unlock`. LK
strings show the `fastboot_init` command set as `getvar: flash: continue reboot reboot-bootloader download: oem …`
with no `boot`, so the command is most likely unregistered and not a signature rejection. Second try (19:11,
after a battery pull): `fastboot boot stock/boot-sign.img` gave the same result, upload OK and then silence. Caveat:
host fastboot saw no `ANDROID!` at byte 0, so it wrapped the signed file as a kernel ("creating boot image…").
LK therefore did not receive the signed image as such. Gated commands answer `FAILED (not support on security)`
(see `continue`). Silence for both contents means `boot` is absent. **The fastboot route is closed.**
Hello-world needs the DA write path (finish the stage-2 protocol in `probe/mtk_oldda.py`, or v3.1324 on
bare-metal Windows). Also open: whether LK verifies the boot partition at normal boot.

### Stage-2 stall: hypotheses (2026-12-08)

Public sources agree on the old-DA stage-2 upload. [mtkclient](https://github.com/ckandroidproject/mtkclient) `brom_send` and
[saleemrashid `mtk_da.c`](https://github.com/saleemrashid/mediatek_flash_tool) (MT6580) both send the header
(addr, len, packet size), then read the ACK `5a`. Each packet is followed by a 1-byte ACK, with no checksum, then
host ACK and DA ACK. Our run already did exactly this, so the stall is not an unknown wire protocol. The DA receives
the first packet and never ACKs it.

| # | Hypothesis | Test | Result |
|---|---|---|---|
| 1 | USB framing: 0x1000 is a multiple of 512, so the transfer has no short packet or ZLP | `Y330_PKT=0x3f0` (`probe/20261208/pkt3f0/`, decode with `usbmon_bin.py usbmon0.bin`) | **Refuted 19:22.** The header was ACKed `5a`, and the 1008 B block completed on the bus as a short packet. No ACK followed, the same stall. |
| 5 | **First 16 MB of DRAM not writable for DA1.** DA1's own DRAM test (`0x20073dc`) probes from `0x81000000` and passed, since we got the header `5a`. It then adds 16 MB to the size, so `0x80000000–0x81000000` is handled separately. The `00000000` after config is a flag-gated reply (`[arg+8]` bit 1), sent instead of `0xBBF` + NAND/eMMC info. It is not a DRAM verdict. | `Y330_LOOP_AT=0x81000000` then `0x80000000` with `probe/oldda_probe.py`: a 4-byte ARM `b .` as stage 2, packet 4 | **A (19:35, `probe/20261208/loop81/`): `0x81000000` header `5a`, packet `5a`**, so DA1 writes DRAM there. The final ACK is missing because `read(rest=0)` apparently blocks, an artifact of len = pkt; the real DA2 has rest 0x740. **B (19:37, `probe/20261208/loop80/`): `0x80000000` header `5a`, packet `5a` as well.** Refuted: DRAM at the DA2 address is writable. What differs is the packet size. Single writes of 4 B (header words, packet) and 18 B (config) work, 1008 B and 4096 B stall. Bulk endpoints are high-speed 512 B (descriptor in the trace), so every write that worked fit in one USB packet. **0x200 (20:28, `probe/20261208/pkt200/`): stalls too**, after one 512 B write. So it is not "more than one USB packet". DA1 USB code: TX (`0x2008dba`) splits writes by max packet (0x200 HS, 0x40 FS) and sends a ZLP. RX is an ISR (`0x200a5b8`) that asserts `usbacm_rx_buf.len == 0`, then copies the FIFO count into an internal buffer, and reads are served from it. Its size limit is not yet found. Working: 4 B, 18 B. Stalling: 512, 1008, 4096. **Note:** DA2 len 0x21740 = 2^6·2141, so any pkt of 1/2/4/…/64 leaves remainder 0, and `read(…,0)` blocks (tests A/B). Pick sizes like 0x30 (rest 0x20) or 0x0c (rest 8). **0x0c (20:47, `probe/20261208/pkt00c/`): stalls on the first 12 B packet too.** Working reads were all ≤ 4 B (the config is probably read field by field). Working theory: DA1 bulk `read(dst,len)` only completes for len ≤ 4. Next: `Y330_PKT=4 Y330_PAD=2` (len 0x21742, last read 2 B; DA1 does not check DA2 before jumping). **4 B + pad 2 (20:49, `probe/20261208/pkt004pad2/`): stalls on the first 4 B packet as well**, so size is refuted. Differences from the probes that got ACKs (A/B): ~8 s pause after the config reply (mtkclient ~0.35 s), header as one 12 B write (mtkclient 3×4 B), len 4, payload `feffffea`. Main suspect: **timing**. Right after the config reply DA1 runs its DRAM size test (`0x2007b20`, from `0x81000000`, up to 1 GB). mtkclient's data arrives during it, and the RX ISR asserts `usbacm_rx_buf.len == 0`. Next: `Y330_WAIT=8`, everything else as in the failing run. **Wait 8 s (20:52, `probe/20261208/wait8/`): stalls too, so timing is refuted.** **Real difference, found in the traces:** mtkclient writes the stage-2 config field by field, and only 16 B arrive: `ff 01 0008 00 7007ffff 00 000000a8 01 01`. The DA refused `02` (extclock) for 3×1 s, then `00` (msdc), and all retries were cancelled (`st=-2`). The probe sends `ff 01 0008 00 7007ffff 01 00000000 01 01 02 00` as **one 18 B write** (bmtflag 1, partsize 0), and its stage-2 header as one 12 B write (mtkclient: 3×4 B). So every mtkclient run so far had a different config and header framing from the probe that got ACKs. Next: `Y330_PROBE_FLOW=1` (`probe/mtk_oldda.py` sends the probe's exact config and header) with `Y330_PKT=4 Y330_PAD=2`. **Probe flow (20:54, `probe/20261208/probeflow/`): config reply `00000000`, header `5a`, first packet `0211a0e3` → `5a`. This is the first full mtkclient run with a stage-2 packet accepted.** Then the DA **refuses packet 2** (NAK, 3×1 s retries cancelled) and never re-arms RX after a read into DRAM. All earlier size results came with the broken config, so they are void. Next: a packet larger than the whole stage 2 (`Y330_PKT=0x100000`). DA1's loop then runs 0 times and the remainder read is a single `read(0x80000000, 0x21742)`, then ACK and jump. **Single read (20:58, twice: `probe/20261208/oneread{,2}/`), reproducible:** header `5a`, then the DA accepts **exactly one 512 B USB packet** of the 137 024 B transfer and NAKs the rest. About 4 s later it sends `5a`, so `read()` returned, and it jumps to a 99.6%-missing DA2. In run 1 the phone fell off USB about 5 s later. **Model:** DA1's `read(dst,len)` takes one USB packet and returns, then RX is never re-armed for the next read (packet 2 of the 4 B run was refused the same way). The config phase (16 single-byte packets) re-arms fine, so the difference is in the DRAM read path, `[io+0xc]`. Its source must be found in DA1. |
| 2 | Missing config extension: MT6580 sends `"FF"`+pad+`FF000000` (20 B) in the stage-2 config | add it to the config | **Dropped.** DA1's config comes from the preloader arg struct (magic, ≤0xE8 B, `0x200728e`), so extra host bytes would be parsed as the stage-2 header. |
| 3 | Wrong DA2: the file was renamed `mt6590` to get past mtkclient's filter, so region[2] may come from another chip's entry. The first bytes are ARM code (`e3a01102 …`) | parse the MT6572 entry offline and compare it with what was sent | **Refuted 19:30.** The DA file (`MTK_AllInOne_DA_v3.3001`, 5 entries) has an entry for hw `0x6572`. Its region 2 is at file `0x6d3e0`, loads to `0x80000000`, is `0x21740` long and carries a 256 B signature at `0x21640`. That is exactly the header and first bytes on the wire. Region 1 (DA1) loads to `0x2007000` and is `0x88c0` long. |
| 4 | Find out what DA1 does after the first packet | disassemble DA1 (35 KB) and locate the stage-2 receive loop | **Receiver found 19:45** (`re/`, `uv run python disasm.py da1.bin 0x2007000 0x20071b6 50 thumb`). DA1 is linked at `0x2007000`; strings are inline and reached by Thumb `adr` (`re/xref.py`). `LoadDAToDRAM` at `0x20071b6` reads base, len and pkt, then sends `5a`. It calls `read(base+i*pkt, pkt)` **straight into the target address** and sends `5a` after each packet, then reads the remainder and sends `5a`. It **jumps to DA2** with no checksum and no host ACK. The wire protocol matches, so the first `read()` into `0x80000000` never returns. **Main suspect: DA1 cannot write DRAM there** (DRAM not set up for it, or the region is protected). Next: the stage-2 config handler near `0x20073ee` (the `DRAM is NOT accessable!` / `%dMB DRAM is accessable!` paths), and what the `00000000` reply means. |

**Result 2026-12-09: stage-2 stall solved on our own host.** `probe/stage2_probe.py` with the v3.1324 framing (the 15 B
config as 8 writes, the header as 3×4 B, 4 KiB packets, and the serial port never reconfigured mid-session)
uploads all of DA2 and gets its eMMC report, the same report as in Windows run 8. Details and the open control run are
under "Own host reaches DA2" in [the hardware notes](../NOTES.md). The DA write path for hello-world now depends
on the DA2 command set, not on stage 2.

### From readback to a first boot

**2026-12-09 — stock Android restored and boot confirmed on the handset.** The Linux and
Windows 8 MiB stock boot reads have identical SHA-256
`1a60576ab74706a0195ce6193e7d072ea98d07e4c447bd6bae1f492aa49ba96b`.
The DA acknowledged the [stock restore](../probe/20261209/write-stock-restore/mtk.out) at
`0x03180000` in the working DA's address convention. The owner then confirmed a normal
Android boot. The modified images had produced a roughly 30-second logo loop.

- **Repack control.** The sibling [boot-image tool](../../taiwan-mobile/scripts/bootimg.py)
  passes its stock `selftest` with the original compressed ramdisk. Both stock and
  `stockmod-bootimg-8M.bin` have 2 KiB alignment, a matching recomputed Android boot ID,
  the same wrapped kernel, and an all-zero partition tail from `0x4a3800`. Both gzip streams
  decode to 38 cpio entries in the same order. Only `default.prop` has different file
  contents (the 17-byte line `ro.y330.repack=1\n`). The rebuild also renumbered every cpio
  inode and changed the gzip encoding and ramdisk length. All entries in both archives have
  a link count of one. The [stockmod write](../probe/20261209/write-stockmod/mtk.out) was
  acknowledged by the DA. The matching modified-image readback in the existing logs is for
  the earlier [witness image](../probe/20261209/read-after-witness/mtk.out).
- **LK linked address.** The LK payload in `/data/y330/lk-payload.bin` is exactly
  `0x46d8c` bytes. It matches the device dump at offset `0x20200` and B133
  `lk-sign.bin` at offset `0x4240`. The ARM reset entry computes the current image base
  and compares it with its relocation destination, `0x80020000`. The relocation end
  literal is `0x80066d8c`, exactly one payload length above the destination. Use
  `0x80020000` as the disassembly base. The binary includes image-verification diagnostics,
  including a message about entering fastboot. The observed logo loop does not establish
  which path ran or where the reset occurred.
- **B133 package comparison.** `boot-sign.img` contains an outer vendor wrapper and an
  Android image starting at `0x4040`. Its wrapped ramdisk matches the restored readback,
  while its kernel and Android boot header differ. Keep the handset readback as the
  known-good restore image.

The next diagnostic milestone is evidence from the failed boot before the reset, such as a
bootloader console message or kernel-entry output. The current evidence leaves both LK
verification and a failure after handoff open. A live stock ADB session shows the active
kernel console is `ttyMT1`. LK includes the command-line literal
`console=ttyMT1,921600n1`. ADB has no `/proc/last_kmsg` or `/sys/fs/pstore` and
`/dev/uart_log` is root-only. The first read-only check is the 6 MiB `uart_log`
partition at `0x05000000` in the working DA's address convention. The read completed
on 2026-12-09 and all 6,291,456 bytes were zero (SHA-256
`b69dae56a14d1a8314ed40664c4033ea0a550eea2673e04df42a66ac6b9faf2c`).
The physical serial console is the next source of early boot output. The
[FCC schematic](https://fccid.io/m/8c9af8f30d228e3653f42675f9af80a11817a8dd0bc5bbe5beb2cc17d77b4d33.pdf#page=1)
labels UART1 transmit as TP1 and ground as TP6/TP7. Physical pad locations and signal
voltage on this board still need confirmation. Capture a known-good boot first to
validate the receive-only connection and serial settings.

The steps below document the original readback plan.

- Use the handset's eMMC **user-area** offsets from its dumchar survey: boot starts at `0x01d80000` and spans 8 MiB; recovery starts at `0x02580000` and spans 16 MiB. Check the tool's region and address convention before interpreting data. Firmware scatter linear addresses differ.
- Read each image twice. Verify exact sizes, matching SHA-256 per partition, valid image structure, and the boot kernel build (`Thu Aug 14 21:28:23 CST 2014`). Save the originals, hashes and logs together. The mirrored B133 package has a September kernel.
- Inspect the handset image's header, wrappers and signature data. Test a stock unpack/repack round trip offline. Build the first-boot ramdisk with `python3 bringup/build-ramdisk.py OUTPUT.gz` from the Y330 directory. Its init alternates static and black as a visible boot witness.
- Establish what the installed LK supports for temporary boot or manufacturer-authorized unlock. Previous fastboot tests did not exercise temporary boot. Before proposing a persistent write, identify a supported loading path, how to restore the stock image, and the exact partition at risk. Rewriting stock merely to see if writes work is itself a destructive test.
- **Stop condition:** report the last verified milestone and missing evidence if the next change cannot distinguish two plausible causes. Do not repeat a reconnect or switch tools on the same evidence.

## 2. Bring-up on our init (port of the J2 / X5 init)

- [ ] Framebuffer: `mtkfb` **480×800** 32bpp (stride 1920, 3 buffers). Check channel order and whether a
      pan (`FBIOPAN_DISPLAY`) is needed; MTK display may need the bootloader logo hand-off.
- [ ] Touch: `mtk-tpd` **MT protocol A** (parse `SYN_MT_REPORT` frames, no SLOT), px 0–480 / 0–800.
- [ ] Keys: `mtk-kpd` (event0) has real POWER + VOL +/-; cap MENU/BACK/HOMEPAGE on `mtk-tpd-kpd`.
- [ ] Backlight: `/sys/class/leds/lcd-backlight/brightness` 0–255.
- [ ] Screen-off / suspend handshake (reuse the X5 earlysuspend + wakelock + fb-sleep findings).
- [ ] **Camera** — the main research item for this device. Full staged plan in `camera-plan.md`
      (YUV sensor, reuse `libcamdrv` or drive the kernel nodes directly, encode JPEG ourselves).
      Stage 0 done 2026-12-06: sensor = S5K5CAGX, headers from a public MT6572 JB3 tree. Stage 1 needs
      privileged code, so it waits on §0/§1 (BROM write path).
- [ ] Storage: photos + annotations on `usrdata` (`mmcblk0p8`, ext4) and/or SD (`mmcblk1p1`, vfat).

## Notes

- Recovery may be rebuilt by Android on normal boot (`/system/etc/install-recovery.sh`) — as on the X5.
  Keep Android from running between writes.

### Windows bare-metal readback (staged 2026-12-08)

DA1 receive fault isolated (see the stage-2 table above), so the next step is the paired host on
bare-metal Windows (dual boot on this PC). Staged on the NTFS partition `/shared/y330/`: the
SP Flash Tool v3.1324 Secboot files (DA SHA-256 `440e54ba…` verified), `read.xml` (readback of
`bootimg` 0x01d80000+8 MiB and `recovery` 0x02580000+16 MiB into `C:\Y330\`), and
`README-WINDOWS.txt` (steps, including an optional USBPcap capture). Results come back to
`/shared/y330/result/`. The capture is the main prize besides the backup, because it shows what the
paired host does after DA1's first packet, which should fix the Linux path.
