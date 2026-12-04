//! evdev input: hardware keys, capacitive touch keys, touchscreen.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;

pub const KEY_VOLDOWN: u16 = 0x72;
pub const KEY_VOLUP: u16 = 0x73;
pub const KEY_POWER: u16 = 0x74;
pub const KEY_HOME: u16 = 0xac;
#[allow(dead_code)] // unassigned for now
pub const KEY_BACK: u16 = 0x9e;
pub const KEY_RECENTS: u16 = 0xfe;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const EV_LED: u16 = 0x11;
const BTN_TOUCH: u16 = 0x14a;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;

#[derive(Debug, Clone, Copy)]
pub enum Ev {
    Key(u16),
    /// Key released (only reported for KEY_POWER, which needs press duration).
    KeyUp(u16),
    Down(i32, i32),
    Move(i32, i32),
    Up(i32, i32),
}

#[derive(PartialEq)]
enum Kind {
    Keys,
    Touch,
}

pub struct Input {
    devs: Vec<(File, Kind)>,
    touchkey: Option<File>,
    x: i32,
    y: i32,
    touching: bool,
    btn: Option<bool>,
    moved: bool,
}

impl Input {
    pub fn open() -> Input {
        let mut devs = Vec::new();
        let mut touchkey = None;
        for n in 0..16 {
            let Ok(name) = fs::read_to_string(format!("/sys/class/input/event{n}/device/name")) else { continue };
            let kind = match name.trim() {
                "sci-keypad" | "sec_touchkey" => Kind::Keys,
                "sec_touchscreen" => Kind::Touch,
                _ => continue,
            };
            let path = format!("/dev/input/event{n}");
            if name.trim() == "sec_touchkey" {
                touchkey = OpenOptions::new().write(true).open(&path).ok();
            }
            match File::open(&path) {
                Ok(f) => devs.push((f, kind)),
                Err(e) => crate::log(&format!("open {path}: {e}")),
            }
        }
        crate::log(&format!("input: {} devices", devs.len()));
        Input { devs, touchkey, x: 0, y: 0, touching: false, btn: None, moved: false }
    }

    /// Wait up to `timeout_ms` (-1 = forever) and return decoded events.
    pub fn poll(&mut self, timeout_ms: i32) -> Vec<Ev> {
        let mut pfds: Vec<libc::pollfd> = self
            .devs
            .iter()
            .map(|(f, _)| libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 })
            .collect();
        let n = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, timeout_ms) };
        let mut out = Vec::new();
        if n <= 0 {
            return out;
        }
        for (i, p) in pfds.iter().enumerate() {
            if p.revents & libc::POLLIN == 0 {
                continue;
            }
            let mut buf = [0u8; 16 * 64];
            let Ok(len) = self.devs[i].0.read(&mut buf) else { continue };
            let touch = self.devs[i].1 == Kind::Touch;
            for e in buf[..len].chunks_exact(16) {
                let ty = u16::from_ne_bytes([e[8], e[9]]);
                let code = u16::from_ne_bytes([e[10], e[11]]);
                let val = i32::from_ne_bytes([e[12], e[13], e[14], e[15]]);
                if !touch {
                    if ty == EV_KEY && val == 1 {
                        out.push(Ev::Key(code));
                    } else if ty == EV_KEY && val == 0 && code == KEY_POWER {
                        out.push(Ev::KeyUp(code));
                    }
                    continue;
                }
                match (ty, code) {
                    (EV_ABS, ABS_MT_POSITION_X) => {
                        self.x = val;
                        self.moved = true;
                    }
                    (EV_ABS, ABS_MT_POSITION_Y) => {
                        self.y = val;
                        self.moved = true;
                    }
                    (EV_KEY, BTN_TOUCH) => self.btn = Some(val != 0),
                    (EV_SYN, 0) => {
                        match self.btn.take() {
                            Some(true) => {
                                self.touching = true;
                                out.push(Ev::Down(self.x, self.y));
                            }
                            Some(false) => {
                                self.touching = false;
                                out.push(Ev::Up(self.x, self.y));
                            }
                            None if self.touching && self.moved => out.push(Ev::Move(self.x, self.y)),
                            None => {}
                        }
                        self.moved = false;
                    }
                    _ => {}
                }
            }
        }
        out
    }

    /// Touch-key backlight (used as the guest-mode indicator).
    pub fn led(&mut self, on: bool) {
        let Some(f) = self.touchkey.as_mut() else { return };
        let ev = |ty: u16, code: u16, val: i32| {
            let mut b = [0u8; 16];
            b[8..10].copy_from_slice(&ty.to_ne_bytes());
            b[10..12].copy_from_slice(&code.to_ne_bytes());
            b[12..16].copy_from_slice(&val.to_ne_bytes());
            b
        };
        let _ = f.write_all(&ev(EV_LED, 8, on as i32));
        let _ = f.write_all(&ev(EV_SYN, 0, 0));
    }
}
