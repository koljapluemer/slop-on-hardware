//! Framebuffer, software canvas (anti-aliased shapes) and text via fontdue.
//! Adapted from the J2's `fcinit` (Latin faces only).

use crate::photos::Image;
use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::io::AsRawFd;

pub const W: i32 = 720;
pub const H: i32 = 1280;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(v: u32) -> Rgb {
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    /// Blend from self towards `o` by t (0 = self, 1 = o).
    pub fn mix(self, o: Rgb, t: f32) -> Rgb {
        let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb(f(self.0, o.0), f(self.1, o.1), f(self.2, o.2))
    }
}

// ---- canvas -----------------------------------------------------------------
pub struct Canvas {
    pub px: Vec<Rgb>,
}

impl Canvas {
    pub fn new() -> Canvas {
        Canvas { px: vec![Rgb(0, 0, 0); (W * H) as usize] }
    }

    pub fn clear(&mut self, c: Rgb) {
        self.px.fill(c);
    }

    #[inline]
    pub fn put(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if x < 0 || y < 0 || x >= W || y >= H || a <= 0.0 {
            return;
        }
        let p = &mut self.px[(y * W + x) as usize];
        *p = if a >= 1.0 { c } else { p.mix(c, a) };
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        for yy in y.max(0)..(y + h).min(H) {
            let row = (yy * W) as usize;
            self.px[row + x.max(0) as usize..row + (x + w).min(W).max(0) as usize].fill(c);
        }
    }

