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

/// Embedded faces: Latin/Cyrillic/Vietnamese in three weights, and Arabic.
/// The CJK faces come from the SD card (the PC subsets them to the decks).
const SRCS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/NotoSans-Regular.ttf"),
    include_bytes!("../assets/fonts/NotoSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/NotoSans-Bold.ttf"),
    include_bytes!("../assets/fonts/NotoNaskhArabic-Regular.ttf"),
];
const ARABIC_FACE: u8 = 3;
/// CJK Regular, Bold: file names in the fonts dir, and their face numbers.
const CJK_FILES: [&str; 2] = ["NotoSansSC-Regular.otf", "NotoSansSC-Bold.otf"];
const CJK_FACE: u8 = 4;
/// Extra faces in the fonts dir (`scripts/sync.py` subsets system fonts to the characters
/// the other faces lack), tried in name order before a character is drawn as a box.
const FALLBACK_PREFIX: &str = "Fallback-";

/// A run of text in one weight; a row of them is drawn left to right.
pub type Run = (String, Wt);

pub struct Fonts {
    fonts: Vec<Font>,
    /// fonts[fallback..] are the fallback faces; before them, the embedded and CJK faces
    fallback: usize,
    cache: HashMap<(u8, char, u16), (Metrics, Vec<u8>)>,
}

