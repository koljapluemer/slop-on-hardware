//! evdev input (adapted from the J2): mtk-kpd (Vol±, Power, ...), mtk-tpd-kpd (capacitive
//! MENU/BACK/HOME) and the mtk-tpd touchscreen. The touchscreen speaks MT protocol A (no slots),
//! but also reports BTN_TOUCH and ABS_MT_POSITION_X/Y in screen pixels, which is all we need.
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::io::AsRawFd;

pub const KEY_POWER: u16 = 116;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const BTN_TOUCH: u16 = 0x14a;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;

#[derive(Debug, Clone, Copy)]
pub enum Ev {
    Key(u16),
    KeyUp(u16),
    Down(i32, i32),
    Up(i32, i32),
}

#[derive(PartialEq)]
enum Kind {
    Keys,
    Touch,
}

pub struct Input {
    devs: Vec<(File, Kind)>,
    x: i32,
    y: i32,
    btn: Option<bool>,
}

impl Input {
    pub fn open() -> Input {
        let mut devs = Vec::new();
        for n in 0..16 {
            let Ok(name) = fs::read_to_string(format!("/sys/class/input/event{n}/device/name")) else { continue };
            let kind = match name.trim() {
                "mtk-kpd" | "mtk-tpd-kpd" => Kind::Keys,
                "mtk-tpd" => Kind::Touch,
                _ => continue,
            };
            match File::open(format!("/dev/input/event{n}")) {
                Ok(f) => devs.push((f, kind)),
                Err(e) => crate::log(&format!("open event{n}: {e}")),
            }
        }
        crate::log(&format!("input: {} devices", devs.len()));
        Input { devs, x: 0, y: 0, btn: None }
    }

    /// Wait up to `timeout_ms` (-1 = forever) and return decoded events.
    pub fn poll(&mut self, timeout_ms: i32) -> Vec<Ev> {
        let mut pfds: Vec<libc::pollfd> =
            self.devs.iter().map(|(f, _)| libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
        let mut out = Vec::new();
        if unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, timeout_ms) } <= 0 {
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
                    match (ty, val) {
                        (EV_KEY, 1) => out.push(Ev::Key(code)),
                        (EV_KEY, 0) => out.push(Ev::KeyUp(code)),
                        _ => {}
                    }
                    continue;
                }
                match (ty, code) {
                    (EV_ABS, ABS_MT_POSITION_X) => self.x = val,
                    (EV_ABS, ABS_MT_POSITION_Y) => self.y = val,
                    (EV_KEY, BTN_TOUCH) => self.btn = Some(val != 0),
                    (EV_SYN, 0) => match self.btn.take() {
                        Some(true) => out.push(Ev::Down(self.x, self.y)),
                        Some(false) => out.push(Ev::Up(self.x, self.y)),
                        None => {}
                    },
                    _ => {}
                }
            }
        }
        out
    }
}
