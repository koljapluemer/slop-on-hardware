# iPad 2 bring-up log (2026-12-04)

From a drawer iPad on stock iOS 9.3.5 to Linux 6.12 with our own program on the screen, in one day.
Kept with the dead ends, because most of the time went there.

## 0. Starting point

`ideviceinfo`: `iPad2,1`, K93AP, MC769, iOS 9.3.5 (13G36), activated, no passcode, 16 GB.
Backup before wiping: `idevicebackup2 backup --full ~/ipad2-backup` (11 MB — almost nothing on it).

Goal: [Project Cascadia](https://github.com/rzxvx/Project-Cascadia)'s `k93` port, tested on iPad2,1
from jailbroken iOS 6.1.3 and 8.4.1. Its boot chain comes from the 8.4.1 IPSW anyway, so: downgrade to
8.4.1 + jailbreak with [Legacy iOS Kit](https://github.com/LukeZGD/Legacy-iOS-Kit) (OTA blobs, so no
saved SHSH needed on iPad2,1 — not on iPad2,4).

## 1. The downgrade needs the device in pwnDFU or kDFU

On A5, Legacy iOS Kit's 8.4.1 restore asks for **kDFU** (needs an already jailbroken iOS with OpenSSH)
or **pwnDFU** (needs checkm8-a5 hardware). Stock 9.3.5 has neither.

### Dead end: jailbreak 9.3.5 by sideloading EverPwnage with a free Apple ID

[EverPwnage](https://github.com/LukeZGD/EverPwnage) supports 7.0–9.3.6 on 32-bit. Sideloaded via
Legacy iOS Kit → Sideload IPA → Plumesign:

1. `ApplicationVerificationFailed 0xe800800d` at 40 %. iPad syslog (`idevicesyslog --syslog-relay`):
   `online-auth-agent: MIS: Could not find device identity, got error -25300`. The device had no
   activation identity in its keychain (old activation). **Fix: Erase All Content and Settings +
   re-activate** → `identityservicesd: Lockdown identity cert ... Identity present`. Same error is
   reported by others on bypass-activated phones.
2. Then the app installed, but **trusting the developer** failed: "Unable to verify … a network
   connection is required" although online. Syslog: `Could not verify the CMS blob, received error
   -25293` with `AnchorTrusted`/`AnchorSHA1` failures — Apple's `ppq.apple.com` reply is signed in a
   way iOS 9's trust store can no longer verify. **Free-Apple-ID sideloading on iOS 9 is dead.**
   (A 2026 guide's workaround was an unvetted web exploit + random certificate; not used.)

### What worked: checkm8-a5 on a Raspberry Pi Pico W

- Pico **W** (RP2040; the W works but its LED cannot show status — just wait ~15 s).
  UF2 from `Legacy-iOS-Kit-Keys` release `a/checkm8-pico.zip`, file **`8940.uf2`** for iPad2,1;
  copied onto the `RPI-RP2` drive in BOOTSEL mode.
- No "OTG Y cable" at hand, so: plain micro-USB OTG adapter on the Pico, and a **bench supply at 5.0 V,
  1 A limit** into **pin 40 (VBUS, +)** and **pin 38 (GND)**. VBUS feeds the USB port, so the iPad
  gets power too. Never together with the Pico on the PC's USB.
- Flow: `./restore.sh --disable-usbmuxd` → Restore/Downgrade → iOS 8.4.1 → select the IPSW →
  Jailbreak option **Y** → **pwnDFU** → "Send device to recovery mode? Y" → DFU helper → when asked
  to pwn: move the iPad's cable from the PC to the Pico's OTG adapter, wait 15–20 s, move it back,
  Enter. Restore finished cleanly ("Status: Restore Finished").
- The Pico rig stays as the recovery tool for anything that breaks iOS booting.

## 2. iOS 8.4.1 setup

Setup assistant (Wi-Fi activation worked, no passcode, no Apple ID), Cydia opened once, OpenSSH
installed from Cydia. SSH over USB with `iproxy`; key installed; passwords changed (see `NOTES.md`).

## 3. Cascadia build (in `/data/ipad/Project-Cascadia`, Docker)

| Step | Result |
|---|---|
| `./cascadia k93 firmware` | Docker image built; iBSS/iBEC patched from the 12H321 IPSW; SGX + camera firmware; touch/Wi-Fi/BT files and the panel's touch calibration (1024 B) read from the iPad's iOS over SSH (read-only, `mtcal` helper in `/tmp`, removed again) |
| `./cascadia k93 kernel` | Linux v6.12 shallow clone (patches are applied at build) |
| `./cascadia k93 rootfs` | Alpine 3.24 armhf tree, dropbear, Wi-Fi/BT/audio tools; `~/.ssh/id_ed25519.pub` as root's key |
| `./cascadia k93 build` | kernel + dtb + initramfs, `output/staging-bundle.bin` (31 MB), all checks ok |

## 4. First boot

`./cascadia k93 flash --kdfu --no-link` (first try stopped at a sudo prompt for the host link — see
`NOTES.md`). kloader → dark screen → Home → DFU (CPID 0x8940) → iBEC → bundle → loader. The laptop saw
`0525:a4aa` "Linux 6.12.0-dirty", `cdc_ether` `enx029300000001` and `ttyACM0`.

SSH first said `Permission denied (publickey)`: `/root` was group-writable (umask 002 at build time);
`chmod 755 /root` over the serial console fixed it. NetworkManager later dropped the link → NM profile
`ipad2-usb`.

## 5. Hello world (`../hello`)

Ran over SSH: stripes/text correct, touch dots under the finger. Output:

```
fb0: 1024x768 bpp 32 line 4096 smem 4194304 rgb offsets [16, 8, 0]
event0: "S5L8940X Capacitive TouchScreen" touch ranges Some(((0, 4096), (0, 4096)))
event1: "iPad2 Headset" touch ranges None
event2: "gpio-keys" touch ranges None
event3: "fbkeyboard" touch ranges None
```

Key events came only from `fbkeyboard` (arrow keys etc. from touches in its area) and `BTN_TOUCH`;
gpio-keys reported nothing (grabbed by `p105-keys`), so Home did not end the program.
