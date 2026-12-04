//! Bodo Replacement: makerspace parts finder for the iPad 2 under Linux
//! (Project Cascadia). Search a part, see which drawer of which cabinet on the
//! wall it is in. Draws straight to /dev/fb0, reads the touchscreen directly.
//!
//! Run: `./workshop` (stop fbkeyboard first, see run.sh). Exits on SIGTERM.

#[global_allocator]
static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

mod app;
mod board;
mod device;
mod gfx;

use app::{App, Power, Target};
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const BTN_TOUCH: u16 = 330;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;
const EV_SW: u16 = 5;
const KEY_HOME: u16 = 172;
const KEY_POWER: u16 = 116;
const KEY_VOLUMEUP: u16 = 115;
const KEY_VOLUMEDOWN: u16 = 114;
const SW_MUTE_DEVICE: u16 = 14;
const KDSETMODE: u32 = 0x4B3A;
const KD_GRAPHICS: i32 = 1;

/// Back to the start screen after this long without a touch.
const IDLE: Duration = Duration::from_secs(90);
/// Power held this long opens the shutdown dialog; shorter is sleep / wake.
const POWER_HOLD: Duration = Duration::from_millis(1000);
/// A touch that moves less than this is a tap, not a drag.
const SLOP: i32 = 14;

/// struct input_absinfo: value, minimum, maximum, fuzz, flat, resolution
fn abs_range(fd: i32, code: u16) -> Option<(i32, i32)> {
    let mut info = [0i32; 6];
    let req = 0x8018_4540u32 + code as u32; // EVIOCGABS(code)
    (unsafe { libc::ioctl(fd, req as _, info.as_mut_ptr()) } == 0 && info[2] > info[1]).then(|| (info[1], info[2]))
}

/// The first input device with multitouch position ranges.
fn touchscreen() -> Option<(File, (i32, i32), (i32, i32))> {
    (0..16).find_map(|n| {
        let f = File::open(format!("/dev/input/event{n}")).ok()?;
        let fd = f.as_raw_fd();
        let (rx, ry) = abs_range(fd, ABS_MT_POSITION_X).zip(abs_range(fd, ABS_MT_POSITION_Y))?;
        Some((f, rx, ry))
    })
}

struct Touch {
    down_at: (i32, i32),
    target: Option<Target>,
    scroll0: i32,
    dragging: bool,
}

