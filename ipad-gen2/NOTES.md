# iPad 2 — hardware notes and workflow

State (2026-12-04): iOS 8.4.1 (12H321), jailbroken (Legacy iOS Kit custom IPSW), activated, OpenSSH.
Linux 6.12 (Cascadia `k93`) boots from it into RAM via kDFU. How we got here: `doc/bringup.md`.

## Device facts (verified)

| | |
|---|---|
| Model | `iPad2,1`, K93AP, MC769, EMC 2415, CPID 0x8940 (checkm8-a5 firmware `8940`) |
| SoC | Apple A5 S5L8940X, 2× Cortex-A9 → target `armv7-unknown-linux-musleabihf` (same as the J2) |
| RAM under Linux | 468 MB total, ~405 MB free after boot (root in RAM) |
| Display | `/dev/fb0` simplefb, **1024×768 landscape**, 32 bpp, `line_length` 4096, smem 4 MiB. Standard **XRGB** (R at bit 16, G 8, B 0) — unlike the J2 |
| Touch | `event0` "S5L8940X Capacitive TouchScreen", MT, `ABS_MT_POSITION_X/Y` 0..4096 both, `BTN_TOUCH` 330. Already mapped to the landscape framebuffer and calibrated from this panel's own `mtcal.bin` — dots land under the finger |
| Keys | `event2` gpio-keys — **grabbed by Cascadia's `p105-keys`** (volume/backlight/rotation), so apps see nothing. Codes still to read with it stopped |
| Other input | `event1` "iPad2 Headset"; `event3` "fbkeyboard" (virtual: Cascadia's on-screen keyboard turns touches into key events) |
| Battery | `/sys/class/power_supply/*/capacity` (bq27540) |
| Storage | none for Linux yet — everything is RAM, gone on reboot |
| Flash type | not checked yet (iPad2,1 ships with raw NAND or PPN; matters only for Linux-on-NAND) |

Cascadia's own status table for this board: `/data/ipad/Project-Cascadia/devices/a5/docs/k93-bringup.md`.

## Running under Cascadia

Processes after boot (besides kernel threads): `p105-stage2` (PID 1, a shell script), `dropbear`,
`z2-boot` (touch firmware loader), **`fbkeyboard -d /dev/input/event0`** (draws on fb0 and reads
touch), **`p105-keys`** (grabs the buttons), a serial shell on `/dev/ttyACM0`, ntpd. Our app has to
replace `fbkeyboard` and `p105-keys` (see `doc/roadmap.md`).

## Workflow

### iOS side
- SSH: `iproxy 2222:22` (binary in `/data/ipad/Legacy-iOS-Kit/bin/linux/x86_64/`), then `ssh ipad2`
  (alias in `~/.ssh/config`: port 2222, `HostKeyAlgorithms +ssh-rsa` — iOS's OpenSSH 6.7 offers only
  ssh-rsa/ssh-dss). Key auth with `~/.ssh/id_ed25519`; root/mobile password `ipad2` (iOS wants ≥ 5 chars).
- iOS userland is minimal: no `tail`, `id`, `awk`, `sftp-server`.
- Syslog on iOS 8/9: `idevicesyslog --syslog-relay` (the default os_trace_relay needs iOS 10+).

### Booting Linux
```sh
cd /data/ipad/Project-Cascadia && umask 022 && ./cascadia k93 flash --kdfu --no-link
```
iPad in iOS, unlocked, on USB directly. kloader runs over SSH; **press Home when the screen goes dark**;
then iBEC + 31 MB bundle are sent and Linux comes up in ~10 s.

- `--no-link`: the default asks for sudo to set a host address on the USB link. Instead a NetworkManager
  profile does it without sudo: `ipad2-usb` (host `10.93.0.1/24`, IPv6 link-local; created with
  `nmcli connection add type ethernet ifname enx029300000001 con-name ipad2-usb ipv4.method manual
  ipv4.addresses 10.93.0.1/24 ipv4.never-default yes ipv6.method link-local`). Without it NM drops
  the interface after a failed DHCP attempt and SSH says "Network is unreachable".
- SSH to Linux: `ssh ipad2-linux` = `root@fe80::93:ff:fe00:2%enx029300000001` (key from the build).
  No `sftp-server` → no `scp`; copy with `ssh ipad2-linux 'cat > /tmp/x' < x`.
- Serial root shell: `/dev/ttyACM0` (user is in `dialout`), works even when the network does not.
- Back to iOS: `reboot` in Linux (watchdog bite; iOS is back in 30–140 s).

### Building (after changes to Cascadia or its config)
`./cascadia k93 firmware | kernel | rootfs | build` — all in Docker as the calling user. Did not run
`./cascadia k93 setup`: it also installs NFS and changes the firewall, not needed for a RAM root.
`pyusb` came from Cascadia's pinned wheel (`lib/host.sh` `pylib_pyusb`, into `build/pylib`).

## Pitfalls hit

- **umask 002 breaks SSH into Linux**: the build creates `/root` group-writable and dropbear then
  refuses key login ("Permission denied (publickey)"). Build with `umask 022`; on a running system
  `chmod 755 /root` via the serial console.
- **Legacy iOS Kit replaces usbmuxd** with its own (root) instance; other tools then see nothing until
  `sudo killall usbmuxd` and a replug. Start it with `./restore.sh --disable-usbmuxd`.
- **`systemctl restart usbmuxd` right after `killall`** fails ("another instance is running"); replugging
  the iPad starts the system one.
- `ssh_config` `HostName` with a `%iface` scope needs `%%`.