impl Fonts {
    /// Per-face parse times of the embedded faces (for `/init bench`).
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
    /// `cjk_dir` holds the CJK and fallback faces; without them that text draws as boxes.
    pub fn load(cjk_dir: &Path) -> Fonts {
        let mut fonts: Vec<Font> =
            SRCS.iter().map(|b| Font::from_bytes(*b, FontSettings::default()).expect("embedded font")).collect();
        for f in CJK_FILES {
            match std::fs::read(cjk_dir.join(f)).map_err(|e| e.to_string())
                .and_then(|b| Font::from_bytes(b, FontSettings::default()).map_err(str::to_string)) {
                Ok(font) => fonts.push(font),
                Err(e) => {
                    crate::log(&format!("font {f}: {e}"));
                    break;
                }
            }
        }
        let fallback = fonts.len();
        let mut extra: Vec<_> = std::fs::read_dir(cjk_dir)
            .map(|rd| rd.flatten().map(|e| e.path())
                .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(FALLBACK_PREFIX)))
                .collect())
            .unwrap_or_default();
        extra.sort();
        for p in extra.into_iter().take(usize::from(u8::MAX) - fallback) {
            match std::fs::read(&p).map_err(|e| e.to_string())
                .and_then(|b| Font::from_bytes(b, FontSettings::default()).map_err(str::to_string)) {
                Ok(font) => fonts.push(font),
                Err(e) => crate::log(&format!("font {}: {e}", p.display())),
            }
        }
        Fonts { fonts, fallback, cache: HashMap::new() }
    }

    fn font(&self, face: usize) -> &Font {
        &self.fonts[face]
    }

    /// Latin/Cyrillic face for the weight, then the CJK face, then the fallback faces;
    /// Arabic has a single (regular) face. With no face for `c`, the CJK face's box if
    /// it's there, else the Latin one's.
    fn face(&self, c: char, w: Wt) -> u8 {
        let i = w as usize;
        let cjk = (CJK_FACE + u8::from(w != Wt::Regular)) as usize;
        let has_cjk = cjk < self.fallback;
        let has = |f: usize| self.font(f).lookup_glyph_index(c) != 0;
        if arabic::is_arabic(c) {
            return ARABIC_FACE;
        }
        if c == ' ' || has(i) {
            return i as u8;
        }
        if has_cjk && has(cjk) {
            return cjk as u8;
        }
        match (self.fallback..self.fonts.len()).find(|&f| has(f)) {
            Some(f) => f as u8,
            None if has_cjk => cjk as u8,
            None => i as u8,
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

    pub fn row_width(&mut self, row: &[Run], px: f32) -> f32 {
        row.iter().map(|(t, w)| self.width(t, *w, px)).sum()
    }

    /// Draw a row of runs with its centre at `cx`.
    pub fn draw_row_c(&mut self, cv: &mut Canvas, cx: f32, base: f32, row: &[Run], px: f32, col: Rgb) {
        let mut x = (cx - self.row_width(row, px) / 2.0).round();
        for (t, w) in row {
            x += self.draw(cv, x, base, t, *w, px, col);
        }
    }

    /// Largest size in [min_px, max_px] at which `runs` fit in `max_w`, wrapping
    /// onto at most `max_lines` rows if needed. Returns (px, rows).
    pub fn fit(&mut self, runs: &[Run], max_px: f32, min_px: f32, max_w: f32, max_lines: usize) -> (f32, Vec<Vec<Run>>) {
        let mut px = max_px;
        loop {
            let rows = self.wrap(runs, px, max_w);
            if px <= min_px
                || (rows.len() <= max_lines && rows.iter().all(|r| self.row_width(r, px) <= max_w))
            {
                return (px, rows);
            }
            px = (px * 0.92).max(min_px);
        }
    }

    /// Greedy word wrap; a word may consist of runs in several weights.
    fn wrap(&mut self, runs: &[Run], px: f32, max_w: f32) -> Vec<Vec<Run>> {
        fn push(row: &mut Vec<Run>, t: &str, w: Wt) {
            match row.last_mut() {
                Some(last) if last.1 == w => last.0.push_str(t),
                _ => row.push((t.to_string(), w)),
            }
        }
        let mut words: Vec<Vec<Run>> = vec![Vec::new()];
        for (t, w) in runs {
            for (k, part) in t.split(' ').enumerate() {
                if k > 0 {
                    words.push(Vec::new());
                }
                if !part.is_empty() {
                    push(words.last_mut().unwrap(), part, *w);
                }
            }
        }
        words.retain(|w| !w.is_empty());
        let mut rows = Vec::new();
        let mut row: Vec<Run> = Vec::new();
        let mut row_w = 0.0;
        for word in words {
            let ww = self.row_width(&word, px);
            if !row.is_empty() {
                // the space takes the weight of the text before it, so runs merge
                let sw = row.last().unwrap().1;
                let space = self.width(" ", sw, px);
                if row_w + space + ww > max_w {
                    rows.push(std::mem::take(&mut row));
                    row_w = 0.0;
                } else {
                    push(&mut row, " ", sw);
                    row_w += space;
                }
            }
            for (t, w) in word {
                push(&mut row, &t, w);
            }
            row_w += ww;
        }
        if !row.is_empty() || rows.is_empty() {
            rows.push(row);
        }
        rows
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

    /// Every glyph the fixture decks need is in the embedded faces or the
    /// fixture's CJK subset (`scripts/sync.py` checks real decks the same way).
    #[test]
    fn fonts_cover_fixture() {
        let dir = crate::store::fixture();
        let f = Fonts::load(&dir.join("fonts"));
        assert_eq!(f.fonts.len(), 6, "fixture CJK fonts missing");
        for d in crate::deck::load(&dir.join("decks")) {
            for c in &d.cards {
                for s in [c.front.as_str(), c.back.as_str(), &d.native] {
                    let glyphs: Vec<char> = match arabic::shape(s) {
                        Some(cl) => cl.into_iter().flat_map(|(b, m)| std::iter::once(b).chain(m)).collect(),
                        None => s.chars().collect(),
                    };
                    for g in glyphs.into_iter().filter(|&g| !g.is_whitespace() && g != '#' && g != '*') {
                        let face = f.face(g, Wt::Regular) as usize;
                        assert!(f.font(face).lookup_glyph_index(g) != 0, "{}: {s:?} needs U+{:04X}", d.key, g as u32);
                    }
                }
            }
        }
    }

    /// A character only a fallback face has is drawn from it; one no face has from Latin.
    #[test]
    fn fallback_faces() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/fallback-fonts");
        let f = Fonts::load(&dir);
        assert_eq!(f.fonts.len(), f.fallback + 1, "fallback face not loaded");
        let star = f.face('★', Wt::Bold) as usize;
        assert_eq!(star, f.fallback);
        assert!(f.font(star).lookup_glyph_index('★') != 0);
        assert_eq!(f.face('a', Wt::Bold), Wt::Bold as u8);
        assert_eq!(f.face('\u{10FFFD}', Wt::Regular), Wt::Regular as u8);
        assert_eq!(Fonts::load(Path::new("/nonexistent")).face('★', Wt::Regular), Wt::Regular as u8);
    }

    #[test]
    fn wrap_runs() {
        let mut f = Fonts::load(Path::new("/nonexistent"));
        let runs = vec![("new".to_string(), Wt::Bold), (" word and more".to_string(), Wt::Regular)];
        let rows = f.wrap(&runs, 30.0, 10_000.0);
        // the space takes the weight of the text before it
        assert_eq!(rows, vec![vec![("new ".to_string(), Wt::Bold), ("word and more".to_string(), Wt::Regular)]]);
        let w = f.row_width(&runs, 30.0);
        let rows = f.wrap(&runs, 30.0, w * 0.6);
        assert!(rows.len() == 2 && rows[0][0].1 == Wt::Bold, "{rows:?}");
        assert_eq!(rows.concat().iter().map(|r| r.0.as_str()).collect::<String>().replace(' ', ""), "newwordandmore");
        assert_eq!(f.wrap(&[], 30.0, 100.0), vec![Vec::<Run>::new()]);
    }
}
