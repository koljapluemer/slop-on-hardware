//! notes: one plain-text file, sepia page, nothing else.
//! Draws straight to /dev/fb0, reads keys from the tty in raw mode.
//!
//!   notes FILE                  edit FILE (autosaves ~1 s after you stop typing)
//!   notes -n                    no storage: edit in RAM, show a warning
//!   notes --shot OUT.ppm FILE   render FILE to a 1280x800 image and exit (for testing)
//!
//! Keys: arrows, Home/End (fn+arrows), PgUp/PgDn, Backspace, fn+Backspace (delete),
//!       Alt+Backspace / Ctrl+W (delete word), Ctrl+S (save), Ctrl+Q (save and power off).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

#[global_allocator]
static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

static FONT_TTF: &[u8] = include_bytes!(env!("NOTES_FONT"));

// ---- look -------------------------------------------------------------------
const FONT_PX: f32 = 30.0; // ascent-to-descent height, like stb_truetype's ScaleForPixelHeight
const LINE_MUL: f32 = 1.6;
const COL_MAX: i32 = 740; // text column width in px
const BG: u32 = 0xF3EAD3;
const FG: u32 = 0x2B2520;
const MUTED: u32 = 0xA89880;

// ---- font -------------------------------------------------------------------
struct Glyph {
    adv: f32,
    w: i32,
    h: i32,
    xo: i32, // left edge relative to the pen
    yo: i32, // top edge relative to the baseline (negative = above)
    bmp: Vec<u8>,
}

struct Font {
    font: fontdue::Font,
    face: ttf_parser::Face<'static>, // for GPOS kerning, which fontdue does not read
    px: f32, // em size handed to fontdue
    cache: HashMap<char, Glyph>,
    kerns: HashMap<(char, char), f32>,
    ascent: i32,
    descent: i32,
}

impl Font {
    fn new() -> Font {
        let font = fontdue::Font::from_bytes(FONT_TTF, fontdue::FontSettings::default()).expect("embedded font");
        let lm = font.horizontal_line_metrics(1.0).expect("font has horizontal metrics");
        let px = FONT_PX / (lm.ascent - lm.descent);
        let face = ttf_parser::Face::parse(FONT_TTF, 0).expect("embedded font");
        Font {
            ascent: (lm.ascent * px) as i32,
            descent: (lm.descent * px) as i32,
            font,
            face,
            px,
            cache: HashMap::new(),
            kerns: HashMap::new(),
        }
    }

    fn glyph(&mut self, c: char) -> &Glyph {
        let (font, px) = (&self.font, self.px);
        self.cache.entry(c).or_insert_with(|| {
            let c = if font.lookup_glyph_index(c) == 0 { '?' } else { c };
            let (m, bmp) = font.rasterize(c, px);
            let (w, h) = (m.width as i32, m.height as i32);
            Glyph { adv: m.advance_width, w, h, xo: m.xmin, yo: -(h + m.ymin), bmp }
        })
    }

    /// advance from `prev` (or nothing, '\0') through `c`, kerning included
    fn step(&mut self, prev: char, c: char) -> f32 {
        self.kern(prev, c) + self.glyph(c).adv
    }

    fn kern(&mut self, a: char, b: char) -> f32 {
        if a == '\0' {
            return 0.0;
        }
        let (face, scale) = (&self.face, self.px / self.face.units_per_em() as f32);
        *self.kerns.entry((a, b)).or_insert_with(|| gpos_kern(face, a, b) as f32 * scale)
    }
}

