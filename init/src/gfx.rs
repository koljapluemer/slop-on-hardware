//! Framebuffer, software canvas (anti-aliased shapes) and text via fontdue.

use crate::arabic;
use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::io::AsRawFd;
use std::path::Path;

pub const W: i32 = 540;
pub const H: i32 = 960;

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
    pub fn luma(self) -> f32 {
        0.2126 * self.0 as f32 + 0.7152 * self.1 as f32 + 0.0722 * self.2 as f32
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
            self.px[row + x.max(0) as usize..row + (x + w).min(W) as usize].fill(c);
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

const SRCS: [&[u8]; 6] = [
    include_bytes!("../assets/fonts/NotoSans-Regular.ttf"),
    include_bytes!("../assets/fonts/NotoSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/NotoSans-Bold.ttf"),
    include_bytes!("../assets/fonts/NotoSansSC-Regular.otf"),
    include_bytes!("../assets/fonts/NotoSansSC-Bold.otf"),
    include_bytes!("../assets/fonts/NotoNaskhArabic-Regular.ttf"),
];

pub struct Fonts {
    fonts: Vec<Font>,
    cache: HashMap<(u8, char, u16), (Metrics, Vec<u8>)>,
}

const ARABIC_FACE: u8 = 5;

impl Fonts {
    /// Per-face parse times (for `/init bench`).
    pub fn bench() -> Vec<std::time::Duration> {
        SRCS.iter()
            .map(|b| {
                let t = std::time::Instant::now();
                let _ = Font::from_bytes(*b, FontSettings::default());
                t.elapsed()
            })
            .collect()
    }

    /// fontdue parses every outline up front: ~200 ms for all faces at boot
    /// with dlmalloc (twice that with musl's malloc, whose lock also makes
    /// parsing the faces on parallel threads slower, not faster).
    pub fn load() -> Fonts {
        let fonts = SRCS.iter().map(|b| Font::from_bytes(*b, FontSettings::default()).expect("embedded font")).collect();
        Fonts { fonts, cache: HashMap::new() }
    }

    fn font(&self, face: usize) -> &Font {
        &self.fonts[face]
    }

    /// Latin/Cyrillic face for the weight, falling back to the CJK face;
    /// Arabic has a single (regular) face.
    fn face(&self, c: char, w: Wt) -> u8 {
        let i = w as usize;
        if arabic::is_arabic(c) {
            ARABIC_FACE
        } else if c == ' ' || self.font(i).lookup_glyph_index(c) != 0 {
            i as u8
        } else if w == Wt::Regular {
            3
        } else {
            4
        }
    }

    fn glyph(&mut self, c: char, w: Wt, px: f32) -> &(Metrics, Vec<u8>) {
        let f = self.face(c, w);
        let font = &self.fonts[f as usize];
        self.cache
            .entry((f, c, (px * 4.0) as u16))
            .or_insert_with(|| font.rasterize(c, px))
    }

    pub fn width(&mut self, s: &str, w: Wt, px: f32) -> f32 {
        match arabic::shape(s) {
            Some(clusters) => clusters.iter().map(|(c, _)| self.glyph(*c, w, px).0.advance_width).sum(),
            None => s.chars().map(|c| self.glyph(c, w, px).0.advance_width).sum(),
        }
    }

    fn blit(cv: &mut Canvas, gx: i32, gy: i32, m: &Metrics, bmp: &[u8], col: Rgb) {
        for row in 0..m.height {
            for col_ in 0..m.width {
                let a = bmp[row * m.width + col_];
                if a > 0 {
                    cv.put(gx + col_ as i32, gy + row as i32, col, a as f32 / 255.0);
                }
            }
        }
    }

    /// Draw `s` with its baseline at `base`; returns the advance width.
    /// Text containing Arabic is shaped and laid out right-to-left.
    pub fn draw(&mut self, cv: &mut Canvas, x: f32, base: f32, s: &str, w: Wt, px: f32, col: Rgb) -> f32 {
        let clusters = arabic::shape(s).unwrap_or_else(|| s.chars().map(|c| (c, Vec::new())).collect());
        let mut pen = x;
        for (c, marks) in clusters {
            let (m, bmp) = self.glyph(c, w, px);
            let m = *m;
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (base - m.height as f32 - m.ymin as f32).round() as i32;
            Self::blit(cv, gx, gy, &m, bmp, col);
            if !marks.is_empty() {
                // No GPOS: centre each mark over the base's ink and stack it
                // above (or below) whatever is already there.
                let cx = pen + m.xmin as f32 + m.width as f32 / 2.0;
                let gap = (px * 0.06).max(1.0);
                let mut above = (m.ymin + m.height as i32) as f32;
                let mut below = (m.ymin as f32).min(0.0);
                for mk in marks {
                    let (mm, mbmp) = self.glyph(mk, w, px);
                    let mx = (cx - mm.width as f32 / 2.0).round() as i32;
                    if arabic::is_below(mk) {
                        Self::blit(cv, mx, (base - below + gap).round() as i32, mm, mbmp, col);
                        below -= gap + mm.height as f32;
                    } else {
                        Self::blit(cv, mx, (base - above - gap - mm.height as f32).round() as i32, mm, mbmp, col);
                        above += gap + mm.height as f32;
                    }
                }
            }
            pen += m.advance_width;
        }
        pen - x
    }

    /// Largest size in [min_px, max_px] at which `s` fits in `max_w`, wrapping
    /// onto at most `max_lines` lines if needed. Returns (px, lines).
    pub fn fit(&mut self, s: &str, w: Wt, max_px: f32, min_px: f32, max_w: f32, max_lines: usize) -> (f32, Vec<String>) {
        let mut px = max_px;
        loop {
            if self.width(s, w, px) <= max_w {
                return (px, vec![s.to_string()]);
            }
            let lines = self.wrap(s, w, px, max_w);
            if lines.len() <= max_lines && lines.iter().all(|l| self.width(l, w, px) <= max_w) {
                return (px, lines);
            }
            if px <= min_px {
                return (px, lines);
            }
            px = (px * 0.92).max(min_px);
        }
    }

    fn wrap(&mut self, s: &str, w: Wt, px: f32, max_w: f32) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in s.split(' ') {
            let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if !cur.is_empty() && self.width(&cand, w, px) > max_w {
                lines.push(std::mem::replace(&mut cur, word.to_string()));
            } else {
                cur = cand;
            }
        }
        lines.push(cur);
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
}

impl Fb {
    pub fn open() -> io::Result<Fb> {
        let path = ["/dev/fb0", "/dev/graphics/fb0"]
            .into_iter()
            .find(|p| Path::new(p).exists())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no fb0"))?;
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
            // sprdfb leaves fix.line_length at 0; derive it from the virtual width
            line_len = var[2] as usize * bpp as usize / 8;
        }
        crate::log(&format!("fb {path}: {w}x{h} virt {}x{} bpp {bpp} line {line_len} smem {smem_len}", var[2], var[3]));
        if bpp != 32 || w as i32 != W || h as i32 != H {
            return Err(io::Error::new(io::ErrorKind::Unsupported, format!("{w}x{h}@{bpp}")));
        }
        let ptr = unsafe {
            libc::mmap(std::ptr::null_mut(), smem_len, libc::PROT_READ | libc::PROT_WRITE,
                       libc::MAP_SHARED, fd, 0)
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let mem = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u32, smem_len / 4) };
        Ok(Fb { _file: file, fd, mem, var, w, h, stride: line_len / 4 })
    }

    /// The panel's real layout is R in the low byte (sprdfb reports otherwise).
    #[inline]
    fn pixel(c: Rgb) -> u32 {
        c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16
    }

    /// Command-mode panel: nothing reaches the screen without a pan.
    pub fn present(&mut self) {
        self.var[4] = 0; // xoffset
        self.var[5] = 0; // yoffset
        unsafe { libc::ioctl(self.fd, FBIOPAN_DISPLAY as _, self.var.as_mut_ptr()) };
    }

    pub fn blit(&mut self, cv: &Canvas) {
        for y in 0..self.h {
            let src = &cv.px[y * self.w..(y + 1) * self.w];
            let dst = &mut self.mem[y * self.stride..y * self.stride + self.w];
            for (d, s) in dst.iter_mut().zip(src) {
                *d = Self::pixel(*s);
            }
        }
        self.present();
    }

    /// Boot-stage display: R|G|B test stripes on top, stage colour below.
    pub fn stage(&mut self, c: Rgb) {
        let (w, h) = (self.w, self.h);
        let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, c: Rgb| {
            for y in y0..y1 {
                self.mem[y * self.stride + x0..y * self.stride + x1].fill(Self::pixel(c));
            }
        };
        fill(0, 0, w / 3, h / 3, Rgb(255, 0, 0));
        fill(w / 3, 0, 2 * w / 3, h / 3, Rgb(0, 255, 0));
        fill(2 * w / 3, 0, w, h / 3, Rgb(0, 0, 255));
        fill(0, h / 3, w, h, c);
        self.present();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The embedded fonts are subsets: every glyph a deck needs must be in them
    /// (rerun scripts/make-fonts.sh after editing decks).
    #[test]
    fn fonts_cover_decks() {
        let f = Fonts::load();
        for d in crate::deck::all() {
            for c in &d.cards {
                for s in [c.target, c.trans, c.english, d.native] {
                    let glyphs: Vec<char> = match arabic::shape(s) {
                        Some(cl) => cl.into_iter().flat_map(|(b, m)| std::iter::once(b).chain(m)).collect(),
                        None => s.chars().collect(),
                    };
                    for g in glyphs.into_iter().filter(|&g| g != ' ') {
                        let face = f.face(g, Wt::Regular) as usize;
                        assert!(f.font(face as usize).lookup_glyph_index(g) != 0, "{}: {s:?} needs U+{:04X}", d.key, g as u32);
                    }
                }
            }
        }
    }
}
