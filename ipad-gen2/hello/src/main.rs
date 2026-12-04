//! Hello world for the iPad 2 under Linux (Project Cascadia): draws to /dev/fb0
//! and puts a dot wherever the screen is touched. Assumes nothing about the
//! board: screen size and pixel layout come from the framebuffer, the touch
//! device is found by its ABS_MT ranges, and every key press is logged.
//!
//! Run over ssh: `./hello` (exits on Home, or after 120 s).

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

const FBIOGET_VSCREENINFO: u32 = 0x4600;
const FBIOGET_FSCREENINFO: u32 = 0x4602;
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const KEY_HOME: u16 = 102;
const KEY_HOMEPAGE: u16 = 172;

struct Fb {
    mem: &'static mut [u32],
    w: usize,
    h: usize,
    stride: usize, // in pixels
    shift: [u32; 3], // bit offsets of R, G, B
}

impl Fb {
    fn open() -> std::io::Result<(File, Fb)> {
        let file = OpenOptions::new().read(true).write(true).open("/dev/fb0")?;
        let fd = file.as_raw_fd();
        let mut var = [0u32; 40]; // struct fb_var_screeninfo
        let mut fix = [0u8; 80]; // struct fb_fix_screeninfo (32-bit layout)
        if unsafe { libc::ioctl(fd, FBIOGET_VSCREENINFO as _, var.as_mut_ptr()) } != 0
            || unsafe { libc::ioctl(fd, FBIOGET_FSCREENINFO as _, fix.as_mut_ptr()) } != 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let u32_at = |o: usize| u32::from_ne_bytes(fix[o..o + 4].try_into().unwrap()) as usize;
        // 32-bit ARM: id[16], smem_start @16, smem_len @20, ..., line_length @44
        let (smem_len, mut line_len) = (u32_at(20), u32_at(44));
        let (w, h, bpp) = (var[0] as usize, var[1] as usize, var[6]);
        if line_len == 0 {
            line_len = var[2] as usize * bpp as usize / 8;
        }
        let shift = [var[8], var[11], var[14]];
        println!("fb0: {w}x{h} bpp {bpp} line {line_len} smem {smem_len} rgb offsets {shift:?}");
        if bpp != 32 {
            return Err(std::io::Error::other(format!("{bpp} bpp not supported")));
        }
        let ptr = unsafe {
            libc::mmap(std::ptr::null_mut(), smem_len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0)
        };
        if ptr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        let mem = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u32, smem_len / 4) };
        Ok((file, Fb { mem, w, h, stride: line_len / 4, shift }))
    }

    fn px(&self, (r, g, b): (u8, u8, u8)) -> u32 {
        (r as u32) << self.shift[0] | (g as u32) << self.shift[1] | (b as u32) << self.shift[2]
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: (u8, u8, u8)) {
        let p = self.px(c);
        let (x0, y0) = (x.max(0) as usize, y.max(0) as usize);
        let (x1, y1) = (((x + w).max(0) as usize).min(self.w), ((y + h).max(0) as usize).min(self.h));
        for yy in y0..y1 {
            if x0 < x1 {
                self.mem[yy * self.stride + x0..yy * self.stride + x1].fill(p);
            }
        }
    }

    fn text(&mut self, font: &fontdue::Font, x: i32, base: i32, s: &str, size: f32, c: (u8, u8, u8)) {
        let mut pen = x as f32;
        for ch in s.chars() {
            let (m, bmp) = font.rasterize(ch, size);
            let (ox, oy) = (pen as i32 + m.xmin, base - m.height as i32 - m.ymin);
            for (i, &a) in bmp.iter().enumerate() {
                let (px, py) = (ox + (i % m.width) as i32, oy + (i / m.width) as i32);
                if a > 0 && px >= 0 && py >= 0 && (px as usize) < self.w && (py as usize) < self.h {
                    let t = a as u32;
                    let mix = |fg: u8, bg: u8| ((fg as u32 * t + bg as u32 * (255 - t)) / 255) as u8;
                    let bg = (16, 24, 40);
                    let p = self.px((mix(c.0, bg.0), mix(c.1, bg.1), mix(c.2, bg.2)));
                    self.mem[py as usize * self.stride + px as usize] = p;
                }
            }
            pen += m.advance_width;
        }
    }
}