/// x advance adjustment for the pair a b from the first GPOS pair lookup that has one,
/// in font units (what stb_truetype does)
fn gpos_kern(face: &ttf_parser::Face, a: char, b: char) -> i16 {
    use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
    let (Some(ga), Some(gb), Some(gpos)) = (face.glyph_index(a), face.glyph_index(b), face.tables().gpos) else {
        return 0;
    };
    for lookup in gpos.lookups {
        for sub in lookup.subtables.into_iter::<PositioningSubtable>() {
            let PositioningSubtable::Pair(pair) = sub else { continue };
            let v = match pair {
                PairAdjustment::Format1 { coverage, sets } => {
                    coverage.get(ga).and_then(|i| sets.get(i)).and_then(|set| set.get(gb))
                }
                PairAdjustment::Format2 { coverage, classes, matrix } => {
                    coverage.get(ga).and_then(|_| matrix.get((classes.0.get(ga), classes.1.get(gb))))
                }
            };
            if let Some((first, _)) = v {
                return first.x_advance;
            }
        }
    }
    0
}

// ---- utf-8 ------------------------------------------------------------------
/// decode the character at t[i]; invalid bytes come out as U+FFFD, one byte each
fn dec(t: &[u8], i: usize) -> (char, usize) {
    let c = t[i];
    let len = if c < 0x80 { 1 } else if c >> 5 == 6 { 2 } else if c >> 4 == 14 { 3 } else if c >> 3 == 30 { 4 } else { 0 };
    if len == 0 || i + len > t.len() {
        return ('\u{FFFD}', 1);
    }
    let mut v = if len == 1 { c as u32 } else { (c & (0x7F >> len)) as u32 };
    for &b in &t[i + 1..i + len] {
        if b & 0xC0 != 0x80 {
            return ('\u{FFFD}', 1);
        }
        v = v << 6 | (b & 0x3F) as u32;
    }
    (char::from_u32(v).unwrap_or('\u{FFFD}'), len)
}

fn prev_char(t: &[u8], mut i: usize) -> usize {
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && t[i] & 0xC0 == 0x80 {
        i -= 1;
    }
    i
}

// ---- canvas -----------------------------------------------------------------
struct Canvas {
    w: i32,
    h: i32,
    back: Vec<u32>, // XRGB8888, w*h
    font: Font,
}

impl Canvas {
    fn fill(&mut self, x0: i32, y0: i32, w: i32, h: i32, c: u32) {
        for y in y0.max(0)..(y0 + h).min(self.h) {
            for x in x0.max(0)..(x0 + w).min(self.w) {
                self.back[(y * self.w + x) as usize] = c;
            }
        }
    }

    fn draw_glyph(&mut self, c: char, x: i32, y: i32, col: u32) {
        let (r, g, b) = ((col >> 16 & 255) as i32, (col >> 8 & 255) as i32, (col & 255) as i32);
        let (cw, ch) = (self.w, self.h);
        let gl = self.font.glyph(c);
        for j in 0..gl.h {
            let py = y + gl.yo + j;
            if py < 0 || py >= ch {
                continue;
            }
            for i in 0..gl.w {
                let px = x + gl.xo + i;
                let a = gl.bmp[(j * gl.w + i) as usize] as i32;
                if a == 0 || px < 0 || px >= cw {
                    continue;
                }
                let d = &mut self.back[(py * cw + px) as usize];
                let (mut dr, mut dg, mut db) = ((*d >> 16 & 255) as i32, (*d >> 8 & 255) as i32, (*d & 255) as i32);
                dr += (r - dr) * a / 255;
                dg += (g - dg) * a / 255;
                db += (b - db) * a / 255;
                *d = (dr << 16 | dg << 8 | db) as u32;
            }
        }
    }

    /// draw s up to its first newline, baseline at `base`
    fn draw_text(&mut self, s: &[u8], x0: i32, base: i32, col: u32) {
        let mut x = x0 as f32;
        let mut prev = '\0';
        let mut i = 0;
        while i < s.len() {
            let (c, len) = dec(s, i);
            i += len;
            if c == '\n' {
                break;
            }
            let adv = self.font.step(prev, c);
            let kern = adv - self.font.glyph(c).adv;
            x += kern;
            if c != ' ' {
                self.draw_glyph(c, (x + 0.5) as i32, base, col);
            }
            x += adv - kern;
            prev = c;
        }
    }
}

