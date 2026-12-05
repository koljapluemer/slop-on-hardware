//! 2D drawing on the renderer's W×H 0x00RRGGBB image: anti-aliased rounded rectangles and
//! text (fontdue, NotoSans; adapted from the J2's gfx.rs, Latin only).
use brain3d::{blend, H, W};
use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;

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

/// Write `c` over pixel (x, y) with opacity `a` (0..=1).
#[inline]
pub fn put(img: &mut [u32], x: i32, y: i32, c: u32, a: f32) {
    if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 || a <= 0. {
        return;
    }
    let p = &mut img[y as usize * W + x as usize];
    *p = if a >= 1. { c } else { blend(*p, c, (a * 256.) as u32) };
}

/// Filled rounded rectangle with anti-aliased corners, at opacity `alpha`.
pub fn rrect(img: &mut [u32], x: i32, y: i32, w: i32, h: i32, r: f32, c: u32, alpha: f32) {
    let r = r.min(w as f32 / 2.).min(h as f32 / 2.);
    let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
    for yy in y.max(0)..(y + h).min(H as i32) {
        let py = yy as f32 + 0.5;
        let dy = (y0 + r - py).max(py - (y1 - r)).max(0.);
        for xx in x.max(0)..(x + w).min(W as i32) {
            let px = xx as f32 + 0.5;
            let dx = (x0 + r - px).max(px - (x1 - r)).max(0.);
            let a = if dx > 0. && dy > 0. { (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0., 1.) } else { 1. };
            put(img, xx, yy, c, a * alpha);
        }
    }
}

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
        let f = w as u8;
        let font = &self.fonts[f as usize];
        self.cache.entry((f, c, (px * 4.) as u16)).or_insert_with(|| font.rasterize(c, px))
    }

    pub fn width(&mut self, s: &str, w: Wt, px: f32) -> f32 {
        s.chars().map(|c| self.glyph(c, w, px).0.advance_width).sum()
    }

    /// Height of capital letters, for centring text vertically.
    pub fn cap_height(&mut self, w: Wt, px: f32) -> f32 {
        self.glyph('H', w, px).0.height as f32
    }

    /// Draw `s` with its baseline at `base`; returns the advance width.
    pub fn draw(&mut self, img: &mut [u32], x: f32, base: f32, s: &str, w: Wt, px: f32, col: u32, alpha: f32) -> f32 {
        let mut pen = x;
        for c in s.chars() {
            let (m, bmp) = self.glyph(c, w, px);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (base - m.height as f32 - m.ymin as f32).round() as i32;
            for row in 0..m.height {
                for cx in 0..m.width {
                    let a = bmp[row * m.width + cx];
                    if a > 0 {
                        put(img, gx + cx as i32, gy + row as i32, col, a as f32 / 255. * alpha);
                    }
                }
            }
            pen += m.advance_width;
        }
        pen - x
    }

    /// Largest size in [min_px, max_px] at which `s` fits in `max_w`, wrapping onto at most
    /// `max_lines` lines if needed. Returns (px, lines).
    pub fn fit(&mut self, s: &str, w: Wt, max_px: f32, min_px: f32, max_w: f32, max_lines: usize) -> (f32, Vec<String>) {
        let mut px = max_px;
        loop {
            let lines = self.wrap(s, w, px, max_w);
            if (lines.len() <= max_lines && lines.iter().all(|l| self.width(l, w, px) <= max_w)) || px <= min_px {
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