/// struct input_absinfo: value, minimum, maximum, fuzz, flat, resolution
fn abs_range(fd: i32, code: u16) -> Option<(i32, i32)> {
    let mut info = [0i32; 6];
    let req = 0x8018_4540u32 + code as u32; // EVIOCGABS(code)
    (unsafe { libc::ioctl(fd, req as _, info.as_mut_ptr()) } == 0 && info[2] > info[1]).then(|| (info[1], info[2]))
}

fn main() {
    let (_fbfile, mut fb) = Fb::open().expect("open /dev/fb0");
    let font = fontdue::Font::from_bytes(
        &include_bytes!("../../../samsung-galaxy-j2-flashcard-trainer/init/assets/fonts/NotoSans-Regular.ttf")[..],
        fontdue::FontSettings::default(),
    )
    .unwrap();

    // every input device; the ones with MT ranges are touchscreens
    let mut devs: Vec<(File, Option<((i32, i32), (i32, i32))>)> = Vec::new();
    for n in 0..16 {
        let Ok(f) = File::open(format!("/dev/input/event{n}")) else { continue };
        let name = std::fs::read_to_string(format!("/sys/class/input/event{n}/device/name")).unwrap_or_default();
        let fd = f.as_raw_fd();
        let touch = abs_range(fd, ABS_MT_POSITION_X).zip(abs_range(fd, ABS_MT_POSITION_Y));
        println!("event{n}: {:?} touch ranges {touch:?}", name.trim());
        unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) };
        devs.push((f, touch));
    }

    let bg = (16, 24, 40);
    let (w, h) = (fb.w as i32, fb.h as i32);
    fb.rect(0, 0, w, h, bg);
    for (i, c) in [(220, 60, 60), (60, 200, 90), (70, 120, 240)].into_iter().enumerate() {
        fb.rect(i as i32 * w / 3, 0, w / 3, 12, c);
    }
    fb.text(&font, 40, 120, "Hallo iPad 2", 72.0, (240, 240, 240));
    fb.text(&font, 40, 180, &format!("{}x{} - touch anywhere, Home to exit", fb.w, fb.h), 28.0, (160, 170, 190));

    let start = Instant::now();
    let (mut x, mut y) = (0, 0);
    while start.elapsed() < Duration::from_secs(120) {
        let mut pfds: Vec<libc::pollfd> =
            devs.iter().map(|(f, _)| libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
        if unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, 500) } <= 0 {
            continue;
        }
        for (i, p) in pfds.iter().enumerate() {
            if p.revents & libc::POLLIN == 0 {
                continue;
            }
            let mut buf = [0u8; 16 * 64]; // struct input_event is 16 bytes on 32-bit
            let Ok(len) = devs[i].0.read(&mut buf) else { continue };
            let ranges = devs[i].1;
            for e in buf[..len].chunks_exact(16) {
                let ty = u16::from_ne_bytes([e[8], e[9]]);
                let code = u16::from_ne_bytes([e[10], e[11]]);
                let val = i32::from_ne_bytes([e[12], e[13], e[14], e[15]]);
                match (ty, code, ranges) {
                    (EV_KEY, _, _) if val == 1 => {
                        println!("key {code} down");
                        if code == KEY_HOME || code == KEY_HOMEPAGE {
                            println!("Home: bye");
                            return;
                        }
                    }
                    (EV_ABS, ABS_MT_POSITION_X, Some(((x0, x1), _))) => x = (val - x0) * (w - 1) / (x1 - x0),
                    (EV_ABS, ABS_MT_POSITION_Y, Some((_, (y0, y1)))) => y = (val - y0) * (h - 1) / (y1 - y0),
                    (EV_SYN, 0, Some(_)) => fb.rect(x - 6, y - 6, 12, 12, (255, 200, 60)),
                    _ => {}
                }
            }
        }
    }
    println!("timeout: bye");
}