// ---- editor -----------------------------------------------------------------
struct Ed {
    t: Vec<u8>,
    cur: usize,
    dirty: bool,
    goalx: Option<f32>, // x the cursor aims for when moving up and down
    path: Option<String>,
    notice: Option<&'static str>, // shown muted at the top, e.g. when not saving
    cv: Canvas,
    ls: Vec<usize>, // ls[k] = byte offset where visual line k starts
    colw: i32,
    left: i32,
    top: i32,
    lineh: i32,
    vis: usize,
    scroll: usize,
}

impl Ed {
    fn new(w: i32, h: i32) -> Ed {
        let colw = (w - 120).min(COL_MAX);
        let top = h / 9;
        let lineh = (FONT_PX * LINE_MUL) as i32;
        Ed {
            t: Vec::new(),
            cur: 0,
            dirty: false,
            goalx: None,
            path: None,
            notice: None,
            cv: Canvas { w, h, back: vec![BG; (w * h) as usize], font: Font::new() },
            ls: Vec::new(),
            colw,
            left: (w - colw) / 2,
            top,
            lineh,
            vis: ((h - 2 * top) / lineh).max(1) as usize,
            scroll: 0,
        }
    }

    fn insert(&mut self, s: &[u8]) {
        self.t.splice(self.cur..self.cur, s.iter().copied());
        self.cur += s.len();
        self.dirty = true;
        self.goalx = None;
    }

    fn erase(&mut self, a: usize, b: usize) {
        if a >= b {
            return;
        }
        self.t.drain(a..b);
        self.cur = a;
        self.dirty = true;
        self.goalx = None;
    }

    // ---- layout ----
    fn measure(&mut self, a: usize, b: usize) -> f32 {
        let (t, f) = (&self.t, &mut self.cv.font);
        let (mut x, mut prev, mut i) = (0.0, '\0', a);
        while i < b {
            let (c, len) = dec(t, i);
            x += f.step(prev, c);
            prev = c;
            i += len;
        }
        x
    }

    fn layout(&mut self) {
        self.ls.clear();
        let n = self.t.len();
        let (mut start, mut brk, mut i) = (0, 0, 0); // brk: offset just after the last space on this line
        let (mut x, mut prev) = (0.0, '\0');
        while i < n {
            let (c, len) = dec(&self.t, i);
            if c == '\n' {
                self.ls.push(start);
                i += len;
                start = i;
                x = 0.0;
                brk = 0;
                prev = '\0';
                continue;
            }
            let a = self.cv.font.step(prev, c);
            if x + a > self.colw as f32 && i > start && c != ' ' {
                self.ls.push(start);
                start = if brk > start { brk } else { i };
                brk = 0;
                x = self.measure(start, i);
                prev = if start < i { dec(&self.t, prev_char(&self.t, i)).0 } else { '\0' };
                continue;
            }
            x += a;
            prev = c;
            i += len;
            if c == ' ' {
                brk = i;
            }
        }
        self.ls.push(start);
    }

    fn line_end(&self, k: usize) -> usize {
        if k + 1 < self.ls.len() { self.ls[k + 1] } else { self.t.len() }
    }

    fn line_of(&self, p: usize) -> usize {
        self.ls.partition_point(|&s| s <= p).max(1) - 1
    }

    /// last cursor position that still displays on line k
    fn line_limit(&self, k: usize) -> usize {
        let (s, e) = (self.ls[k], self.line_end(k));
        if e > s && self.t[e - 1] == b'\n' {
            e - 1
        } else if k + 1 < self.ls.len() {
            prev_char(&self.t, e) // soft wrap: e itself shows on the next line
        } else {
            e
        }
    }

