//! Software canvas in the framebuffer's own XRGB layout, anti-aliased shapes,
//! cached text via fontdue, and the framebuffer itself.

use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::io::AsRawFd;

pub const W: i32 = 1024;
pub const H: i32 = 768;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(v: u32) -> Rgb {
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    pub fn mix(self, o: Rgb, t: f32) -> Rgb {
        let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb(f(self.0, o.0), f(self.1, o.1), f(self.2, o.2))
    }
    pub fn luma(self) -> f32 {
        0.2126 * self.0 as f32 + 0.7152 * self.1 as f32 + 0.0722 * self.2 as f32
    }
    #[inline]
    fn px(self) -> u32 {
        (self.0 as u32) << 16 | (self.1 as u32) << 8 | self.2 as u32
    }
    #[inline]
    fn from_px(p: u32) -> Rgb {
        Rgb((p >> 16) as u8, (p >> 8) as u8, p as u8)
    }
}

// ---- canvas -----------------------------------------------------------------
pub struct Canvas {
    pub px: Vec<u32>, // 0x00RRGGBB, W*H
}

impl Canvas {
    pub fn new() -> Canvas {
        Canvas { px: vec![0; (W * H) as usize] }
    }

    pub fn clear(&mut self, c: Rgb) {
        self.px.fill(c.px());
    }

    #[inline]
    pub fn put(&mut self, x: i32, y: i32, c: Rgb, a: u32) {
        if x < 0 || y < 0 || x >= W || y >= H || a == 0 {
            return;
        }
        let p = &mut self.px[(y * W + x) as usize];
        *p = if a >= 255 {
            c.px()
        } else {
            let o = Rgb::from_px(*p);
            let f = |s: u8, d: u8| ((s as u32 * a + d as u32 * (255 - a)) / 255) as u8;
            Rgb(f(c.0, o.0), f(c.1, o.1), f(c.2, o.2)).px()
        };
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        let (x0, x1) = (x.max(0), (x + w).min(W));
        if x0 >= x1 {
            return;
        }
        for yy in y.max(0)..(y + h).min(H) {
            let row = (yy * W) as usize;
            self.px[row + x0 as usize..row + x1 as usize].fill(c.px());
        }
    }

    /// Filled rounded rectangle; only the corner pixels are computed per pixel.
    pub fn rrect(&mut self, x: i32, y: i32, w: i32, h: i32, r: f32, c: Rgb) {
        if w <= 0 || h <= 0 {
            return;
        }
        let r = r.min(w as f32 / 2.0).min(h as f32 / 2.0).max(0.0);
        let ri = r.ceil() as i32;
        if ri == 0 {
            return self.rect(x, y, w, h, c);
        }
        // straight middle band and the side strips between the corners
        self.rect(x, y + ri, w, h - 2 * ri, c);
        self.rect(x + ri, y, w - 2 * ri, ri, c);
        self.rect(x + ri, y + h - ri, w - 2 * ri, ri, c);
        let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
        for (cx0, cy0) in [(x, y), (x + w - ri, y), (x, y + h - ri), (x + w - ri, y + h - ri)] {
            for yy in cy0..cy0 + ri {
                let py = yy as f32 + 0.5;
                let dy = (y0 + r - py).max(py - (y1 - r)).max(0.0);
                for xx in cx0..cx0 + ri {
                    let px = xx as f32 + 0.5;
                    let dx = (x0 + r - px).max(px - (x1 - r)).max(0.0);
                    let a = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                    self.put(xx, yy, c, (a * 255.0) as u32);
                }
            }
        }
    }

    /// Rounded outline of thickness `t` (drawn as two rrects: needs `bg` inside).
    pub fn rframe(&mut self, x: i32, y: i32, w: i32, h: i32, r: f32, t: i32, c: Rgb, inner: Rgb) {
        self.rrect(x, y, w, h, r, c);
        self.rrect(x + t, y + t, w - 2 * t, h - 2 * t, (r - t as f32).max(0.0), inner);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgb) {
        for yy in (cy - r - 1.0) as i32..=(cy + r + 1.0) as i32 {
            for xx in (cx - r - 1.0) as i32..=(cx + r + 1.0) as i32 {
                let d = ((xx as f32 + 0.5 - cx).powi(2) + (yy as f32 + 0.5 - cy).powi(2)).sqrt();
                self.put(xx, yy, c, ((r - d + 0.5).clamp(0.0, 1.0) * 255.0) as u32);
            }
        }
    }

