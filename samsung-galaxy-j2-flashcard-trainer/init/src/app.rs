//! The flashcard app: one screen, five decks, FSRS scheduling, guest mode.
//!
//! Keys: Vol +/- switch language · Recents toggles guest mode · Home reveals ·
//! Power toggles the screen (also turns off after IDLE_OFF without input);
//! holding Power, or OFF_AFTER with the screen off, powers the phone off.

use crate::deck::{self, Deck};
use crate::fsrs::{self, CardState};
use crate::gfx::{Canvas, Fb, Fonts, Rgb, Wt, W};
use crate::input::*;
use crate::power::{self, Screen};
use crate::store::Store;
use std::collections::HashMap;
use std::fs;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const BG: Rgb = Rgb::hex(0x0B0C10);
pub(crate) const SURFACE: Rgb = Rgb::hex(0x17191F);
const SURFACE_HI: Rgb = Rgb::hex(0x23262E);
pub(crate) const TEXT: Rgb = Rgb::hex(0xEDEEF0);
pub(crate) const MUTED: Rgb = Rgb::hex(0x8B8D98);
pub(crate) const FAINT: Rgb = Rgb::hex(0x4F525B);
pub(crate) const RED: Rgb = Rgb::hex(0xE5484D);
pub(crate) const GREEN: Rgb = Rgb::hex(0x2F9E68);
const GUEST: Rgb = Rgb::hex(0xE93D82);
pub(crate) const WARN: Rgb = Rgb::hex(0xFFB224);
const WHITE: Rgb = Rgb::hex(0xFFFFFF);
pub(crate) const BLACK: Rgb = Rgb::hex(0x000000);

const IDLE_OFF: Duration = Duration::from_secs(90);
/// Screen off this long on battery -> full power-off (boot takes ~3 s). Not on
/// USB/charger: that would only bounce into charger mode, annoying while developing.
const OFF_AFTER: Duration = Duration::from_secs(10 * 60);
/// Holding Power this long powers off.
const POWER_HOLD: Duration = Duration::from_millis(1500);
/// Below this many due cards, new cards get mixed in (20% of picks).
const DUE_BACKLOG: usize = 20;
const DUE_SHARE_PCT: u64 = 80;
/// With nothing due and no new cards left, failed cards due within this
/// window are shown early instead of an empty screen.
const LEARN_AHEAD: i64 = 10 * 60;

// layout (540 x 960)
const STATS_Y: i32 = 124;
const CARD_Y: i32 = 232;
const CARD_H: i32 = 468;
const BTN_Y: i32 = 724;
const BTN_H: i32 = 140;
const PAD: i32 = 20;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Reveal,
    Wrong,
    Correct,
}

type States = HashMap<String, CardState>;

