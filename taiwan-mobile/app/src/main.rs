//! x5brain: theadoc's brain-atlas dual-choice flow on the ZTE Amazing X5, run by x5init.
//!
//! The target region glows orange in the slowly spinning glass brain; "Which structure is
//! highlighted?"; two answer cards (the answer and one random distractor). Only the first pick is
//! graded (FSRS, two ratings); a wrong pick greys out its card, the right one turns green and the
//! next question follows 0.7 s later.
//!
//!   app <brain.bin>                                  on the phone (fb0, input, intsd)
//!   app <brain.bin> --ppm out.ppm [--target ID] [--state new|wrong|correct] [--angle DEG]
//!
//! Keys: Power short = screen off/on, Power held 3 s = power off.
//! Booted for charging (plugged in while off): see charger.rs.
#[global_allocator]
static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

mod charger;
mod fsrs;
mod input;
mod sched;
mod store;
mod ui;

use brain3d::{Atlas, Camera, Fb, Renderer, Scene, CORRECT, W};
use fsrs::CardState;
use input::{Ev, Input, KEY_POWER};
use sched::Rng;
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use ui::{Fonts, Wt};

/// Spin, radians per second: one turn in ~25 s.
const SPIN_RAD_PER_S: f32 = 0.25;
const ADVANCE: Duration = Duration::from_millis(700);
const FRAME: Duration = Duration::from_millis(50);
const IDLE_OFF: Duration = Duration::from_secs(180);
const POWER_HOLD: Duration = Duration::from_secs(3);
const BACKLIGHT: &str = "/sys/class/leds/lcd-backlight/brightness";
const BRIGHTNESS: &str = "160";
/// Before this the RTC has not been set (it comes up in 2015).
const CLOCK_OK: i64 = 1_767_225_600; // 2026-01-01

/// Where the brain's centre sits on screen, above the answers.
const STAGE: (f32, f32) = (W as f32 / 2., 318.);
const ASK_Y: i32 = 606;
const CARD_Y: i32 = 652;
const CARD_H: i32 = 150;
const CARD_W: i32 = 222;
const GAP: i32 = 12;

// theadoc activity.css
const PANEL: u32 = 0xfffdf8;
const ACCENT: u32 = 0x9a4a1f;
const GREEN: u32 = 0x2f8a48;
const GREEN_BG: u32 = 0xeef7ef;
const WRONG_BG: u32 = 0x3b3f47; // the web's dark-stage `button.wrong`
const WRONG_FG: u32 = 0x9aa0aa;
const LEGEND: u32 = 0xc9ced6;

pub fn log(msg: &str) {
    use std::io::Write;
    eprintln!("x5brain: {msg}");
    if let Ok(mut k) = std::fs::OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = writeln!(k, "x5brain: {msg}");
    }
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn battery() -> Option<u32> {
    std::fs::read_to_string("/sys/class/power_supply/battery/capacity").ok()?.trim().parse().ok()
}

#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Open,
    Wrong,
    Right,
}

struct Question {
    target: usize,
    options: [usize; 2],
    state: [Pick; 2],
    graded: bool,
    solved: Option<Instant>,
    scene: Scene,
    started: Instant,
    /// Laid-out labels: (px, lines) per card.
    labels: [(f32, Vec<String>); 2],
}

fn card_x(i: usize) -> i32 {
    (W as i32 - 2 * CARD_W - GAP) / 2 + i as i32 * (CARD_W + GAP)
}

struct App {
    atlas: Atlas,
    order: Vec<usize>,
    cards: HashMap<usize, CardState>,
    store: store::Store,
    fonts: Fonts,
    rng: Rng,
    recent: Vec<usize>,
    q: Question,
}