    fn pos_at_x(&mut self, k: usize, gx: f32) -> usize {
        let (mut i, lim) = (self.ls[k], self.line_limit(k));
        let (mut x, mut prev) = (0.0, '\0');
        while i < lim {
            let (c, len) = dec(&self.t, i);
            let a = self.cv.font.step(prev, c);
            if x + a / 2.0 > gx {
                break;
            }
            x += a;
            prev = c;
            i += len;
        }
        i
    }

    // ---- drawing ----
    fn render(&mut self) {
        self.layout();
        let cl = self.line_of(self.cur);
        if cl < self.scroll {
            self.scroll = cl;
        }
        if cl >= self.scroll + self.vis {
            self.scroll = cl + 1 - self.vis;
        }

        self.cv.back.fill(BG);
        let (ascent, descent) = (self.cv.font.ascent, self.cv.font.descent);
        if let Some(msg) = self.notice {
            self.cv.draw_text(msg.as_bytes(), self.left, self.top / 2 + ascent / 2, MUTED);
        }
        for k in self.scroll..self.ls.len().min(self.scroll + self.vis) {
            let base = self.top + (k - self.scroll) as i32 * self.lineh + ascent;
            let line = &self.t[self.ls[k]..self.line_end(k)];
            self.cv.draw_text(line, self.left, base, FG);
        }

        let cx = self.left + (self.measure(self.ls[cl], self.cur) + 0.5) as i32;
        let cy = self.top + (cl - self.scroll) as i32 * self.lineh;
        self.cv.fill(cx - 1, cy - 2, 2, ascent - descent + 4, FG);
    }

    // ---- file ----
    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        match write_atomic(Path::new(path), &self.t) {
            Ok(()) => {
                self.dirty = false;
                self.notice = None;
            }
            Err(_) => self.notice = Some("could not save"),
        }
    }

    // ---- keys ----
    fn move_vert(&mut self, dl: isize) {
        let cl = self.line_of(self.cur);
        let g = match self.goalx {
            Some(g) => g,
            None => self.measure(self.ls[cl], self.cur),
        };
        let k = cl as isize + dl;
        self.cur = if k < 0 {
            0
        } else if k as usize >= self.ls.len() {
            self.t.len()
        } else {
            self.pos_at_x(k as usize, g)
        };
        self.goalx = Some(g);
    }

    fn delete_word_back(&mut self) {
        let t = &self.t;
        let mut p = self.cur;
        while p > 0 && (t[p - 1] == b' ' || t[p - 1] == b'\n') {
            p -= 1;
        }
        while p > 0 && t[p - 1] != b' ' && t[p - 1] != b'\n' {
            p -= 1;
        }
        self.erase(p, self.cur);
    }

    /// returns true to quit
    fn handle(&mut self, b: &[u8]) -> bool {
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            i += 1;
            if c == 0x1b {
                if b.get(i) == Some(&0x7f) {
                    self.delete_word_back(); // Alt+Backspace
                    i += 1;
                    continue;
                }
                if !matches!(b.get(i), Some(b'[') | Some(b'O')) {
                    continue;
                }
                i += 1;
                if b.get(i) == Some(&b'[') {
                    i += 2; // console F1-F5: ESC [ [ X
                    continue;
                }
                let mut num = 0;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b';') {
                    num = if b[i] == b';' { 0 } else { num * 10 + (b[i] - b'0') as u32 };
                    i += 1;
                }
                let Some(&f) = b.get(i) else { break };
                i += 1;
                self.layout(); // earlier bytes of this read may have edited the text
                let cl = self.line_of(self.cur);
                match (f, num) {
                    (b'A', _) => self.move_vert(-1),
                    (b'B', _) => self.move_vert(1),
                    (b'C', _) => {
                        if self.cur < self.t.len() {
                            self.cur += dec(&self.t, self.cur).1;
                        }
                        self.goalx = None;
                    }
                    (b'D', _) => {
                        self.cur = prev_char(&self.t, self.cur);
                        self.goalx = None;
                    }
                    (b'H', _) | (b'~', 1 | 7) => {
                        self.cur = self.ls[cl];
                        self.goalx = None;
                    }
                    (b'F', _) | (b'~', 4 | 8) => {
                        self.cur = self.line_limit(cl);
                        self.goalx = None;
                    }
                    (b'~', 3) => {
                        if self.cur < self.t.len() {
                            let len = dec(&self.t, self.cur).1;
                            self.erase(self.cur, self.cur + len);
                        }
                    }
                    (b'~', 5) => self.move_vert(1 - self.vis as isize),
                    (b'~', 6) => self.move_vert(self.vis as isize - 1),
                    _ => {}
                }
                continue;
            }
            match c {
                0x7f | 0x08 => {
                    if self.cur > 0 {
                        self.erase(prev_char(&self.t, self.cur), self.cur);
                    }
                }
                b'\r' | b'\n' => self.insert(b"\n"),
                b'\t' => self.insert(b"    "),
                0x13 => self.save(),             // Ctrl+S
                0x17 => self.delete_word_back(), // Ctrl+W
                0x11 => return true,             // Ctrl+Q
                c if c >= 0x20 => self.insert(&[c]),
                _ => {}
            }
        }
        false
    }
}