pub struct App {
    fonts: Fonts,
    cv: Canvas,
    decks: Vec<Deck>,
    cur: usize,
    saved: Vec<States>,
    guest: Option<Vec<States>>,
    store: Store,
    card: Option<usize>,
    last: Option<usize>,
    revealed: bool,
    rng: u64,
    buttons: Vec<(i32, i32, i32, i32, Act)>,
    pressed: Option<Act>,
    toast: Option<(String, Instant)>,
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

// ---- local time (Europe/Berlin: CET/CEST, EU DST rule) ----------------------
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Unix time of the last Sunday of `month`, 01:00 UTC.
fn last_sunday_0100(year: i64, month: i64) -> i64 {
    let last = days_from_civil(year, month + 1, 1) - 1;
    let weekday = (last + 4).rem_euclid(7); // 0 = Sunday
    (last - weekday) * 86_400 + 3_600
}

fn utc_offset(t: i64) -> i64 {
    let (y, _, _) = civil_from_days(t.div_euclid(86_400));
    if t >= last_sunday_0100(y, 3) && t < last_sunday_0100(y, 10) { 7_200 } else { 3_600 }
}

pub(crate) fn local_hm(t: i64) -> (i64, i64) {
    let l = (t + utc_offset(t)).rem_euclid(86_400);
    (l / 3600, l % 3600 / 60)
}

fn local_midnight(t: i64) -> i64 {
    let off = utc_offset(t);
    let l = t + off;
    l - l.rem_euclid(86_400) - off
}

pub(crate) fn clock_valid(t: i64) -> bool {
    civil_from_days(t.div_euclid(86_400)).0 >= 2025
}

fn fmt_span(secs: i64) -> String {
    let m = (secs + 59) / 60;
    match m {
        ..=1 => "1 min".into(),
        2..=59 => format!("{m} min"),
        60..=1439 => format!("{} h", (m + 30) / 60),
        _ => {
            let d = (secs + 43_200) / 86_400;
            match d {
                ..=1 => "1 day".into(),
                2..=60 => format!("{d} days"),
                61..=730 => format!("{} months", (d + 15) / 30),
                _ => format!("{} years", (d + 182) / 365),
            }
        }
    }
}

pub(crate) fn battery() -> (Option<u32>, bool) {
    let b = "/sys/class/power_supply/battery";
    let cap = fs::read_to_string(format!("{b}/capacity")).ok().and_then(|s| s.trim().parse().ok());
    let charging = fs::read_to_string(format!("{b}/status")).map_or(false, |s| s.trim() == "Charging" || s.trim() == "Full");
    (cap, charging)
}

fn on_color(c: Rgb) -> Rgb {
    if c.luma() > 150.0 { Rgb::hex(0x16120C) } else { WHITE }
}

fn is_cjk(s: &str) -> bool {
    s.chars().any(|c| c as u32 >= 0x2E80)
}

fn is_arabic(s: &str) -> bool {
    s.chars().any(crate::arabic::is_arabic)
}

impl App {
    fn new(now: i64) -> App {
        let store = Store::open();
        let decks = deck::all();
        let selected = store.selected_language();
        let cur = decks.iter().position(|d| Some(d.key) == selected.as_deref()).unwrap_or(0);
        let saved = decks.iter().map(|d| store.load(d.key)).collect();
        let mut app = App {
            fonts: Fonts::load(),
            cv: Canvas::new(),
            decks,
            cur,
            saved,
            guest: None,
            store,
            card: None,
            last: None,
            revealed: false,
            rng: (now as u64) ^ 0x9E37_79B9_7F4A_7C15,
            buttons: Vec::new(),
            pressed: None,
            toast: None,
        };
        app.pick(now);
        app
    }