fn main() {
    let t0 = Instant::now();
    // keep the kernel console from drawing over us (cursor blink, messages)
    if let Ok(tty) = std::fs::OpenOptions::new().write(true).open("/dev/tty0") {
        unsafe { libc::ioctl(tty.as_raw_fd(), KDSETMODE as _, KD_GRAPHICS) };
        std::mem::forget(tty);
    }
    let board = board::Board::parse(include_str!(concat!(env!("OUT_DIR"), "/board.tsv")));
    let mut app = App::new(board, gfx::Fonts::load());
    if std::env::args().any(|a| a == "--bench") {
        return bench(&mut app);
    }
    let mut keys = device::buttons().expect("take gpio-keys (stop p105-keys first)");
    let mut brightness = device::brightness_mode(&keys);
    let mut fb = gfx::Fb::open().expect("open /dev/fb0");
    app.battery = device::Battery::read();
    app.render();
    fb.blit(&app.cv);
    println!("first frame after {:?}", t0.elapsed());

    let (dev, (x0, x1), (y0, y1)) = touchscreen().expect("no touchscreen");
    let fd = dev.as_raw_fd();
    // ours alone: fbkeyboard (if still running) must not type into the console
    unsafe { libc::ioctl(fd, device::EVIOCGRAB as _, 1) };
    let (w, h) = (gfx::W, gfx::H);

    let (mut x, mut y) = (0, 0);
    let (mut touching, mut was) = (false, false);
    let mut touch: Option<Touch> = None;
    let mut last = Instant::now();
    let mut buf = [0u8; 16 * 64]; // struct input_event: 16 bytes on 32-bit
    let mut dev = dev;
    let mut battery_check = Instant::now();
    let mut shutdown_started = None;
    // Sleep is the backlight off with touches ignored; the system keeps running.
    let mut asleep = false;
    let mut power_down: Option<Instant> = None;
    let mut poll = [
        libc::pollfd { fd: keys.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd, events: libc::POLLIN, revents: 0 },
    ];
    loop {
        let timeout = power_down.map_or(1000, |t| POWER_HOLD.saturating_sub(t.elapsed()).as_millis() as i32);
        if unsafe { libc::poll(poll.as_mut_ptr(), poll.len() as _, timeout) } < 0 {
            continue;
        }
        let mut dirty = false;
        if battery_check.elapsed() >= Duration::from_secs(5) {
            battery_check = Instant::now();
            let battery = device::Battery::read();
            if battery != app.battery {
                app.battery = battery;
                dirty = true;
            }
        }
        if shutdown_started.is_some_and(|start: Instant| start.elapsed() >= Duration::from_secs(10)) {
            shutdown_started = None;
            app.power = Power::Failed;
            last = Instant::now();
            dirty = true;
        }
        // Power held long enough: the shutdown dialog, without waiting for release.
        if power_down.is_some_and(|t| t.elapsed() >= POWER_HOLD) {
            power_down = None;
            if app.power != Power::Pending {
                wake(&mut asleep);
                app.power = Power::Confirm;
                touch = None;
                app.pressed = None;
                last = Instant::now();
                dirty = true;
            }
        }
        if poll[0].revents & libc::POLLIN != 0 {
            if let Ok(len) = keys.read(&mut buf) {
                for (ty, code, val) in events(&buf[..len]) {
                    match (ty, code, val) {
                        (EV_KEY, KEY_POWER, 1) => power_down = Some(Instant::now()),
                        // Released before POWER_HOLD: a tap, sleep or wake.
                        (EV_KEY, KEY_POWER, 0) if power_down.take().is_some() && app.power != Power::Pending => {
                            if asleep {
                                wake(&mut asleep);
                            } else {
                                // wake up to the start screen, not to a half-typed search
                                app.reset();
                                match device::screen(false) {
                                    Ok(()) => asleep = true,
                                    Err(err) => eprintln!("screen off: {err}"),
                                }
                            }
                            touch = None;
                            app.pressed = None;
                            last = Instant::now();
                            dirty = true;
                        }
                        (EV_KEY, KEY_HOME, 1) if app.power != Power::Pending => {
                            wake(&mut asleep);
                            app.reset();
                            touch = None;
                            app.pressed = None;
                            last = Instant::now();
                            dirty = true;
                        }
                        (EV_SW, SW_MUTE_DEVICE, value) => brightness = value != 0,
                        (EV_KEY, KEY_VOLUMEUP | KEY_VOLUMEDOWN, 1 | 2) => {
                            if let Err(err) = device::adjust(code == KEY_VOLUMEUP, brightness) {
                                eprintln!("volume/backlight: {err}");
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if last.elapsed() > IDLE && app.power != Power::Pending && (!app.is_home() || app.power != Power::Normal) {
            app.reset();
            touch = None;
            dirty = true;
        }
        // Update targets before processing any touch queued with a button press.
        if dirty {
            app.render();
            fb.blit(&app.cv);
        }
        if poll[1].revents & libc::POLLIN == 0 {
            continue;
        }
        let Ok(len) = dev.read(&mut buf) else { continue };
        if asleep {
            // a finger on the dark glass does nothing
            (touching, was, touch) = (false, false, None);
            continue;
        }
        let mut dirty = false;
        for (ty, code, val) in events(&buf[..len]) {
            match (ty, code) {
                (EV_ABS, ABS_MT_POSITION_X) => x = (val - x0) * (w - 1) / (x1 - x0),
                (EV_ABS, ABS_MT_POSITION_Y) => y = (val - y0) * (h - 1) / (y1 - y0),
                (EV_ABS, ABS_MT_TRACKING_ID) => touching = val >= 0,
                (EV_KEY, BTN_TOUCH) => touching = val != 0,
                (EV_SYN, 0) => {
                    last = Instant::now();
                    if touching && !was {
                        // down
                        let t = app.hit(x, y);
                        let mut tc = Touch { down_at: (x, y), target: t, scroll0: app.scroll, dragging: false };
                        if let Some(t) = t {
                            if App::acts_on_down(t) {
                                app.act(t);
                                tc.target = None;
                            }
                            app.pressed = Some(t);
                            dirty = true;
                        }
                        touch = Some(tc);
                    } else if touching {
                        // move: drags scroll the result list
                        if let Some(tc) = touch.as_mut() {
                            let dy = y - tc.down_at.1;
                            let in_list = matches!(tc.target, Some(Target::Result(_) | Target::ListArea));
                            if in_list && (tc.dragging || dy.abs() > SLOP) {
                                tc.dragging = true;
                                let s = (tc.scroll0 - dy).clamp(0, app.max_scroll());
                                if s != app.scroll || app.pressed.is_some() {
                                    app.scroll = s;
                                    app.pressed = None;
                                    dirty = true;
                                }
                            } else if !in_list && app.pressed.is_some() && app.hit(x, y) != app.pressed {
                                // slid off a button: cancel it
                                app.pressed = None;
                                tc.target = None;
                                dirty = true;
                            }
                        }
                    } else if was {
                        // up
                        if let Some(tc) = touch.take() {
                            if let Some(t) = tc.target.filter(|_| !tc.dragging) {
                                if app.hit(x, y) == Some(t) || (x - tc.down_at.0).abs() + (y - tc.down_at.1).abs() < SLOP {
                                    app.act(t);
                                }
                            }
                        }
                        app.pressed = None;
                        dirty = true;
                    }
                    was = touching;
                    if app.power == Power::Pending && shutdown_started.is_none() {
                        break;
                    }
                }
                _ => {}
            }
        }
        if dirty || (app.power == Power::Pending && shutdown_started.is_none()) {
            app.render();
            fb.blit(&app.cv);
        }
        if app.power == Power::Pending && shutdown_started.is_none() {
            match device::poweroff() {
                Ok(()) => shutdown_started = Some(Instant::now()),
                Err(err) => {
                    eprintln!("poweroff: {err}");
                    app.power = Power::Failed;
                    app.render();
                    fb.blit(&app.cv);
                }
            }
        }
    }
}

fn wake(asleep: &mut bool) {
    if std::mem::take(asleep) {
        if let Err(err) = device::screen(true) {
            eprintln!("screen on: {err}");
        }
    }
}

fn events(buf: &[u8]) -> impl Iterator<Item = (u16, u16, i32)> + '_ {
    buf.chunks_exact(16).map(|event| (
        u16::from_ne_bytes([event[8], event[9]]),
        u16::from_ne_bytes([event[10], event[11]]),
        i32::from_ne_bytes([event[12], event[13], event[14], event[15]]),
    ))
}

/// Render times of the heavy screens (`workshop --bench`, no screen needed).
fn bench(app: &mut App) {
    let time = |app: &mut App, what: &str| {
        let t = Instant::now();
        for _ in 0..10 {
            app.render();
        }
        println!("{what}: {:?} per frame", t.elapsed() / 10);
    };
    time(app, "home");
    app.act(Target::Field);
    for c in "stecker".chars() {
        let t = Instant::now();
        app.query.push(c);
        app.results = app.board.search(&app.query);
        app.render();
        println!("typed {:?}: {:?}", app.query, t.elapsed());
    }
    time(app, "typing");
    app.act(Target::Result(0));
    time(app, "detail");
}