    /// Anti-aliased thick line segment (capsule).
    pub fn line(&mut self, ax: f32, ay: f32, bx: f32, by: f32, th: f32, c: Rgb) {
        let r = th / 2.0;
        let (minx, maxx) = (ax.min(bx) - r - 1.0, ax.max(bx) + r + 1.0);
        let (miny, maxy) = (ay.min(by) - r - 1.0, ay.max(by) + r + 1.0);
        let (dx, dy) = (bx - ax, by - ay);
        let len2 = (dx * dx + dy * dy).max(1e-6);
        for yy in miny as i32..=maxy as i32 {
            for xx in minx as i32..=maxx as i32 {
                let (px, py) = (xx as f32 + 0.5, yy as f32 + 0.5);
                let t = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0);
                let d = ((px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)).sqrt();
                self.put(xx, yy, c, ((r - d + 0.5).clamp(0.0, 1.0) * 255.0) as u32);
            }
        }
    }
}

// ---- pixmaps ------------------------------------------------------------------
/// An image in the canvas's pixel format.
pub struct Pixmap {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

impl Pixmap {
    pub fn from_rgb(w: i32, h: i32, rgb: &[u8]) -> Option<Pixmap> {
        (w > 0 && h > 0 && rgb.len() == (w * h * 3) as usize).then(|| Pixmap {
            w,
            h,
            px: rgb.chunks_exact(3).map(|p| Rgb(p[0], p[1], p[2]).px()).collect(),
        })
    }

    /// Resized by averaging the source pixels under each target pixel.
    pub fn scaled(&self, w: i32, h: i32) -> Pixmap {
        let (w, h) = (w.max(1), h.max(1));
        let (fx, fy) = (self.w as f32 / w as f32, self.h as f32 / h as f32);
        let span = |i: i32, f: f32, n: i32| {
            let a = ((i as f32 * f) as i32).min(n - 1);
            (a, (((i + 1) as f32 * f).ceil() as i32).clamp(a + 1, n))
        };
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            let (y0, y1) = span(y, fy, self.h);
            for x in 0..w {
                let (x0, x1) = span(x, fx, self.w);
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                for yy in y0..y1 {
                    for &p in &self.px[(yy * self.w + x0) as usize..(yy * self.w + x1) as usize] {
                        r += p >> 16 & 0xff;
                        g += p >> 8 & 0xff;
                        b += p & 0xff;
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                px.push((r / n) << 16 | (g / n) << 8 | b / n);
            }
        }
        Pixmap { w, h, px }
    }
}

impl Canvas {
    /// Copies the part (sx, sy, w, h) of `img` to (x, y), mixed towards `tint` by `t` (0..1).
    pub fn pixmap(&mut self, img: &Pixmap, x: i32, y: i32, sx: i32, sy: i32, w: i32, h: i32, tint: Rgb, t: f32) {
        let a = (t.clamp(0.0, 1.0) * 256.0) as u32;
        let tint = [tint.0 as u32 * a, tint.1 as u32 * a, tint.2 as u32 * a];
        for yy in 0..h {
            let (dy, ry) = (y + yy, sy + yy);
            if dy < 0 || dy >= H || ry < 0 || ry >= img.h {
                continue;
            }
            for xx in 0..w {
                let (dx, rx) = (x + xx, sx + xx);
                if dx < 0 || dx >= W || rx < 0 || rx >= img.w {
                    continue;
                }
                let p = img.px[(ry * img.w + rx) as usize];
                let f = |s: u32, k: usize| ((s * (256 - a) + tint[k]) >> 8) & 0xff;
                self.px[(dy * W + dx) as usize] = f(p >> 16 & 0xff, 0) << 16 | f(p >> 8 & 0xff, 1) << 8 | f(p & 0xff, 2);
            }
        }
    }