impl App {
    fn question(atlas: &Atlas, fonts: &mut Fonts, rng: &mut Rng, target: usize) -> Question {
        let d = sched::distractor(atlas.regions.len(), target, |a, b| atlas.related(a, b), rng.next());
        let options = if rng.next() & 1 == 0 { [target, d] } else { [d, target] };
        let labels = options.map(|o| fonts.fit(&atlas.regions[o].label, Wt::Bold, 25., 17., (CARD_W - 28) as f32, 4));
        Question {
            target,
            options,
            state: [Pick::Open; 2],
            graded: false,
            solved: None,
            scene: Scene::question(atlas, target),
            started: Instant::now(),
            labels,
        }
    }

    fn next(&mut self) {
        let t = sched::pick(&self.order, &self.cards, &self.recent, unix_now(), self.rng.f32());
        self.recent.insert(0, t);
        self.recent.truncate(sched::RECENT);
        self.q = App::question(&self.atlas, &mut self.fonts, &mut self.rng, t);
        let r = &self.atlas.regions[t];
        log(&format!("ask {} (vs {})", r.id, self.atlas.regions[self.q.options.iter().copied().find(|&o| o != t).unwrap()].id));
    }

    fn pick(&mut self, i: usize) {
        if self.q.solved.is_some() || self.q.state[i] != Pick::Open {
            return;
        }
        let right = self.q.options[i] == self.q.target;
        if !self.q.graded {
            self.q.graded = true;
            let now = unix_now();
            let t = self.q.target;
            let c = fsrs::review(self.cards.get(&t), right, now);
            self.cards.insert(t, c);
            let by_id: HashMap<String, CardState> =
                self.cards.iter().map(|(&r, c)| (self.atlas.regions[r].id.clone(), *c)).collect();
            self.store.save(&by_id);
            self.store.log(&format!("{now}\t{}\t{}\t{}", self.atlas.regions[t].id, right as u8, self.atlas.regions[self.q.options[i]].id));
        }
        if right {
            self.q.state[i] = Pick::Right;
            self.q.solved = Some(Instant::now());
            self.q.scene.set_target_color(CORRECT);
        } else {
            self.q.state[i] = Pick::Wrong;
        }
    }

    fn hit(x: i32, y: i32) -> Option<usize> {
        (0..2).find(|&i| x >= card_x(i) && x < card_x(i) + CARD_W && y >= CARD_Y && y < CARD_Y + CARD_H)
    }

    /// Status line, question and the two answer cards over the rendered stage.
    fn overlay(&mut self, img: &mut [u32]) {
        let f = &mut self.fonts;
        let now = unix_now();
        let due = self.cards.values().filter(|c| c.due <= now).count();
        let mut status = format!("{due} due · {} learned", self.cards.len());
        if now < CLOCK_OK {
            status.push_str(" · clock not set");
        }
        f.draw(img, 16., 34., &status, Wt::Regular, 16., LEGEND, 1.);
        if let Some(b) = battery() {
            let s = format!("{b}%");
            let w = f.width(&s, Wt::Regular, 16.);
            f.draw(img, W as f32 - 16. - w, 34., &s, Wt::Regular, 16., LEGEND, 1.);
        }
        if !self.store.ok {
            f.draw(img, 16., 58., "progress is not being saved", Wt::Regular, 16., 0xff8a3d, 1.);
        }

        let ask = "Which structure is highlighted?";
        let px = 19.;
        let tw = f.width(ask, Wt::SemiBold, px);
        let (pw, ph) = (tw as i32 + 32, 40);
        ui::rrect(img, (W as i32 - pw) / 2, ASK_Y - ph / 2, pw, ph, 20., 0, 0.73);
        let cap = f.cap_height(Wt::SemiBold, px);
        f.draw(img, (W as f32 - tw) / 2., ASK_Y as f32 + cap / 2., ask, Wt::SemiBold, px, 0xf1f3f6, 1.);

        for i in 0..2 {
            let (x, y) = (card_x(i), CARD_Y);
            let (bg, border, fg, alpha) = match self.q.state[i] {
                Pick::Open => (PANEL, PANEL, ACCENT, 1.),
                Pick::Wrong => (WRONG_BG, WRONG_BG, WRONG_FG, 1.),
                Pick::Right => (GREEN_BG, GREEN, GREEN, 1.),
            };
            ui::rrect(img, x, y, CARD_W, CARD_H, 14., border, alpha);
            if border != bg {
                ui::rrect(img, x + 3, y + 3, CARD_W - 6, CARD_H - 6, 11., bg, alpha);
            }
            let (px, lines) = &self.q.labels[i];
            let lh = px * 1.22;
            let cap = f.cap_height(Wt::Bold, *px);
            let top = y as f32 + (CARD_H as f32 - (lines.len() as f32 - 1.) * lh - cap) / 2. + cap;
            for (k, l) in lines.iter().enumerate() {
                let base = top + k as f32 * lh;
                let w = f.draw(img, x as f32 + 14., base, l, Wt::Bold, *px, fg, alpha);
                if self.q.state[i] == Pick::Wrong {
                    let sy = (base - cap * 0.4).round() as i32;
                    ui::rrect(img, x + 14, sy - 1, w.round() as i32, 2, 0., fg, 1.);
                }
            }
        }
    }
}

