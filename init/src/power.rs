//! Screen on/off via Android early-suspend (/sys/power/state).
//!
//! "mem" turns the panel and touch off; the kernel would then deep-sleep
//! whenever no wakelock is held. We don't rely on deep sleep: while the screen
//! is off we hold a wakelock so the app's power-off countdown keeps running,
//! and the real "off" state is a full power-off. "on" resumes. A helper thread
//! runs the fb handshake: reading wait_for_fb_wake acknowledges the "stop
//! drawing" request (otherwise the kernel waits 1 s) and returns once the
//! display is back, after which we may draw again.

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

pub struct Screen {
    awake: Arc<AtomicBool>,
    pub on: bool,
    pub off_since: Instant,
}

impl Screen {
    pub fn new() -> Screen {
        let awake = Arc::new(AtomicBool::new(true));
        let a = awake.clone();
        std::thread::spawn(move || loop {
            if fs::read_to_string("/sys/power/wait_for_fb_sleep").is_err() {
                return;
            }
            a.store(false, SeqCst);
            if fs::read_to_string("/sys/power/wait_for_fb_wake").is_err() {
                return;
            }
            a.store(true, SeqCst);
        });
        Screen { awake, on: true, off_since: Instant::now() }
    }

    pub fn off(&mut self) {
        let _ = fs::write("/sys/power/wake_lock", WAKELOCK);
        self.awake.store(false, SeqCst);
        let _ = fs::write("/sys/power/state", "mem");
        self.on = false;
        self.off_since = Instant::now();
        crate::log("screen off");
    }

    pub fn on(&mut self) {
        let _ = fs::write("/sys/power/state", "on");
        let t = Instant::now();
        while !self.awake.load(SeqCst) && t.elapsed() < Duration::from_secs(2) {
            sleep(Duration::from_millis(20));
        }
        self.on = true;
        let _ = fs::write("/sys/power/wake_unlock", WAKELOCK);
        crate::log(&format!("screen on after {} ms", t.elapsed().as_millis()));
    }
}

const WAKELOCK: &str = "fcinit";

/// USB or a charger is connected. Powering off then doesn't stick (the phone
/// boots again right away), so we stay on with the screen off instead.
pub fn external_power() -> bool {
    ["usb", "ac"].iter().any(|s| {
        fs::read_to_string(format!("/sys/class/power_supply/{s}/online")).map_or(false, |v| v.trim() == "1")
    })
}