    /// Rectangle outline of thickness `t`, outside-in from (x, y, w, h).
    pub fn outline(&mut self, x: i32, y: i32, w: i32, h: i32, t: i32, c: Rgb) {
        self.rect(x, y, w, t, c);
        self.rect(x, y + h - t, w, t, c);
        self.rect(x, y + t, t, h - 2 * t, c);
        self.rect(x + w - t, y + t, t, h - 2 * t, c);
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

    /// Draw `s` with its baseline at `base`; returns the advance width.
    pub fn draw(&mut self, cv: &mut Canvas, x: f32, base: f32, s: &str, w: Wt, px: f32, col: Rgb) -> f32 {
        let mut pen = x;
        for c in s.chars() {
            let (m, bmp) = self.glyph(c, w, px);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (base - m.height as f32 - m.ymin as f32).round() as i32;
            for row in 0..m.height {
                for cc in 0..m.width {
                    cv.put(gx + cc as i32, gy + row as i32, col, bmp[row * m.width + cc] as u32);
                }
            }
            pen += m.advance_width;
        }
        pen - x
    }

    /// Cut `s` to fit `max_w`, ending in an ellipsis.
    pub fn ellipsize(&mut self, s: &str, w: Wt, px: f32, max_w: f32) -> String {
        if self.width(s, w, px) <= max_w {
            return s.to_string();
        }
        let mut out: String = s.to_string();
        while !out.is_empty() && self.width(&format!("{out}…"), w, px) > max_w {
            out.pop();
        }
        format!("{}…", out.trim_end())
    }

    /// Word-wrap into lines of at most `max_w` (a word longer than a line is
    /// broken by characters).
    pub fn wrap(&mut self, s: &str, w: Wt, px: f32, max_w: f32) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in s.split(' ') {
            let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if self.width(&cand, w, px) <= max_w {
                cur = cand;
                continue;
            }
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            for ch in word.chars() {
                cur.push(ch);
                if self.width(&cur, w, px) > max_w && cur.chars().count() > 1 {
                    cur.pop();
                    lines.push(std::mem::replace(&mut cur, ch.to_string()));
                }
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        lines
    }

    /// Largest size in [min_px, max_px] at which `s` wraps into at most
    /// `max_lines` lines of `max_w`; the last line is ellipsized if even
    /// `min_px` does not fit.
    pub fn fit(&mut self, s: &str, w: Wt, max_px: f32, min_px: f32, max_w: f32, max_lines: usize) -> (f32, Vec<String>) {
        let mut px = max_px;
        loop {
            let lines = self.wrap(s, w, px, max_w);
            if lines.len() <= max_lines {
                return (px, lines);
            }
            if px <= min_px {
                let mut lines = lines;
                let rest = lines[max_lines - 1..].join(" ");
                lines.truncate(max_lines - 1);
                lines.push(self.ellipsize(&rest, w, px, max_w));
                return (px, lines);
            }
            px = (px - 1.0).max(min_px);
        }
    }
}

// ---- framebuffer ------------------------------------------------------------
const FBIOGET_VSCREENINFO: u32 = 0x4600;
const FBIOGET_FSCREENINFO: u32 = 0x4602;
const FBIOBLANK: u32 = 0x4611;

pub struct Fb {
    _file: File,
    mem: &'static mut [u32],
    stride: usize, // in pixels
    shift: [u32; 3],
}

impl Fb {
    pub fn open() -> io::Result<Fb> {
        let file = OpenOptions::new().read(true).write(true).open("/dev/fb0")?;
        let fd = file.as_raw_fd();
        let mut var = [0u32; 40];
        let mut fix = [0u8; 80];
        unsafe {
            if libc::ioctl(fd, FBIOGET_VSCREENINFO as _, var.as_mut_ptr()) != 0
                || libc::ioctl(fd, FBIOGET_FSCREENINFO as _, fix.as_mut_ptr()) != 0
            {
                return Err(io::Error::last_os_error());
            }
            libc::ioctl(fd, FBIOBLANK as _, 0);
        }
        let u32_at = |o: usize| u32::from_ne_bytes(fix[o..o + 4].try_into().unwrap()) as usize;
        // 32-bit ARM fb_fix_screeninfo: smem_len @20, line_length @44
        let (smem_len, mut line_len) = (u32_at(20), u32_at(44));
        let (w, h, bpp) = (var[0] as usize, var[1] as usize, var[6]);
        if line_len == 0 {
            line_len = var[2] as usize * bpp as usize / 8;
        }
        if bpp != 32 || w as i32 != W || h as i32 != H {
            return Err(io::Error::new(io::ErrorKind::Unsupported, format!("fb0 is {w}x{h}@{bpp}")));
        }
        let ptr = unsafe {
            libc::mmap(std::ptr::null_mut(), smem_len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0)
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let mem = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u32, smem_len / 4) };
        Ok(Fb { _file: file, mem, stride: line_len / 4, shift: [var[8], var[11], var[14]] })
    }

    pub fn blit(&mut self, cv: &Canvas) {
        let native = self.shift == [16, 8, 0];
        for y in 0..H as usize {
            let src = &cv.px[y * W as usize..(y + 1) * W as usize];
            let dst = &mut self.mem[y * self.stride..y * self.stride + W as usize];
            if native {
                dst.copy_from_slice(src);
            } else {
                for (d, &s) in dst.iter_mut().zip(src) {
                    let c = Rgb::from_px(s);
                    *d = (c.0 as u32) << self.shift[0] | (c.1 as u32) << self.shift[1] | (c.2 as u32) << self.shift[2];
                }
            }
        }
    }
}
