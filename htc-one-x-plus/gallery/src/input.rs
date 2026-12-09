//! evdev input: the Synaptics touchscreen (event3) and gpio-keys (power, volume).
//!
//! The touchscreen reports multitouch with a tracking id per contact (-1 on release) and no
//! `BTN_TOUCH`. Its coordinate space (`/sys/android_touch/layout`, 0..1100 × 0..1770) is
//! taller than the screen: touches below y = 1770 come from the capacitive back/home/recents
//! bar under the display and are reported as keys. Only the first contact (slot 0) is used.

use std::fs::{self, File};
use std::io::Read;
use std::os::unix::io::AsRawFd;

use crate::gfx::{H, W};

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const ABS_MT_SLOT: u16 = 0x2f;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Back,
    Home,
    Recents,
    VolUp,
    VolDown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ev {
    /// Screen pixels.
    Down(i32, i32),
    Move(i32, i32),
    Up(i32, i32),
    /// A key was pressed (capacitive bar: on release, by where the touch started).
    Key(Key),
    Power(bool),
}

/// Touch coordinate space; the screen covers 0..xmax × 0..ymax, the key bar lies below ymax.
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub xmax: i32,
    pub ymax: i32,
}

impl Layout {
    pub const DEFAULT: Layout = Layout { xmax: 1100, ymax: 1770 };

    /// `/sys/android_touch/layout` holds "xmin xmax ymin ymax".
    pub fn read() -> Layout {
        let v: Vec<i32> = fs::read_to_string("/sys/android_touch/layout")
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        match v[..] {
            [_, xmax, _, ymax] if xmax > 0 && ymax > 0 => Layout { xmax, ymax },
            _ => Layout::DEFAULT,
        }
    }

    fn to_screen(&self, x: i32, y: i32) -> (i32, i32) {
        ((x * W / self.xmax).clamp(0, W - 1), (y * H / self.ymax).clamp(0, H - 1))
    }

    /// Back | home | recents, left to right in thirds of the bar.
    fn bar_key(&self, x: i32) -> Key {
        match x * 3 / self.xmax {
            ..=0 => Key::Back,
            1 => Key::Home,
            _ => Key::Recents,
        }
    }
}

/// Touch protocol state machine, fed one evdev event at a time.
pub struct Touch {
    layout: Layout,
    slot: i32,
    id: Option<i32>,
    x: i32,
    y: i32,
    moved: bool,
    /// While a contact is down: None on the screen, Some(raw x where it started) in the key bar.
    down: Option<Option<i32>>,
    /// Raw coordinates of the last contact (for the calibration screen).
    pub raw: (i32, i32),
}

impl Touch {
    pub fn new(layout: Layout) -> Touch {
        Touch { layout, slot: 0, id: None, x: 0, y: 0, moved: false, down: None, raw: (0, 0) }
    }

    pub fn feed(&mut self, ty: u16, code: u16, val: i32) -> Option<Ev> {
        match (ty, code) {
            (EV_ABS, ABS_MT_SLOT) => self.slot = val,
            _ if ty == EV_ABS && self.slot != 0 => {}
            (EV_ABS, ABS_MT_TRACKING_ID) => self.id = Some(val),
            (EV_ABS, ABS_MT_POSITION_X) => (self.x, self.moved) = (val, true),
            (EV_ABS, ABS_MT_POSITION_Y) => (self.y, self.moved) = (val, true),
            (EV_SYN, 0) => {
                let id = self.id.take();
                let moved = std::mem::take(&mut self.moved);
                self.raw = (self.x, self.y);
                let (sx, sy) = self.layout.to_screen(self.x, self.y);
                return match (id, self.down) {
                    (Some(i), None) if i >= 0 => {
                        let bar = (self.y > self.layout.ymax).then_some(self.x);
                        self.down = Some(bar);
                        bar.is_none().then_some(Ev::Down(sx, sy))
                    }
                    (Some(-1), Some(bar)) => {
                        self.down = None;
                        Some(match bar {
                            Some(x0) => Ev::Key(self.layout.bar_key(x0)),
                            None => Ev::Up(sx, sy),
                        })
                    }
                    (_, Some(None)) if moved => Some(Ev::Move(sx, sy)),
                    _ => None,
                };
            }
            _ => {}
        }
        None
    }
}

fn gpio_key(code: u16) -> Option<Key> {
    Some(match code {
        114 => Key::VolDown,
        115 => Key::VolUp,
        _ => return None,
    })
}

pub struct Input {
    touch_dev: Option<File>,
    keys_dev: Option<File>,
    pub touch: Touch,
}