/// write to PATH.tmp, fsync, rename over PATH, fsync the directory
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut f = File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

/// a missing file is an empty note; any other read error must not be mistaken for one,
/// or the next autosave would overwrite the real file
fn load(path: &str) -> io::Result<Vec<u8>> {
    match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        r => r,
    }
}

fn shot(out: &str, input: &str) -> io::Result<()> {
    let mut ed = Ed::new(1280, 800);
    ed.t = load(input)?;
    ed.cur = ed.t.len();
    ed.render();
    let mut ppm = format!("P6\n{} {}\n255\n", ed.cv.w, ed.cv.h).into_bytes();
    for p in &ed.cv.back {
        ppm.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    fs::write(out, ppm)
}

// ---- framebuffer ------------------------------------------------------------
const FBIOGET_VSCREENINFO: libc::Ioctl = 0x4600;
const FBIOPUT_VSCREENINFO: libc::Ioctl = 0x4601;
const FBIOGET_FSCREENINFO: libc::Ioctl = 0x4602;
const FB_ACTIVATE_NOW_FORCE: u32 = 0 | 128;

#[repr(C)]
struct FixInfo {
    id: [u8; 16],
    smem_start: libc::c_ulong,
    smem_len: u32,
    type_: u32,
    type_aux: u32,
    visual: u32,
    xpanstep: u16,
    ypanstep: u16,
    ywrapstep: u16,
    line_length: u32,
    mmio_start: libc::c_ulong,
    mmio_len: u32,
    accel: u32,
    capabilities: u16,
    reserved: [u16; 2],
}

struct Fb {
    mem: *mut u8,
    stride: usize,
    w: i32,
    h: i32,
}

impl Fb {
    fn open() -> Result<Fb, String> {
        let fd = unsafe { libc::open(c"/dev/fb0".as_ptr(), libc::O_RDWR) };
        // struct fb_var_screeninfo: xres, yres, .., bits_per_pixel [6], red.offset [8],
        // green.offset [11], blue.offset [14], activate [21]
        let mut var = [0u32; 40];
        let mut fix: FixInfo = unsafe { std::mem::zeroed() };
        if fd < 0
            || unsafe { libc::ioctl(fd, FBIOGET_VSCREENINFO, var.as_mut_ptr()) } != 0
            || unsafe { libc::ioctl(fd, FBIOGET_FSCREENINFO, &mut fix) } != 0
        {
            return Err(format!("/dev/fb0: {}", io::Error::last_os_error()));
        }
        // With `quiet`, fbcon defers its takeover and nobody has set a mode yet; setting the
        // current one makes DRM's fbdev emulation actually scan out what we draw.
        var[21] = FB_ACTIVATE_NOW_FORCE;
        unsafe { libc::ioctl(fd, FBIOPUT_VSCREENINFO, var.as_mut_ptr()) };
        if var[6] != 32 || var[8] != 16 || var[11] != 8 || var[14] != 0 {
            return Err(format!("need XRGB8888, got {} bpp, offsets r{} g{} b{}", var[6], var[8], var[11], var[14]));
        }
        let (w, h, stride) = (var[0] as i32, var[1] as i32, fix.line_length as usize);
        let mem = unsafe {
            libc::mmap(std::ptr::null_mut(), stride * h as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0)
        };
        if mem == libc::MAP_FAILED {
            return Err(format!("mmap fb: {}", io::Error::last_os_error()));
        }
        Ok(Fb { mem: mem as *mut u8, stride, w, h })
    }

    fn present(&self, back: &[u32]) {
        for y in 0..self.h as usize {
            let src = &back[y * self.w as usize..][..self.w as usize];
            unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), self.mem.add(y * self.stride) as *mut u32, src.len()) };
        }
    }
}

