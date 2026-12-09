//! Charger mode: the bootloader starts us with `androidboot.mode=charger` when
//! the phone is off and USB/a charger is connected (also right after a
//! power-off on USB). The kernel then skips the touchscreen driver, so this is
//! a keys-only screen: battery level and cards due. Power starts the real app
//! (a normal reboot), other keys wake the screen, unplugging powers off.

use crate::app::{battery, clock_valid, local_hm, shut_down, unix_now, BG, FAINT, GREEN, MUTED, SURFACE, TEXT};
use crate::gfx::{Canvas, Fb, Fonts, Rgb, Wt, W};
use crate::input::*;
use crate::power::{self, Screen};
use crate::store::Store;
use std::time::{Duration, Instant};

/// Screen goes dark after this long without a key press.
const SHOW: Duration = Duration::from_secs(15);

pub fn is_charger_boot() -> bool {
    std::fs::read_to_string("/proc/cmdline").is_ok_and(|c| c.split(' ').any(|a| a == "androidboot.mode=charger"))
}

struct View {
    fonts: Fonts,
    cv: Canvas,
    /// (deck name, accent, cards due) — loaded once; due counts use the current time
    decks: Vec<(String, Rgb, Vec<i64>)>,
    sd_ok: bool,
}

impl View {
    fn text_c(&mut self, base: f32, s: &str, w: Wt, px: f32, c: Rgb) {
        let width = self.fonts.width(s, w, px);
        self.fonts.draw(&mut self.cv, ((W as f32 - width) / 2.0).round(), base, s, w, px, c);
    }

    fn render(&mut self, now: i64, (cap, charging): (Option<u32>, bool)) {
        self.cv.clear(BG);
        if clock_valid(now) {
            let (h, m) = local_hm(now);
            self.text_c(120.0, &format!("{h:02}:{m:02}"), Wt::SemiBold, 44.0, MUTED);
        }

        // battery
        let cap = cap.unwrap_or(0).min(100) as i32;
        let (bw, bh, bx, by) = (200, 340, (W - 200) / 2, 190);
        self.cv.rrect(bx + 64, by - 18, bw - 128, 24, 8.0, MUTED);
        self.cv.rrect(bx, by, bw, bh, 30.0, MUTED);
        self.cv.rrect(bx + 8, by + 8, bw - 16, bh - 16, 23.0, BG);
        let inner = bh - 32;
        let fill = (inner * cap / 100).max(12);
        self.cv.rrect(bx + 16, by + 16 + inner - fill, bw - 32, fill, 16.0, if charging { GREEN } else { TEXT });
        self.text_c(by as f32 + bh as f32 + 96.0, &format!("{cap}%"), Wt::Bold, 80.0, TEXT);
        let status = if cap >= 100 { "Fully charged" } else if charging { "Charging" } else { "Not charging" };
        self.text_c(by as f32 + bh as f32 + 140.0, status, Wt::Regular, 24.0, MUTED);

        // cards due
        let top = 720;
        self.cv.rrect(20, top, W - 40, 150, 22.0, SURFACE);
        if self.sd_ok {
            let n = self.decks.len() as i32;
            for k in 0..self.decks.len() {
                let (name, accent, dues) = &self.decks[k];
                let (name, accent) = (name.clone(), *accent);
                let due = dues.iter().filter(|&&d| d <= now).count();
                let cx = (20 + (W - 40) * (2 * k as i32 + 1) / (2 * n)) as f32;
                let v = due.to_string();
                let vw = self.fonts.width(&v, Wt::Bold, 34.0);
                self.fonts.draw(&mut self.cv, (cx - vw / 2.0).round(), top as f32 + 66.0, &v, Wt::Bold, 34.0,
                                if due > 0 { accent } else { TEXT });
                let nw = self.fonts.width(&name, Wt::SemiBold, 15.0);
                self.fonts.draw(&mut self.cv, (cx - nw / 2.0).round(), top as f32 + 96.0, &name, Wt::SemiBold, 15.0, MUTED);
            }
            self.text_c(top as f32 + 132.0, "cards due", Wt::Regular, 16.0, FAINT);
        } else {
            self.text_c(top as f32 + 84.0, "no SD card", Wt::Regular, 22.0, MUTED);
        }
        self.text_c(946.0, "Power: start  ·  unplug: off", Wt::Regular, 16.0, FAINT);
    }
}

pub fn run(mut fb: Option<Fb>) -> ! {
    crate::log("charger mode");
    let mut input = Input::open();
    let mut screen = Screen::new();
    let mut store = Store::open();
    let st = store.replay();
    let decks = store.decks()
        .into_iter()
        .map(|d| (d.name, d.accent, d.cards.iter().filter_map(|c| st.get(&c.id)).map(|s| s.due).collect()))
        .collect();
    let mut v = View { fonts: Fonts::load(&store.fonts_dir()), cv: Canvas::new(), decks, sd_ok: store.ok };
    drop(store);
    let mut last_key = Instant::now();
    let mut drawn: Option<Instant> = None; // redraw every 20 s: clock and battery move
    loop {
        if screen.on && drawn.map_or(true, |t| t.elapsed() >= Duration::from_secs(20)) {
            v.render(unix_now(), battery());
            if let Some(fb) = fb.as_mut() {
                fb.blit(&v.cv);
            }
            drawn = Some(Instant::now());
        }
        // short timeout: notice unplugging quickly, and refresh the battery level
        for ev in input.poll(2000) {
            match ev {
                Ev::Key(KEY_POWER) => {
                    crate::log("charger mode: Power -> normal boot");
                    v.cv.clear(BG);
                    v.text_c(500.0, "Starting...", Wt::SemiBold, 28.0, MUTED);
                    if let Some(fb) = fb.as_mut() {
                        fb.blit(&v.cv);
                    }
                    crate::reboot("");
                }
                Ev::Key(_) => {
                    last_key = Instant::now();
                    if !screen.on {
                        screen.on();
                    }
                    drawn = None;
                }
                _ => {}
            }
        }
        if !power::external_power() {
            shut_down(&mut v.cv, fb.as_mut(), "charger unplugged");
        }
        if screen.on && last_key.elapsed() >= SHOW {
            screen.off();
        }
    }
}

/// Host preview, like app.rs: `PREVIEW_DIR=... cargo test --target x86_64-unknown-linux-gnu -- --ignored`
#[cfg(test)]
mod preview {
    use super::*;

    #[test]
    #[ignore]
    fn charger_preview() {
        let now = 1_796_070_116;
        let dir = crate::store::fixture();
        let decks = crate::deck::load(&dir.join("decks")).into_iter()
            .zip([vec![now - 5; 12], vec![], vec![now - 1; 3], vec![now + 99; 7], vec![now - 9; 40], vec![]])
            .map(|(d, due)| (d.name, d.accent, due)).collect();
        let mut v = View { fonts: Fonts::load(&dir.join("fonts")), cv: Canvas::new(), decks, sd_ok: true };
        v.render(now, (Some(73), true));
        let dir = std::env::var("PREVIEW_DIR").unwrap();
        let raw: Vec<u8> = v.cv.px.iter().flat_map(|p| [p.0, p.1, p.2]).collect();
        std::fs::write(format!("{dir}/6-charger.rgb"), raw).unwrap();
    }
}