impl Input {
    /// The bootloader may hand over while the physical Power key is still held.
    pub fn power_pressed(&self) -> bool {
        const KEY_POWER: usize = 116;
        const KEY_BYTES: usize = 16;
        // EVIOCGKEY(KEY_BYTES) on the HTC's ARM Linux evdev interface.
        const GET_KEYS: libc::c_ulong = 0x8000_4518 | ((KEY_BYTES as libc::c_ulong) << 16);
        let Some(keys) = &self.keys_dev else { return false };
        let mut state = [0u8; KEY_BYTES];
        let result = unsafe { libc::ioctl(keys.as_raw_fd(), GET_KEYS as _, state.as_mut_ptr()) };
        result >= 0 && state[KEY_POWER / 8] & (1 << (KEY_POWER % 8)) != 0
    }

    pub fn open() -> Input {
        let (mut touch_dev, mut keys_dev) = (None, None);
        for n in 0..32 {
            let Ok(name) = fs::read_to_string(format!("/sys/class/input/event{n}/device/name")) else { continue };
            let slot = match name.trim() {
                "synaptics-rmi-touchscreen" => &mut touch_dev,
                "gpio-keys" => &mut keys_dev,
                _ => continue,
            };
            let path = format!("/dev/input/event{n}");
            match File::open(&path) {
                Ok(f) => *slot = Some(f),
                Err(e) => crate::log(&format!("open {path}: {e}")),
            }
        }
        crate::log(&format!("input: touch {}, keys {}", touch_dev.is_some(), keys_dev.is_some()));
        Input { touch_dev, keys_dev, touch: Touch::new(Layout::read()) }
    }

    /// Wait up to `timeout_ms` (-1 = forever) and return decoded events.
    pub fn poll(&mut self, timeout_ms: i32) -> Vec<Ev> {
        let devs: Vec<(bool, &mut File)> = [(true, self.touch_dev.as_mut()), (false, self.keys_dev.as_mut())]
            .into_iter()
            .filter_map(|(t, f)| f.map(|f| (t, f)))
            .collect();
        let mut pfds: Vec<libc::pollfd> =
            devs.iter().map(|(_, f)| libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
        let mut out = Vec::new();
        if unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, timeout_ms) } <= 0 {
            return out;
        }
        for ((is_touch, f), p) in devs.into_iter().zip(&pfds) {
            if p.revents & libc::POLLIN == 0 {
                continue;
            }
            let mut buf = [0u8; 16 * 64];
            let Ok(len) = f.read(&mut buf) else { continue };
            for (ty, code, val) in decode(&buf[..len]) {
                if is_touch {
                    out.extend(self.touch.feed(ty, code, val));
                } else if ty == EV_KEY {
                    if code == 116 && matches!(val, 0 | 1) {
                        out.push(Ev::Power(val == 1));
                    } else if val == 1 {
                        out.extend(gpio_key(code).map(Ev::Key));
                    }
                }
            }
        }
        out
    }
}

/// Split raw 32-bit ARM `input_event`s (16 bytes) into (type, code, value).
pub fn decode(buf: &[u8]) -> impl Iterator<Item = (u16, u16, i32)> + '_ {
    buf.chunks_exact(16).map(|e| {
        (
            u16::from_ne_bytes([e[8], e[9]]),
            u16::from_ne_bytes([e[10], e[11]]),
            i32::from_ne_bytes([e[12], e[13], e[14], e[15]]),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Replays the touch dump of witness 11: 8 taps on the screen, then a swipe along the
    /// key bar that started at x = 651 (the home key).
    #[test]
    fn witness11_replay() {
        let Ok(raw) = fs::read("/data/enrc2b/witness11/witness/event3.bin") else {
            eprintln!("witness11 dump not on this machine, skipped");
            return;
        };
        let mut t = Touch::new(Layout::DEFAULT);
        let evs: Vec<Ev> = decode(&raw).filter_map(|(ty, c, v)| t.feed(ty, c, v)).collect();
        let n = |f: fn(&Ev) -> bool| evs.iter().filter(|e| f(e)).count();
        assert_eq!(n(|e| matches!(e, Ev::Down(..))), 8, "{evs:?}");
        assert_eq!(n(|e| matches!(e, Ev::Up(..))), 8, "{evs:?}");
        assert_eq!(n(|e| matches!(e, Ev::Move(..))), 1, "{evs:?}"); // the last-but-one tap slid a little
        assert_eq!(evs.iter().filter(|e| matches!(e, Ev::Key(_))).collect::<Vec<_>>(), [&Ev::Key(Key::Home)]);
        // first tap at raw (268, 330) → screen (175, 238)
        assert_eq!(evs[0], Ev::Down(175, 238));
    }

    #[test]
    fn bar_thirds() {
        let l = Layout::DEFAULT;
        assert_eq!([l.bar_key(10), l.bar_key(550), l.bar_key(1090)], [Key::Back, Key::Home, Key::Recents]);
    }
}
