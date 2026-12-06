# Booting straight into Linux, without iOS (plan, 2026-12-04)

## Today

iOS boots fully, a LaunchDaemon (`workshop/tools/bodo-autoboot`) waits 60 s, `bodo-wake`
schedules a PMU wake 30 s ahead (it stands in for the Home press kloader needs), then
`linux` runs kloader → Cascadia's patched iBEC → `upgrade` loads `/kernelcache`
(the Linux bundle), `/devicetree`, `/ramdisk` from the System partition. So about two
minutes of iOS on every boot, and it depends on the wake trick.

## Proposal: an untethered iBoot exploit loads a Linux-booting iBoot

Legacy iOS Kit can restore iPad2,1 with **DRA v6** (in its menu as "DRA v6 (any iOS)"). What I
checked in `/data/ipad/Legacy-iOS-Kit/restore.sh`:

- iPad2,1 is listed as DRA v6-capable (`device_can_drav6`, ~line 1911). The base is iOS 6.1.3
  (10B329), whose boot chain iPad2,1 can still get signed (OTA), so **no saved SHSH needed**
  (`shsh_path=1` for drav6).
- The restore cuts a 512 KiB third partition off Data and writes an HFS+ image there
  (`resources/firmware/src/target/k93/10B329/exploit`). It then sets
  `boot-partition=2` and a very long `boot-ramdisk` path in NVRAM (`resources/firmware/src/partition`).
  The signed 6.1.3 iBoot's HFS+ parser gets exploited on **every cold boot**, with no computer.
- The second stage it runs is the **target version's iBoot**, patched by iBoot32Patcher
  (`--rsa --boot-partition --boot-ramdisk --logo4 --433 -b …`). Its img3 tag is rewritten to
  `ibob` and it is re-encrypted (`patch_iboot`). As I read the code, this is how the 8.4.1
  iBoot gets loaded in place of the signed one.

The 8.4.1 iBoot (decrypted with the keys LIK saved,
`saved/firmware/iPad2,1/k93ap/12H321/index.html`) is **iBoot-2261.30.37**. That is the
same build as the iBEC Cascadia already patches. It has both boot commands: `fsboot`
(iOS) and `upgrade` (the path Cascadia uses for Linux), plus the UTF-16 `Update`
partition name.

So the second stage becomes our own iBoot: Cascadia's `patch-ibec-upgrade.py` patches,
ported to iBoot's addresses (the patcher uses fixed iBEC addresses, so this needs
reverse-engineering, not just a re-run):

| patch | as in Cascadia's iBEC | change for us |
|---|---|---|
| partition | `Update` → `System` | same |
| no-saveenv / no-record | upgrade does not write NVRAM | same |
| command | always `upgrade` | default `upgrade` |
| on failure | reboot | **`fsboot`**: a missing or broken bundle boots iOS, never a loop |
| escape | — | **Home held at power-on → `fsboot`** in place of iBoot's recovery-mode request |

The boot becomes: power on → LLB/iBoot 6.1.3 (signed) → DRA → our iBoot → `/kernelcache` →
Linux. No XNU, no SpringBoard, no kloader, so no Home press or wake trick. What
`install-kiosk.sh` puts on System stays as it is. `bodo-autoboot`, its plist,
`bodo-wake` and `bodo-linux` go away. iOS stays installed and can still be booted with
Home held, so it can still update the bundle over SSH/USB.

### Cost and risk

- **Full restore, which wipes the iPad.** After it: jailbreak (LIK does this in the same
  restore), OpenSSH, then Cascadia `install-kiosk.sh` again. The device reads
  (`mtcal.bin` etc.) are already in the Cascadia build.
- LIK marks DRA v6 "experimental, very low success rates" only for iPad2,2/2,3, not for 2,1.
- A bad second stage means a boot that does not come up. The bootrom DFU can't be touched,
  so recovery always works: a DFU restore of signed 9.3.5, or LIK again with the Pico (pwnDFU).
- Linux is entered by iBoot's `prepare_and_jump`, as on Cascadia's P105 NAND path. That
  path needed USB PHY re-init in the kernel (`phy-apple-s5l-usb`, P5/P6 in
  `devices/a5/docs/research/p105-pcless-boot.md`), and that fix is already in.

### Steps (each one reversible until the restore)

1. Build LIK's DRA v6 custom IPSW (8.4.1 target, 6.1.3 base). Doesn't touch the iPad.
2. Restore it and confirm stock DRA v6 boots iOS 8.4.1 here. Time a cold boot.
3. Port the patches to iBoot, first with Cascadia's `--stay`/`--stop` bring-up variants
   (a failure stays in Recovery where the laptop sees it). Write the result into the `ibob`
   slot of the custom IPSW and restore again, or flash it from iOS once we know how LIK lays it out.
4. Final variant: failure/Home → `fsboot`. Remove the LaunchDaemon startup workaround.

## Fallback without a restore

Measured 2026-12-04, times after `reboot` in iOS: iOS back on USB +27–34 s; the job
starts 31–33 s after the iOS kernel (when the jailbreak loads LaunchDaemons; nothing
earlier is possible this way); handoff +55–60 s; Linux kernel ~+76–83 s; Bodo +83–90 s.
Before: the job waited a fixed 60 s, so about two minutes. A 10 s wake in place of 30 s
changed nothing: the ~25 s from handoff to Linux are kloader, iBEC reading 37 MB from
NAND, and the kernel. The volume-button escape works (`bodo-escape -v` sees the press),
but it gives no sign of when its 6 s window is open, and one test press missed it.

Implemented: `workshop/tools/bodo-escape.c`, `bodo-autoboot`, `install-autoboot.sh` (see `workshop/README.md`).

If wiping is not wanted: start kloader from a LaunchDaemon with no 60 s delay, before
SpringBoard. The escape would be a volume button read through IOHID, not a file.
That still boots XNU and launchd (~20 s) and still needs `bodo-wake`. It is an
improvement on today's setup, not a fix.