    /// Filled rounded rectangle with anti-aliased corners.
    pub fn rrect(&mut self, x: i32, y: i32, w: i32, h: i32, r: f32, c: Rgb) {
        let r = r.min(w as f32 / 2.0).min(h as f32 / 2.0);
        let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
        for yy in y.max(0)..(y + h).min(H) {
            let py = yy as f32 + 0.5;
            let dy = (y0 + r - py).max(py - (y1 - r)).max(0.0);
            for xx in x.max(0)..(x + w).min(W) {
                let px = xx as f32 + 0.5;
                let dx = (x0 + r - px).max(px - (x1 - r)).max(0.0);
                let a = if dx > 0.0 && dy > 0.0 {
                    (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                self.put(xx, yy, c, a);
            }
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgb) {
        for yy in (cy - r - 1.0) as i32..=(cy + r + 1.0) as i32 {
            for xx in (cx - r - 1.0) as i32..=(cx + r + 1.0) as i32 {
                let d = ((xx as f32 + 0.5 - cx).powi(2) + (yy as f32 + 0.5 - cy).powi(2)).sqrt();
                self.put(xx, yy, c, (r - d + 0.5).clamp(0.0, 1.0));
            }
        }
    }
}

// ---- text -------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Wt {
    Regular = 0,
    SemiBold = 1,
    Bold = 2,
}

const SRCS: [&[u8]; 3] = [
    include_bytes!("../assets/fonts/NotoSans-Regular.ttf"),
    include_bytes!("../assets/fonts/NotoSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/NotoSans-Bold.ttf"),
];

pub struct Fonts {
    fonts: Vec<Font>,
    cache: HashMap<(u8, char, u16), (Metrics, Vec<u8>)>,
}

impl Fonts {
    pub fn load() -> Fonts {
        let fonts = SRCS.iter().map(|b| Font::from_bytes(*b, FontSettings::default()).expect("embedded font")).collect();
        Fonts { fonts, cache: HashMap::new() }
    }

    fn glyph(&mut self, c: char, w: Wt, px: f32) -> &(Metrics, Vec<u8>) {
        let font = &self.fonts[w as usize];
        self.cache.entry((w as u8, c, (px * 4.0) as u16)).or_insert_with(|| font.rasterize(c, px))
    }

    pub fn width(&mut self, s: &str, w: Wt, px: f32) -> f32 {
        s.chars().map(|c| self.glyph(c, w, px).0.advance_width).sum()
    }

    /// Draw `s` with its baseline at `base`, blended at opacity `alpha`; returns the advance width.
    pub fn draw_a(&mut self, cv: &mut Canvas, x: f32, base: f32, s: &str, w: Wt, px: f32, col: Rgb, alpha: f32) -> f32 {
        let mut pen = x;
        for c in s.chars() {
            let (m, bmp) = self.glyph(c, w, px);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (base - m.height as f32 - m.ymin as f32).round() as i32;
            for row in 0..m.height {
                for col_ in 0..m.width {
                    let a = bmp[row * m.width + col_];
                    if a > 0 {
                        cv.put(gx + col_ as i32, gy + row as i32, col, a as f32 / 255.0 * alpha);
                    }
                }
            }
            pen += m.advance_width;
        }
        pen - x
    }

    pub fn draw(&mut self, cv: &mut Canvas, x: f32, base: f32, s: &str, w: Wt, px: f32, col: Rgb) -> f32 {
        self.draw_a(cv, x, base, s, w, px, col, 1.0)
    }

    /// Draw `s` centred on `cx`.
    pub fn draw_c(&mut self, cv: &mut Canvas, cx: f32, base: f32, s: &str, w: Wt, px: f32, col: Rgb) {
        let x = (cx - self.width(s, w, px) / 2.0).round();
        self.draw(cv, x, base, s, w, px, col);
    }

    /// Greedy word wrap of `s` into lines no wider than `max_w`.
    pub fn wrap(&mut self, s: &str, w: Wt, px: f32, max_w: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in s.split_whitespace() {
            let cand = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if self.width(&cand, w, px) <= max_w {
                line = cand;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if self.width(word, w, px) <= max_w {
                line.push_str(word);
                continue;
            }
            let mut width = 0.0;
            for c in word.chars() {
                let advance = self.glyph(c, w, px).0.advance_width;
                if width + advance > max_w && !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    width = 0.0;
                }
                line.push(c);
                width += advance;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        lines
    }
}

// ---- framebuffer ------------------------------------------------------------
const FBIOGET_VSCREENINFO: u32 = 0x4600;
const FBIOGET_FSCREENINFO: u32 = 0x4602;
const FBIOPAN_DISPLAY: u32 = 0x4606;
const FBIOBLANK: u32 = 0x4611;

pub struct Fb {
    _file: File,
    fd: i32,
    mem: &'static mut [u32],
    var: [u32; 40], // struct fb_var_screeninfo
    w: usize,
    h: usize,
    stride: usize, // in pixels
    pages: usize,
    page: usize,
    /// Bit offsets of red, green, blue in a pixel, from the driver.
    shift: (u32, u32, u32),
}

impl Fb {
    pub fn open() -> io::Result<Fb> {
        let path = "/dev/fb0";
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let fd = file.as_raw_fd();
        let mut var = [0u32; 40];
        let mut fix = [0u8; 128];
        unsafe {
            if libc::ioctl(fd, FBIOGET_VSCREENINFO as _, var.as_mut_ptr()) != 0
                || libc::ioctl(fd, FBIOGET_FSCREENINFO as _, fix.as_mut_ptr()) != 0
            {
                return Err(io::Error::last_os_error());
            }
            libc::ioctl(fd, FBIOBLANK as _, 0); // FB_BLANK_UNBLANK
        }
        let smem_len = u32::from_ne_bytes(fix[20..24].try_into().unwrap()) as usize;
        let (w, h, bpp) = (var[0] as usize, var[1] as usize, var[6]);
        let mut line_len = u32::from_ne_bytes(fix[48..52].try_into().unwrap()) as usize;
        if line_len == 0 {
            line_len = var[2] as usize * bpp as usize / 8;
        }
        // red/green/blue fb_bitfield: offset, length, msb_right at var[8..17]
        let shift = (var[8], var[11], var[14]);
        let pages = (var[3] as usize / h).min(smem_len / (line_len * h)).max(1);
        crate::log(&format!(
            "fb {path}: {w}x{h} virt {}x{} bpp {bpp} line {line_len} smem {smem_len} rgb offsets {shift:?} pages {pages}",
            var[2], var[3]
        ));
        if bpp != 32 || w as i32 != W || h as i32 != H {
            return Err(io::Error::new(io::ErrorKind::Unsupported, format!("{w}x{h}@{bpp}")));
        }
        let ptr = unsafe {
            libc::mmap(std::ptr::null_mut(), smem_len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0)
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let mem = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u32, smem_len / 4) };
        Ok(Fb { _file: file, fd, mem, var, w, h, stride: line_len / 4, pages, page: 0, shift })
    }

    /// Draw into the page that isn't shown, then pan to it (no tearing).
    pub fn blit(&mut self, cv: &Canvas) {
        self.blit_with_viewfinder(cv, None);
    }

    pub fn blit_with_viewfinder(&mut self, cv: &Canvas, frame: Option<&Image>) {
        let next = (self.page + 1) % self.pages;
        let base = next * self.h * self.stride;
        let (s0, s1, s2) = self.shift;
        let pixel = |c: &Rgb| (c.0 as u32) << s0 | (c.1 as u32) << s1 | (c.2 as u32) << s2;
        let mut first_canvas_row = 0;
        if let Some(frame) = frame {
            const VIEWFINDER_HEIGHT: usize = 1010;
            let (src_w, src_h) = (frame.w as usize, frame.h as usize);
            let width = self.w.min(VIEWFINDER_HEIGHT * src_w / src_h);
            let height = width * src_h / src_w;
            let (left, top) = ((self.w - width) / 2, (VIEWFINDER_HEIGHT - height) / 2);
            let source_x: Vec<_> = (0..width).map(|x| x * src_w / width).collect();
            let mut row = vec![0; self.w];
            let mut last_src_y = src_h;
            for y in 0..VIEWFINDER_HEIGHT {
                if (top..top + height).contains(&y) {
                    let src_y = (y - top) * src_h / height;
                    if src_y != last_src_y {
                        let src = &frame.px[src_y * src_w..(src_y + 1) * src_w];
                        for (dst, &x) in row[left..left + width].iter_mut().zip(&source_x) {
                            *dst = pixel(&src[x]);
                        }
                        last_src_y = src_y;
                    }
                } else if y == top + height {
                    row.fill(0);
                }
                let dst = base + y * self.stride;
                self.mem[dst..dst + self.w].copy_from_slice(&row);
            }
            first_canvas_row = VIEWFINDER_HEIGHT;
        }
        for y in first_canvas_row..self.h {
            let src = &cv.px[y * self.w..(y + 1) * self.w];
            let row = base + y * self.stride;
            for (d, c) in self.mem[row..row + self.w].iter_mut().zip(src) {
                *d = pixel(c);
            }
        }
        self.page = next;
        self.var[4] = 0; // xoffset
        self.var[5] = (next * self.h) as u32; // yoffset
        unsafe { libc::ioctl(self.fd, FBIOPAN_DISPLAY as _, self.var.as_mut_ptr()) };
    }

    /// Boot-stage display without a canvas: R|G|B test stripes on top, stage colour below.
    pub fn stage(&mut self, c: Rgb) {
        let mut cv = Canvas::new();
        let (w, h) = (W, H);
        cv.rect(0, 0, w / 3, h / 3, Rgb(255, 0, 0));
        cv.rect(w / 3, 0, w / 3, h / 3, Rgb(0, 255, 0));
        cv.rect(2 * w / 3, 0, w - 2 * w / 3, h / 3, Rgb(0, 0, 255));
        cv.rect(0, h / 3, w, h - h / 3, c);
        self.blit(&cv);
    }
}