    fn rand(&mut self) -> u64 {
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn states(&self) -> &States {
        match &self.guest {
            Some(g) => &g[self.cur],
            None => &self.saved[self.cur],
        }
    }

    fn states_mut(&mut self) -> &mut States {
        match &mut self.guest {
            Some(g) => &mut g[self.cur],
            None => &mut self.saved[self.cur],
        }
    }

    fn pick(&mut self, now: i64) {
        let roll = self.rand() % 100;
        let st = self.states();
        let (mut due, mut new, mut soon) = (Vec::new(), Vec::new(), Vec::new());
        for (i, c) in self.decks[self.cur].cards.iter().enumerate() {
            match st.get(c.target) {
                None => new.push(i),
                Some(s) if s.due <= now => due.push((s.due, i)),
                Some(s) if s.due <= now + LEARN_AHEAD => soon.push((s.due, i)),
                _ => {}
            }
        }
        due.sort();
        soon.sort();
        // most overdue first, but avoid repeating the card just answered
        let last = self.last;
        let first = |v: &[(i64, usize)]| {
            v.iter().map(|x| x.1).find(|&i| Some(i) != last).or(v.first().map(|x| x.1))
        };
        self.card = if due.len() >= DUE_BACKLOG || (!due.is_empty() && (new.is_empty() || roll < DUE_SHARE_PCT)) {
            first(&due)
        } else if let Some(&n) = new.first() {
            Some(n)
        } else {
            first(&soon)
        };
        self.revealed = false;
    }

    fn answer(&mut self, good: bool, now: i64) {
        let Some(i) = self.card else { return };
        let id = self.decks[self.cur].cards[i].target;
        let prev = self.states().get(id).copied();
        let next = fsrs::review(prev.as_ref(), good, now);
        self.states_mut().insert(id.to_string(), next);
        if self.guest.is_none() {
            let key = self.decks[self.cur].key;
            self.store.save(key, &self.saved[self.cur]);
            self.store.log(&format!("{now}\t{key}\t{id}\t{}\t{:.3}\t{:.3}", u8::from(good), next.s, next.d));
        }
        self.last = Some(i);
        self.pick(now);
    }

    fn act(&mut self, a: Act, now: i64) {
        match a {
            Act::Reveal if self.card.is_some() => self.revealed = true,
            Act::Wrong if self.revealed => self.answer(false, now),
            Act::Correct if self.revealed => self.answer(true, now),
            _ => {}
        }
    }

    fn switch(&mut self, dir: i32, now: i64) {
        let n = self.decks.len() as i32;
        self.cur = ((self.cur as i32 + dir).rem_euclid(n)) as usize;
        self.store.save_language(self.decks[self.cur].key);
        self.last = None;
        self.pick(now);
    }

    fn toggle_guest(&mut self, now: i64) {
        if self.guest.take().is_some() {
            self.toast("Guest mode off · guest progress discarded");
        } else {
            self.guest = Some(self.decks.iter().map(|_| States::new()).collect());
            self.toast("Guest mode on · progress is temporary");
        }
        self.last = None;
        self.pick(now);
    }

    fn toast(&mut self, s: &str) {
        self.toast = Some((s.to_string(), Instant::now()));
    }

    fn hit(&self, x: i32, y: i32) -> Option<Act> {
        self.buttons
            .iter()
            .find(|b| x >= b.0 && x < b.0 + b.2 && y >= b.1 && y < b.1 + b.3)
            .map(|b| b.4)
    }

    // ---- drawing helpers ----------------------------------------------------
    fn text(&mut self, x: f32, base: f32, s: &str, w: Wt, px: f32, c: Rgb) -> f32 {
        self.fonts.draw(&mut self.cv, x, base, s, w, px, c)
    }

    fn text_c(&mut self, cx: f32, base: f32, s: &str, w: Wt, px: f32, c: Rgb) {
        let width = self.fonts.width(s, w, px);
        self.fonts.draw(&mut self.cv, (cx - width / 2.0).round(), base, s, w, px, c);
    }

    fn text_r(&mut self, rx: f32, base: f32, s: &str, w: Wt, px: f32, c: Rgb) -> f32 {
        let width = self.fonts.width(s, w, px);
        self.fonts.draw(&mut self.cv, (rx - width).round(), base, s, w, px, c);
        width
    }

    /// Centered, auto-sized block of up to `max_lines` lines; returns the last baseline.
    fn block(&mut self, cy: f32, s: &str, w: Wt, max_px: f32, min_px: f32, max_lines: usize, c: Rgb) -> f32 {
        let (px, lines) = self.fonts.fit(s, w, max_px, min_px, (W - 2 * PAD - 56) as f32, max_lines);
        // Arabic with harakat needs room above and below the letters
        let lh = px * if is_arabic(s) { 1.5 } else { 1.18 };
        let n = lines.len() as f32;
        let mut base = cy - (n - 1.0) * lh / 2.0 + px * 0.36;
        for l in &lines {
            self.text_c(W as f32 / 2.0, base, l, w, px, c);
            base += lh;
        }
        base - lh
    }

    fn pill(&mut self, x: f32, cy: f32, s: &str, fg: Rgb, bg: Rgb) -> f32 {
        let tw = self.fonts.width(s, Wt::Bold, 15.0);
        let w = tw + 24.0;
        self.cv.rrect(x as i32, (cy - 14.0) as i32, w as i32, 28, 14.0, bg);
        self.text(x + 12.0, cy + 5.5, s, Wt::Bold, 15.0, fg);
        w
    }

    fn button(&mut self, x: i32, w: i32, color: Rgb, label: &str, sub: Option<&str>, act: Act) {
        let pressed = self.pressed == Some(act);
        let bg = if pressed { color.mix(BLACK, 0.28) } else { color };
        let fg = on_color(color);
        self.cv.rrect(x, BTN_Y, w, BTN_H, 34.0, bg);
        let cx = (x + w / 2) as f32;
        match sub {
            Some(sub) => {
                self.text_c(cx, (BTN_Y + 70) as f32, label, Wt::Bold, 36.0, fg);
                self.text_c(cx, (BTN_Y + 106) as f32, sub, Wt::SemiBold, 19.0, fg.mix(bg, 0.3));
            }
            None => self.text_c(cx, (BTN_Y + 83) as f32, label, Wt::Bold, 36.0, fg),
        }
        self.buttons.push((x, BTN_Y, w, BTN_H, act));
    }

    // ---- the screen ---------------------------------------------------------
    fn render(&mut self, now: i64) {
        let accent = self.decks[self.cur].accent;
        let (name, native) = (self.decks[self.cur].name, self.decks[self.cur].native);
        let total = self.decks[self.cur].cards.len();
        self.cv.clear(BG);
        self.buttons.clear();

        // header: language + position dots, subtitle, guest badge
        self.cv.circle(40.0, 52.0, 9.0, accent);
        let w = self.text(62.0, 64.0, name, Wt::Bold, 36.0, TEXT);
        self.text(62.0 + w + 14.0, 63.0, native, Wt::Regular, 24.0, MUTED);
        let n = self.decks.len();
        for k in 0..n {
            let cx = (W - 40 - (n - 1 - k) as i32 * 20) as f32;
            if k == self.cur {
                self.cv.circle(cx, 52.0, 6.0, accent);
            } else {
                self.cv.circle(cx, 52.0, 4.0, FAINT);
            }
        }
        let midnight = local_midnight(now);
        let st = self.states();
        let seen = st.len();
        let due = st.values().filter(|s| s.due <= now).count();
        let today = st.values().filter(|s| s.last >= midnight).count();
        let new = total - self.decks[self.cur].cards.iter().filter(|c| st.contains_key(c.target)).count();
        self.text(62.0, 96.0, &format!("{seen} of {total} words seen"), Wt::Regular, 18.0, MUTED);
        if self.guest.is_some() {
            let tw = self.fonts.width("GUEST", Wt::Bold, 15.0) + 24.0;
            self.pill(W as f32 - 32.0 - tw, 90.0, "GUEST", GUEST, GUEST.mix(BG, 0.78));
        }

        // stats panel with progress bar
        self.cv.rrect(PAD, STATS_Y, W - 2 * PAD, 92, 22.0, SURFACE);
        let cols = [("DUE", due, if due > 0 { accent } else { TEXT }), ("NEW", new, TEXT), ("TODAY", today, TEXT)];
        for (k, (label, v, c)) in cols.into_iter().enumerate() {
            let cx = (PAD + (W - 2 * PAD) * (2 * k as i32 + 1) / 6) as f32;
            self.text_c(cx, (STATS_Y + 46) as f32, &v.to_string(), Wt::Bold, 32.0, c);
            self.text_c(cx, (STATS_Y + 72) as f32, label, Wt::SemiBold, 14.0, MUTED);
        }
        let bar_w = W - 2 * PAD - 44;
        self.cv.rrect(PAD + 22, STATS_Y + 82, bar_w, 4, 2.0, SURFACE_HI);
        if seen > 0 {
            self.cv.rrect(PAD + 22, STATS_Y + 82, (bar_w as usize * seen / total).max(4) as i32, 4, 2.0, accent);
        }

        // card
        self.cv.rrect(PAD, CARD_Y, W - 2 * PAD, CARD_H, 30.0, SURFACE);
        match self.card {
            Some(i) => self.render_card(i, now, accent),
            None => self.render_done(now),
        }

        // footer: clock · storage · battery, then hints / toast
        let fy = 912.0;
        if clock_valid(now) {
            let (h, m) = local_hm(now);
            self.text(32.0, fy, &format!("{h:02}:{m:02}"), Wt::SemiBold, 22.0, TEXT);
        } else {
            self.text(32.0, fy, "clock not set", Wt::SemiBold, 20.0, WARN);
        }
        let (dot, label) = if self.guest.is_some() {
            (GUEST, "guest · not saved")
        } else if self.store.ok {
            (GREEN, "saved to SD")
        } else {
            (WARN, "no SD card · not saving")
        };
        let lw = self.fonts.width(label, Wt::Regular, 18.0);
        let lx = (W as f32 - lw) / 2.0 + 8.0;
        self.cv.circle(lx - 14.0, fy - 6.0, 4.5, dot);
        self.text(lx, fy, label, Wt::Regular, 18.0, MUTED);
        let (cap, charging) = battery();
        if let Some(cap) = cap {
            let tw = self.text_r(W as f32 - 32.0, fy, &format!("{cap}%"), Wt::SemiBold, 20.0, TEXT);
            let bx = W - 32 - tw as i32 - 46;
            let by = fy as i32 - 16;
            let fill = if charging { GREEN } else if cap <= 15 { RED } else { TEXT };
            self.cv.rrect(bx, by, 34, 18, 5.0, MUTED);
            self.cv.rrect(bx + 2, by + 2, 30, 14, 3.5, BG);
            self.cv.rrect(bx + 4, by + 4, (26 * cap as i32 / 100).max(2), 10, 2.0, fill);
            self.cv.rect(bx + 35, by + 6, 3, 6, MUTED);
        }
        match &self.toast {
            Some((t, at)) if at.elapsed() < Duration::from_millis(2800) => {
                let t = t.clone();
                self.text_c(W as f32 / 2.0, 946.0, &t, Wt::SemiBold, 17.0, TEXT);
            }
            _ => self.text_c(W as f32 / 2.0, 946.0, "Vol ± language  ·  Recents guest  ·  hold Power: off",
                             Wt::Regular, 16.0, FAINT),
        }
    }

    fn render_card(&mut self, i: usize, now: i64, accent: Rgb) {
        let (target, trans, english) = {
            let c = &self.decks[self.cur].cards[i];
            (c.target, c.trans, c.english)
        };
        let prev = self.states().get(target).copied();
        let (tag, tag_c) = match prev {
            None => ("NEW", accent),
            Some(p) if p.due > p.last && p.due - p.last <= fsrs::RELEARN_SECS => ("AGAIN", RED),
            Some(_) => ("REVIEW", MUTED),
        };
        self.pill((PAD + 22) as f32, (CARD_Y + 36) as f32, tag, tag_c, tag_c.mix(SURFACE, 0.8));
        if let Some(p) = prev {
            let plural = |n: u32, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
            let s = if p.lapses > 0 {
                format!("{} · {}", plural(p.reps, "review"), plural(p.lapses, "lapse"))
            } else {
                plural(p.reps, "review")
            };
            self.text_r((W - PAD - 24) as f32, (CARD_Y + 42) as f32, &s, Wt::Regular, 16.0, MUTED);
        }

        // target word, transcription
        // Arabic lines are tall (harakat): shrink to one line rather than wrap
        let (max_px, min_px, lines, wt) = if is_cjk(target) {
            (124.0, 34.0, 2, Wt::Regular)
        } else if is_arabic(target) {
            (84.0, 44.0, 1, Wt::Regular)
        } else {
            (78.0, 34.0, 2, Wt::SemiBold)
        };
        let last = self.block((CARD_Y + 170) as f32, target, wt, max_px, min_px, lines, TEXT);
        if !trans.is_empty() {
            self.text_c(W as f32 / 2.0, last + 54.0, trans, Wt::Regular, 30.0, accent.mix(TEXT, 0.35));
        }

        // divider + answer
        let dy = CARD_Y + 318;
        self.cv.rect(PAD + 60, dy, W - 2 * PAD - 120, 2, SURFACE_HI);
        if self.revealed {
            self.block((dy + 74) as f32, english, Wt::SemiBold, 42.0, 24.0, 2, TEXT);
        } else {
            self.text_c(W as f32 / 2.0, (dy + 82) as f32, "tap to reveal", Wt::Regular, 22.0, FAINT);
            self.buttons.push((PAD, CARD_Y, W - 2 * PAD, CARD_H, Act::Reveal));
        }

        // buttons
        if self.revealed {
            let wrong = fsrs::review(prev.as_ref(), false, now).due - now;
            let right = fsrs::review(prev.as_ref(), true, now).due - now;
            let bw = (W - 2 * PAD - 16) / 2;
            self.button(PAD, bw, RED, "Wrong", Some(&format!("again in {}", fmt_span(wrong))), Act::Wrong);
            self.button(PAD + bw + 16, bw, GREEN, "Correct", Some(&format!("next in {}", fmt_span(right))), Act::Correct);
        } else {
            self.button(PAD, W - 2 * PAD, accent, "Show answer", None, Act::Reveal);
        }
    }

    fn render_done(&mut self, now: i64) {
        let next = self.states().values().map(|s| s.due).filter(|&d| d > now).min();
        let cy = (CARD_Y + CARD_H / 2) as f32;
        self.text_c(W as f32 / 2.0, cy - 10.0, "All done", Wt::Bold, 52.0, TEXT);
        let sub = match next {
            Some(d) => format!("next review in {}", fmt_span(d - now)),
            None => "no cards in this deck".into(),
        };
        self.text_c(W as f32 / 2.0, cy + 40.0, &sub, Wt::Regular, 22.0, MUTED);
        self.text_c(W as f32 / 2.0, (BTN_Y + 80) as f32, "Vol ± for another language", Wt::Regular, 20.0, FAINT);
    }
}

/// `/init bench` (from the shell): time the startup work done before the first frame.
pub fn bench() {
    if std::env::args().any(|a| a == "faces") {
        println!("per face (serial): {:?}", Fonts::bench());
    }
    let t = Instant::now();
    let mut app = App::new(unix_now());
    let a = t.elapsed();
    app.render(unix_now());
    let b = t.elapsed();
    app.render(unix_now());
    println!("App::new {a:?}, first render {:?} (total {b:?}), second render {:?}", b - a, t.elapsed() - b);
}

/// Build the app (decks, SD card; fonts parse on their own threads) on another thread while
/// init carries on bringing up the framebuffer; `run` takes the handle.
pub fn prepare() -> JoinHandle<App> {
    std::thread::spawn(|| App::new(unix_now()))
}

pub fn run(mut fb: Option<Fb>, app: JoinHandle<App>) -> ! {
    let mut input = Input::open();
    let mut screen = Screen::new();
    let mut app = app.join().expect("app init");
    let mut last_input = Instant::now();
    let mut dirty = true;
    let mut drawn_minute = -1;
    let mut toast_shown = false;
    let mut power_down: Option<Instant> = None;
    crate::log(&format!("app up, store ok: {}", app.store.ok));
    loop {
        let now = unix_now();
        if screen.on {
            let minute = now / 60;
            let toast_live = app.toast.as_ref().is_some_and(|t| t.1.elapsed() < Duration::from_millis(2800));
            if dirty || minute != drawn_minute || toast_shown != toast_live {
                if app.card.is_none() {
                    app.pick(now); // cards may have become due
                }
                app.render(now);
                if let Some(fb) = fb.as_mut() {
                    fb.blit(&app.cv);
                }
                if drawn_minute < 0 {
                    crate::log("first frame");
                }
                dirty = false;
                drawn_minute = minute;
                toast_shown = toast_live;
            }
        }
        let to_hold = power_down.map_or(i64::MAX, |t| POWER_HOLD.saturating_sub(t.elapsed()).as_millis() as i64);
        let timeout = if screen.on {
            let to_minute = (60 - now % 60) * 1000;
            let to_idle = IDLE_OFF.saturating_sub(last_input.elapsed()).as_millis() as i64;
            let to_toast = if toast_shown { 300 } else { i64::MAX };
            to_minute.min(to_idle).min(to_toast).min(to_hold).max(20) as i32
        } else {
            // recheck periodically: the charger may get unplugged while we wait
            let to_off = OFF_AFTER.saturating_sub(screen.off_since.elapsed()).as_millis() as i64;
            to_off.min(30_000).min(to_hold).max(20) as i32
        };
        let evs = input.poll(timeout);
        let now = unix_now();
        for ev in evs {
            match ev {
                // short press toggles the screen on release; a long one is handled below
                Ev::Key(KEY_POWER) => power_down = Some(Instant::now()),
                Ev::KeyUp(KEY_POWER) => {
                    if power_down.take().is_some() {
                        if screen.on {
                            screen.off();
                        } else {
                            screen.on();
                        }
                    }
                }
                Ev::KeyUp(_) => {}
                _ if !screen.on => continue,
                Ev::Key(KEY_VOLUP) => app.switch(1, now),
                Ev::Key(KEY_VOLDOWN) => app.switch(-1, now),
                Ev::Key(KEY_RECENTS) => {
                    app.toggle_guest(now);
                    input.led(app.guest.is_some());
                }
                Ev::Key(KEY_HOME) => app.act(Act::Reveal, now),
                Ev::Key(_) => {}
                Ev::Down(x, y) => app.pressed = app.hit(x, y),
                Ev::Move(x, y) => {
                    if app.pressed.is_some() && app.hit(x, y) != app.pressed {
                        app.pressed = None;
                    }
                }
                Ev::Up(x, y) => {
                    if let Some(a) = app.pressed.take() {
                        if app.hit(x, y) == Some(a) {
                            app.act(a, now);
                        }
                    }
                }
            }
            last_input = Instant::now();
            dirty = true;
        }
        // On USB/charger the phone comes straight back up in charger mode (see charger.rs).
        if power_down.is_some_and(|t| t.elapsed() >= POWER_HOLD) {
            shut_down(&mut app.cv, fb.as_mut(), "hold Power");
        }
        if screen.on && last_input.elapsed() >= IDLE_OFF {
            screen.off();
        }
        if !screen.on && screen.off_since.elapsed() >= OFF_AFTER && !power::external_power() {
            shut_down(&mut app.cv, fb.as_mut(), "screen off timeout");
        }
    }
}

/// State is already on the SD card (written after every answer); guest-mode
/// progress is dropped by design.
pub(crate) fn shut_down(cv: &mut Canvas, fb: Option<&mut Fb>, why: &str) -> ! {
    crate::log(&format!("powering off ({why})"));
    cv.clear(BLACK);
    if let Some(fb) = fb {
        fb.blit(cv);
    }
    let _ = fs::write("/sys/class/backlight/panel/brightness", "0");
    crate::poweroff()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn berlin_time() {
        // 2026-11-30 20:21:56 UTC = 21:21 CET
        assert_eq!(local_hm(1_796_070_116), (21, 21));
        // 2026-07-01 12:00 UTC = 14:00 CEST
        let t = days_from_civil(2026, 7, 1) * 86_400 + 12 * 3600;
        assert_eq!(local_hm(t), (14, 0));
        assert_eq!(civil_from_days(days_from_civil(2026, 3, 29)), (2026, 3, 29));
        // DST 2026 starts Sun 29 Mar 01:00 UTC
        assert_eq!(last_sunday_0100(2026, 3), days_from_civil(2026, 3, 29) * 86_400 + 3600);
        assert_eq!(local_midnight(1_796_070_116), days_from_civil(2026, 11, 30) * 86_400 - 3600);
    }

    #[test]
    fn spans() {
        assert_eq!(fmt_span(60), "1 min");
        assert_eq!(fmt_span(3 * 86_400), "3 days");
        assert_eq!(fmt_span(5 * 3600), "5 h");
    }
}

/// Renders sample screens to $PREVIEW_DIR/*.rgb (540x960 raw RGB) on the host:
/// `PREVIEW_DIR=/tmp/x cargo test --target x86_64-unknown-linux-gnu -- --ignored previews`
#[cfg(test)]
mod preview {
    use super::*;