// ---- tty --------------------------------------------------------------------
const KDSETMODE: libc::Ioctl = 0x4B3A;
const KD_TEXT: libc::c_int = 0;
const KD_GRAPHICS: libc::c_int = 1;

static TTY: OnceLock<(libc::c_int, libc::termios)> = OnceLock::new();
static QUIT: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_: libc::c_int) {
    QUIT.store(true, Ordering::Relaxed);
}

/// back to text mode and cooked input, so the shell init falls back to is usable
fn restore_tty() {
    if let Some((fd, tio)) = TTY.get() {
        unsafe {
            libc::ioctl(*fd, KDSETMODE, KD_TEXT);
            libc::tcsetattr(*fd, libc::TCSAFLUSH, tio);
        }
    }
}

fn raw_tty() -> libc::c_int {
    unsafe {
        let mut fd = libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR);
        if fd < 0 {
            fd = 0;
        }
        let mut saved: libc::termios = std::mem::zeroed();
        libc::tcgetattr(fd, &mut saved);
        let mut tio = saved;
        tio.c_iflag &= !(libc::IGNBRK | libc::BRKINT | libc::ICRNL | libc::INLCR | libc::IXON | libc::IXOFF | libc::ISTRIP);
        tio.c_lflag &= !(libc::ECHO | libc::ICANON | libc::ISIG | libc::IEXTEN);
        tio.c_cc[libc::VMIN] = 1;
        tio.c_cc[libc::VTIME] = 0;
        libc::tcsetattr(fd, libc::TCSAFLUSH, &tio);
        libc::ioctl(fd, KDSETMODE, KD_GRAPHICS);
        let _ = TTY.set((fd, saved));
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_tty();
            hook(info);
        }));
        libc::signal(libc::SIGTERM, on_term as libc::sighandler_t);
        libc::signal(libc::SIGHUP, on_term as libc::sighandler_t);
        fd
    }
}

fn poll_in(fd: libc::c_int, ms: libc::c_int) -> libc::c_int {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    unsafe { libc::poll(&mut p, 1, ms) }
}

