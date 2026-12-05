//! Charger mode. With the phone off, plugging in any power makes LK boot the `boot` partition
//! in "kernel power-off charging" mode (boot_reason=1, /sys/class/BOOT/BOOT/boot/boot_mode = 8;
//! 9 is the low-battery variant), where Android would show its charging animation. We show a
//! quiet keys-only screen instead (no 3D): battery level and cards due. The screen goes dark
//! after 15 s; any key wakes it; Power on a lit screen starts the app (normal reboot);
//! unplugging powers off. Adapted from the J2's charger.rs.
use crate::fsrs::CardState;
use crate::input::{Ev, Input, KEY_POWER};
use crate::ui::{self, Fonts, Wt};
use brain3d::{Fb, W};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const SHOW: Duration = Duration::from_secs(15);
const BG: u32 = 0x15171c;
const TEXT: u32 = 0xf1f3f6;
const MUTED: u32 = 0x9aa0aa;
const TRACK: u32 = 0x2a2e36;
const GREEN: u32 = 0x3fbf6a;

pub fn is_charger_boot() -> bool {
    std::fs::read_to_string("/sys/class/BOOT/BOOT/boot/boot_mode").is_ok_and(|m| matches!(m.trim(), "8" | "9"))
}

fn external_power() -> bool {
    ["usb", "ac"].iter().any(|s| std::fs::read_to_string(format!("/sys/class/power_supply/{s}/online")).is_ok_and(|v| v.trim() == "1"))
}

fn centred(f: &mut Fonts, img: &mut [u32], base: f32, s: &str, w: Wt, px: f32, c: u32) {
    let tw = f.width(s, w, px);
    f.draw(img, (W as f32 - tw) / 2., base, s, w, px, c, 1.);
}

fn render(f: &mut Fonts, img: &mut [u32], cards: &HashMap<String, CardState>) {
    img.fill(BG);
    let cap = crate::battery();
    let full = std::fs::read_to_string("/sys/class/power_supply/battery/status").is_ok_and(|s| s.trim() == "Full");
    centred(f, img, 400., &cap.map_or("?".into(), |c| format!("{c}%")), Wt::Bold, 96., TEXT);
    let (bx, by, bw, bh) = (W as i32 / 2 - 110, 432, 220, 14);
    ui::rrect(img, bx, by, bw, bh, 7., TRACK, 1.);
    let fill = (bw as f32 * cap.unwrap_or(0) as f32 / 100.) as i32;
    if fill > 0 {
        ui::rrect(img, bx, by, fill.max(bh), bh, 7., GREEN, 1.);
    }
    centred(f, img, 490., if full { "Charged" } else { "Charging" }, Wt::SemiBold, 24., MUTED);
    let now = crate::unix_now();
    let due = cards.values().filter(|c| c.due <= now).count();
    if !cards.is_empty() {
        centred(f, img, 560., &format!("{due} due · {} learned", cards.len()), Wt::Regular, 20., MUTED);
    }
    centred(f, img, 790., "Press Power to start", Wt::Regular, 20., MUTED);
}

pub fn run() -> ! {
    crate::log("charger mode");
    let mut fb = Fb::open().expect("fb0");
    let mut fonts = Fonts::load();
    let cards = crate::store::Store::open(None).load();
    let mut input = Input::open();
    crate::fb_sleep_handshake();
    crate::set_screen(&mut fb, true);
    let mut img = vec![0u32; W * brain3d::H];
    let mut on = true;
    let mut shown = Instant::now();
    let mut drawn = Instant::now() - Duration::from_secs(60);
    loop {
        if on && drawn.elapsed() >= Duration::from_secs(10) {
            render(&mut fonts, &mut img, &cards);
            fb.show(&img);
            drawn = Instant::now();
        }
        for ev in input.poll(2000) {
            match ev {
                Ev::Key(KEY_POWER) if on => {
                    crate::log("charger: Power, starting the app");
                    crate::set_screen(&mut fb, false);
                    unsafe {
                        libc::sync();
                        libc::reboot(libc::RB_AUTOBOOT);
                    }
                }
                Ev::Key(_) => {
                    if !on {
                        on = true;
                        drawn = Instant::now() - Duration::from_secs(60);
                        crate::set_screen(&mut fb, true);
                    }
                    shown = Instant::now();
                }
                _ => {}
            }
        }
        if !external_power() {
            crate::power_off(&mut fb);
        }
        if on && shown.elapsed() >= SHOW {
            on = false;
            crate::set_screen(&mut fb, false);
        }
    }
}