    fn dump(app: &mut App, now: i64, name: &str) {
        app.render(now);
        let dir = std::env::var("PREVIEW_DIR").unwrap();
        let raw: Vec<u8> = app.cv.px.iter().flat_map(|p| [p.0, p.1, p.2]).collect();
        std::fs::write(format!("{dir}/{name}.rgb"), raw).unwrap();
    }

    #[test]
    #[ignore]
    fn previews() {
        let now = 1_796_070_116;
        let mut app = App::new(now);
        app.store.ok = true;
        app.cur = 0;
        app.pick(now);
        dump(&mut app, now, "1-mandarin-new");
        app.act(Act::Reveal, now);
        dump(&mut app, now, "2-mandarin-revealed");
        // some history: answer a few cards, then look at a review card in Russian
        app.cur = 3;
        for k in 0..6 {
            app.pick(now);
            app.revealed = true;
            app.answer(k % 3 != 0, now - 5 * 86_400);
        }
        app.pick(now);
        app.revealed = true;
        app.pressed = Some(Act::Correct);
        dump(&mut app, now, "3-russian-revealed-pressed");
        app.pressed = None;
        app.cur = 1;
        app.toggle_guest(now);
        dump(&mut app, now, "4-vietnamese-guest");
        app.toggle_guest(now);
        app.cur = 2;
        for c in &app.decks[2].cards {
            let s = fsrs::review(None, true, now);
            app.saved[2].insert(c.target.to_string(), s);
        }
        app.store.ok = false;
        app.pick(now);
        dump(&mut app, now, "5-italian-done-nosd");
        app.store.ok = true;
        app.cur = 4;
        for (k, i) in [0, 3, 6, 22, 14, 17, 75].into_iter().enumerate() {
            app.card = Some(i);
            app.revealed = k % 2 == 1;
            dump(&mut app, now, &format!("7-levantine-{k}"));
        }
    }
}
