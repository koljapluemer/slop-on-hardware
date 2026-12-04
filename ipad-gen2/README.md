# iPad 2 (iPad2,1) — flashcard trainer on Linux

iPad 2 Wi-Fi, `iPad2,1` / K93AP / A1395 / MC769, Apple A5 (S5L8940X, 2× Cortex-A9), 512 MB.
Linux 6.12 from [Project Cascadia](https://github.com/rzxvx/Project-Cascadia) boots on it from its
jailbroken iOS 8.4.1, with the root filesystem in RAM. iOS stays installed; Linux `reboot` returns to it.

- `NOTES.md` — verified hardware facts, daily workflow, pitfalls
- `doc/bringup.md` — how the iPad got from stock iOS 9.3.5 to Linux (incl. dead ends)
- `doc/roadmap.md` — open work (porting the app)
- `hello/` — first program: draws to `/dev/fb0`, dots where touched, logs input devices and keys
- `workshop/` — **Bodo Replacement**, the makerspace parts finder (search a part, see its drawer on
  the cabinet wall). Its real data is gitignored; see `workshop/README.md`

Tools, IPSW and builds live outside the repo in `/data/ipad/` (Legacy-iOS-Kit, Project-Cascadia,
the 8.4.1 IPSW, logs).

```sh
# boot Linux (iPad in jailbroken iOS, unlocked, on USB; press Home when the screen goes dark)
cd /data/ipad/Project-Cascadia && umask 022 && ./cascadia k93 flash --kdfu --no-link

# hello world
cd hello && cargo build --release
ssh ipad2-linux 'cat > /tmp/hello && chmod +x /tmp/hello && /tmp/hello' \
    < target/armv7-unknown-linux-musleabihf/release/hello
```