/// Screen off/on the way Android does it on this MTK 3.10 kernel: mtkfb rejects FB_BLANK, and
/// backlight 0 only dims the panel; "mem" in /sys/power/state runs the early-suspend handlers
/// (mtkfb/LCM off, touch off, sensors off) and "on" the late-resume ones. The CPU stays up because
/// we hold a wakelock (USB shell, Power key). The caller has stopped drawing before "mem".
pub(crate) fn set_screen(_fb: &mut Fb, on: bool) {
    if on {
        let _ = std::fs::write("/sys/power/state", "on");
        let _ = std::fs::write(BACKLIGHT, BRIGHTNESS);
    } else {
        let _ = std::fs::write(BACKLIGHT, "0");
        let _ = std::fs::write("/sys/power/state", "mem");
    }
}

/// Early suspend's stop_drawing handler waits (1 s timeout) until userspace says it stopped
/// drawing: reading wait_for_fb_sleep returns when the display goes to sleep, and the following
/// read of wait_for_fb_wake acknowledges that and blocks until it wakes. We never draw while the
/// screen is off, so the acknowledgement can come from a helper thread.
pub(crate) fn fb_sleep_handshake() {
    let _ = std::fs::write("/sys/power/wake_lock", "x5brain");
    std::thread::spawn(|| loop {
        if std::fs::read("/sys/power/wait_for_fb_sleep").is_err() || std::fs::read("/sys/power/wait_for_fb_wake").is_err() {
            return; // not an earlysuspend kernel (host)
        }
    });
}