fn read_some(fd: libc::c_int, buf: &mut [u8]) -> usize {
    let r = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
    r.max(0) as usize
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 4 && args[1] == "--shot" {
        if let Err(e) = shot(&args[2], &args[3]) {
            eprintln!("notes: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.len() != 2 {
        eprintln!("usage: notes FILE | notes -n | notes --shot OUT.ppm FILE");
        std::process::exit(2);
    }
    let (path, text) = if args[1] == "-n" {
        (None, Vec::new())
    } else {
        match load(&args[1]) {
            Ok(t) => (Some(args[1].clone()), t),
            Err(e) => {
                eprintln!("notes: {}: {e}", args[1]);
                std::process::exit(1);
            }
        }
    };

    let fb = Fb::open().unwrap_or_else(|e| {
        eprintln!("notes: {e}");
        std::process::exit(1);
    });
    let mut ed = Ed::new(fb.w, fb.h);
    ed.cur = text.len();
    ed.t = text;
    if path.is_none() {
        ed.notice = Some("no storage found \u{2014} nothing you write here is saved");
    }
    ed.path = path;

    let tty = raw_tty();
    ed.render();
    fb.present(&ed.cv.back);
    let mut buf = [0u8; 512];
    while !QUIT.load(Ordering::Relaxed) {
        let r = poll_in(tty, 1000);
        if r < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if r == 0 {
            if ed.dirty && ed.path.is_some() {
                ed.save();
                ed.render();
                fb.present(&ed.cv.back);
            }
            continue;
        }
        let mut len = read_some(tty, &mut buf[..256]);
        if len == 0 {
            continue;
        }
        // a lone ESC byte may be followed by the rest of its sequence a moment later
        if buf[len - 1] == 0x1b || (len >= 2 && buf[len - 2] == 0x1b) {
            if poll_in(tty, 30) > 0 {
                len += read_some(tty, &mut buf[len..len + 256]);
            }
        }
        if ed.handle(&buf[..len]) {
            break;
        }
        ed.render();
        fb.present(&ed.cv.back);
    }
    if ed.dirty {
        ed.save();
    }
    restore_tty();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(text: &str) -> Ed {
        let mut e = Ed::new(1280, 800);
        e.t = text.as_bytes().to_vec();
        e.cur = e.t.len();
        e.layout();
        e
    }
    fn s(e: &Ed) -> &str {
        std::str::from_utf8(&e.t).unwrap()
    }

    #[test]
    fn typing_and_utf8_backspace() {
        let mut e = ed("");
        e.handle("grüße\r".as_bytes());
        assert_eq!(s(&e), "grüße\n");
        e.handle(&[0x7f, 0x7f, 0x7f]);
        assert_eq!(s(&e), "grü");
        e.handle(b"\x1b[D\x1b[D");
        assert_eq!(e.cur, 1);
        e.handle(b"\x1b[C\x1b[3~");
        assert_eq!(s(&e), "gr");
    }

    #[test]
    fn words_and_home_end() {
        let mut e = ed("one two  three");
        e.handle(b"\x17");
        assert_eq!(s(&e), "one two  ");
        e.handle(b"\x1b\x7f");
        assert_eq!(s(&e), "one ");
        e.handle(b"\x1b[H");
        assert_eq!(e.cur, 0);
        e.handle(b"\x1b[F");
        assert_eq!(e.cur, 4);
        e.handle(b"\x1b[[A\x1bOH");
        assert_eq!((s(&e), e.cur), ("one ", 0));
    }

    #[test]
    fn vertical_keeps_goal_column() {
        let mut e = ed("abcdef\nx\nabcdef");
        e.handle(b"\x1b[A\x1b[A");
        assert_eq!(e.cur, 6);
        e.cur = 4;
        e.goalx = None;
        e.handle(b"\x1b[B\x1b[B");
        assert_eq!(e.cur, 9 + 4);
    }

    #[test]
    fn soft_wrap() {
        let mut e = ed(&"word ".repeat(100));
        e.layout();
        assert!(e.ls.len() > 5);
        for k in 1..e.ls.len() {
            assert_ne!(e.t[e.ls[k]], b' ', "line {k} starts with a space");
            assert_eq!(e.t[e.ls[k] - 1], b' ');
        }
        let long = ed(&"x".repeat(500));
        assert!(long.ls.len() > 5);
    }

    #[test]
    fn invalid_utf8_survives() {
        let mut e = ed("");
        e.t = vec![b'a', 0xff, 0xc3, b'b'];
        e.cur = 4;
        e.render();
        e.handle(&[0x7f]);
        assert_eq!(e.t, vec![b'a', 0xff, 0xc3]);
        e.handle(&[0x7f]);
        assert_eq!(e.t, vec![b'a', 0xff]);
    }
}
