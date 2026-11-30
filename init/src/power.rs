//! Screen on/off via Android early-suspend (/sys/power/state).
//!
//! "mem" turns the panel and touch off; the kernel then deep-sleeps whenever
//! no wakelock is held (e.g. USB unplugged). "on" resumes. A helper thread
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
        Screen { awake, on: true }
    }

    pub fn off(&mut self) {
        self.awake.store(false, SeqCst);
        let _ = fs::write("/sys/power/state", "mem");
        self.on = false;
        crate::log("screen off");
    }

    pub fn on(&mut self) {
        let _ = fs::write("/sys/power/state", "on");
        let t = Instant::now();
        while !self.awake.load(SeqCst) && t.elapsed() < Duration::from_secs(2) {
            sleep(Duration::from_millis(20));
        }
        self.on = true;
        crate::log(&format!("screen on after {} ms", t.elapsed().as_millis()));
    }
}