pub(crate) fn power_off(fb: &mut Fb) -> ! {
    log("power off");
    set_screen(fb, false);
    unsafe {
        libc::sync();
        libc::reboot(libc::RB_POWER_OFF);
    }
    std::process::exit(1)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |k: &str| args.iter().position(|a| a == k).map(|i| args[i + 1].clone());
    if opt("--ppm").is_none() && charger::is_charger_boot() {
        charger::run();
    }
    let t0 = Instant::now();
    let atlas = Atlas::load(args.get(1).map_or("/brain.bin", String::as_str)).expect("load atlas");
    let mut order: Vec<usize> = (0..atlas.regions.len()).collect();
    order.sort_by_key(|&r| atlas.regions[r].order);
    let mut fonts = Fonts::load();
    let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let mut rng = Rng::new(seed);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).max(4);
    let mut r = Renderer::new(&atlas, threads, STAGE);

    if let Some(out) = opt("--ppm") {
        let target = opt("--target").and_then(|t| atlas.find(&t)).unwrap_or(order[0]);
        let q = App::question(&atlas, &mut fonts, &mut rng, target);
        let store = store::Store::open(Some("/tmp/x5brain-host"));
        let mut app = App { atlas, order, cards: HashMap::new(), store, fonts, rng, recent: vec![], q };
        match opt("--state").as_deref() {
            Some("wrong") => { let i = app.q.options.iter().position(|&o| o != target).unwrap(); app.pick(i); }
            Some("correct") => { let i = app.q.options.iter().position(|&o| o == target).unwrap(); app.pick(i); }
            _ => {}
        }
        let angle: f32 = opt("--angle").map_or(0., |a| a.parse().unwrap());
        let cam = Camera::orbit(&app.atlas, &app.atlas.regions[target].view, angle.to_radians(), STAGE.0, STAGE.1);
        let t = Instant::now();
        let img = r.render(&app.atlas, &app.q.scene, &cam);
        let mut img = img.to_vec();
        let t2 = Instant::now();
        app.overlay(&mut img);
        eprintln!("render {:?}, overlay {:?} (fonts cold)", t2 - t, t2.elapsed());
        brain3d::write_ppm(&out, &img).unwrap();
        return;
    }

    let mut fb = Fb::open().expect("fb0");
    log(&format!("fb {}; atlas + fonts {:?}; {threads} threads", fb.describe(), t0.elapsed()));
    let store = store::Store::open(None);
    let cards: HashMap<usize, CardState> =
        store.load().into_iter().filter_map(|(id, c)| Some((atlas.find(&id)?, c))).collect();
    log(&format!("{} cards loaded", cards.len()));
    let mut input = Input::open();
    fb_sleep_handshake();
    set_screen(&mut fb, true);
    let q = App::question(&atlas, &mut fonts, &mut rng, order[0]);
    let mut app = App { atlas, order, cards, store, fonts, rng, recent: vec![], q };
    app.next();

    let mut screen_on = true;
    let mut last_touch = Instant::now();
    let mut power_down: Option<Instant> = None;
    let mut touch_card: Option<usize> = None;
    loop {
        let frame = Instant::now();
        if screen_on {
            if app.q.solved.is_some_and(|t| t.elapsed() >= ADVANCE) {
                app.next();
            }
            let cam = Camera::orbit(&app.atlas, &app.atlas.regions[app.q.target].view,
                app.q.started.elapsed().as_secs_f32() * SPIN_RAD_PER_S, STAGE.0, STAGE.1);
            r.render(&app.atlas, &app.q.scene, &cam);
            let mut img = std::mem::take(&mut r.color);
            app.overlay(&mut img);
            fb.show(&img);
            r.color = img;
            if last_touch.elapsed() > IDLE_OFF {
                log("idle: screen off");
                screen_on = false;
                set_screen(&mut fb, false);
            }
        }
        if power_down.is_some_and(|t| t.elapsed() >= POWER_HOLD) {
            power_off(&mut fb);
        }
        let timeout = if !screen_on && power_down.is_none() {
            -1
        } else if !screen_on {
            100
        } else {
            FRAME.saturating_sub(frame.elapsed()).as_millis() as i32
        };
        for ev in input.poll(timeout) {
            match ev {
                Ev::Key(KEY_POWER) => power_down = Some(Instant::now()),
                Ev::KeyUp(KEY_POWER) => {
                    if power_down.take().is_some() {
                        screen_on = !screen_on;
                        set_screen(&mut fb, screen_on);
                        last_touch = Instant::now();
                        log(if screen_on { "screen on" } else { "screen off" });
                    }
                }
                Ev::Down(x, y) if screen_on => {
                    last_touch = Instant::now();
                    touch_card = App::hit(x, y);
                }
                Ev::Up(x, y) if screen_on => {
                    last_touch = Instant::now();
                    // A tap counts when it starts and ends on the same card.
                    if let Some(i) = touch_card.take().filter(|&i| App::hit(x, y) == Some(i)) {
                        app.pick(i);
                    }
                }
                Ev::Key(_) if !screen_on => {} // only Power wakes the screen
                Ev::Key(_) => last_touch = Instant::now(),
                _ => {}
            }
        }
    }
}
