//! notes: a folder of plain-text notes, sepia page, nothing else.
//! Draws straight to /dev/fb0, reads keys from the tty in raw mode.
//!
//!   notes DIR                   notes are DIR/*.md and *.txt, one per file (autosaves ~1 s
//!                               after you stop typing); starts in the most recent one
//!   notes -n                    no storage: edit in RAM, show a warning
//!   notes --shot OUT.ppm PATH   render a file, or a folder's list, to a 1280x800 image and exit
//!
//! Keys: arrows, Home/End (fn+arrows), PgUp/PgDn, Backspace, fn+Backspace (delete),
//!       Alt+Backspace / Ctrl+W (delete word), Ctrl+S (save), Esc (list of notes, and back),
//!       Ctrl+N (new note), Ctrl+Q (save and power off). In the list: Enter opens,
//!       fn+Backspace deletes (after Enter to confirm).
//!
//! Other programs (Syncthing) may change the folder at any time: the list follows it, and the
//! open note reloads when it changes on disk. If it changed while you had unsaved typing, the
//! other version is kept as a `.sync-conflict-` copy before yours is saved.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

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
const SEL: u32 = 0xE8DCC0; // selected row in the list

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

    /// draw s up to its first newline, baseline at `base`; returns the x where it ended
    fn draw_text(&mut self, s: &[u8], x0: i32, base: i32, col: u32) -> i32 {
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
        (x + 0.5) as i32
    }

    fn width(&mut self, s: &[u8]) -> i32 {
        let (mut x, mut prev) = (0.0, '\0');
        let mut i = 0;
        while i < s.len() {
            let (c, len) = dec(s, i);
            x += self.font.step(prev, c);
            prev = c;
            i += len;
        }
        (x + 0.5) as i32
    }

    /// like draw_text, but at most `maxw` wide: longer text ends in an ellipsis
    fn draw_clipped(&mut self, s: &[u8], x0: i32, base: i32, col: u32, maxw: i32) -> i32 {
        let ellw = self.font.glyph('\u{2026}').adv;
        let (mut x, mut prev, mut i, mut cut) = (0.0, '\0', 0, None);
        while i < s.len() {
            let (c, len) = dec(s, i);
            if c == '\n' {
                break;
            }
            x += self.font.step(prev, c);
            if cut.is_none() && x > maxw as f32 - ellw {
                cut = Some(i);
            }
            if x > maxw as f32 {
                let end = self.draw_text(&s[..cut.unwrap_or(i)], x0, base, col);
                self.draw_glyph('\u{2026}', end, base, col);
                return end + ellw as i32;
            }
            prev = c;
            i += len;
        }
        self.draw_text(s, x0, base, col)
    }
}

// ---- keys -------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Debug)]
enum Key {
    Byte(u8), // printable byte, possibly part of a UTF-8 sequence
    Enter,
    Tab,
    Bksp,
    Del,
    WordBack,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PgUp,
    PgDn,
    Esc,
    Save,
    New,
    Quit,
}

/// what the Linux console sends, as keys; a lone ESC at the end of a read is the Esc key
fn keys(b: &[u8]) -> Vec<Key> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        i += 1;
        if c == 0x1b {
            match b.get(i) {
                None => out.push(Key::Esc),
                Some(0x7f) => {
                    out.push(Key::WordBack); // Alt+Backspace
                    i += 1;
                }
                Some(b'[') | Some(b'O') => {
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
                    out.push(match (f, num) {
                        (b'A', _) => Key::Up,
                        (b'B', _) => Key::Down,
                        (b'C', _) => Key::Right,
                        (b'D', _) => Key::Left,
                        (b'H', _) | (b'~', 1 | 7) => Key::Home,
                        (b'F', _) | (b'~', 4 | 8) => Key::End,
                        (b'~', 3) => Key::Del,
                        (b'~', 5) => Key::PgUp,
                        (b'~', 6) => Key::PgDn,
                        _ => continue,
                    });
                }
                Some(_) => {} // Alt+key: the key alone
            }
            continue;
        }
        out.push(match c {
            0x7f | 0x08 => Key::Bksp,
            b'\r' | b'\n' => Key::Enter,
            b'\t' => Key::Tab,
            0x0e => Key::New,      // Ctrl+N
            0x11 => Key::Quit,     // Ctrl+Q
            0x13 => Key::Save,     // Ctrl+S
            0x17 => Key::WordBack, // Ctrl+W
            c if c >= 0x20 => Key::Byte(c),
            _ => continue,
        });
    }
    out
}

// ---- folder -----------------------------------------------------------------
struct Entry {
    path: PathBuf,
    title: String,
    conflict: bool,
    mtime: SystemTime,
}

/// what identifies a file version for us: replaced (rename), rewritten or resized means changed
type Stamp = (u64, i64, i64, u64);

fn stamp(p: &Path) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(p).ok().map(|m| (m.ino(), m.mtime(), m.mtime_nsec(), m.size()))
}

/// notes are visible *.md / *.txt; dotfiles are temp files (ours and Syncthing's)
fn is_note(name: &str) -> bool {
    !name.starts_with('.') && (name.ends_with(".md") || name.ends_with(".txt"))
}

/// first non-blank line, without a leading markdown '#'
fn title_of(t: &[u8]) -> String {
    for line in t.split(|&c| c == b'\n') {
        let l = String::from_utf8_lossy(line);
        let l = l.trim().trim_start_matches('#').trim();
        if !l.is_empty() {
            return l.to_string();
        }
    }
    String::new()
}

/// (year, month, day, hour, minute, second) in UTC
fn utc(secs: i64) -> (i64, i64, i64, i64, i64, i64) {
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let z = days + 719468; // days_from_civil, inverted (H. Hinnant)
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    (y, m, d, rem / 3600, rem / 60 % 60, rem % 60)
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// DIR/YYYYMMDDHHMM.md (zettelkasten id, UTC), with -2, -3, .. if taken
fn new_note_path(dir: &Path) -> PathBuf {
    let (y, mo, d, h, mi, _) = utc(now_secs());
    let id = format!("{y:04}{mo:02}{d:02}{h:02}{mi:02}");
    let mut p = dir.join(format!("{id}.md"));
    let mut k = 2;
    while p.exists() {
        p = dir.join(format!("{id}-{k}.md"));
        k += 1;
    }
    p
}

/// NAME.sync-conflict-YYYYMMDD-HHMMSS-mac.EXT, the way Syncthing names its own
fn conflict_path(p: &Path) -> PathBuf {
    let (y, mo, d, h, mi, s) = utc(now_secs());
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    p.with_file_name(format!("{stem}.sync-conflict-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-mac{ext}"))
}

// ---- editor -----------------------------------------------------------------
const SAVE_FAILED: &str = "could not save";

struct Ed {
    t: Vec<u8>,
    cur: usize,
    dirty: bool,
    goalx: Option<f32>, // x the cursor aims for when moving up and down
    path: Option<PathBuf>, // the open note; None: nothing to save to
    stamp: Option<Stamp>,  // the open note's file as we last read or wrote it
    notice: Option<String>, // shown muted at the top, e.g. when not saving
    cv: Canvas,
    ls: Vec<usize>, // ls[k] = byte offset where visual line k starts
    colw: i32,
    left: i32,
    top: i32,
    lineh: i32,
    vis: usize,
    scroll: usize,
    // the folder and its list
    dir: Option<PathBuf>,
    in_list: bool,
    list: Vec<Entry>, // newest first
    sel: usize,
    lscroll: usize,
    confirm_delete: Option<PathBuf>,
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
            stamp: None,
            notice: None,
            cv: Canvas { w, h, back: vec![BG; (w * h) as usize], font: Font::new() },
            ls: Vec::new(),
            colw,
            left: (w - colw) / 2,
            top,
            lineh,
            vis: ((h - 2 * top) / lineh).max(1) as usize,
            scroll: 0,
            dir: None,
            in_list: false,
            list: Vec::new(),
            sel: 0,
            lscroll: 0,
            confirm_delete: None,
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
        self.cv.back.fill(BG);
        if let Some(msg) = &self.notice {
            let base = self.top / 2 + self.cv.font.ascent / 2;
            self.cv.draw_clipped(msg.as_bytes(), self.left, base, MUTED, self.colw);
        }
        if self.in_list {
            self.render_list();
        } else {
            self.render_text();
        }
    }

    fn render_text(&mut self) {
        self.layout();
        let cl = self.line_of(self.cur);
        if cl < self.scroll {
            self.scroll = cl;
        }
        if cl >= self.scroll + self.vis {
            self.scroll = cl + 1 - self.vis;
        }
        let (ascent, descent) = (self.cv.font.ascent, self.cv.font.descent);
        for k in self.scroll..self.ls.len().min(self.scroll + self.vis) {
            let base = self.top + (k - self.scroll) as i32 * self.lineh + ascent;
            let line = &self.t[self.ls[k]..self.line_end(k)];
            self.cv.draw_text(line, self.left, base, FG);
        }
        let cx = self.left + (self.measure(self.ls[cl], self.cur) + 0.5) as i32;
        let cy = self.top + (cl - self.scroll) as i32 * self.lineh;
        self.cv.fill(cx - 1, cy - 2, 2, ascent - descent + 4, FG);
    }

    fn render_list(&mut self) {
        if self.sel < self.lscroll {
            self.lscroll = self.sel;
        }
        if self.sel >= self.lscroll + self.vis {
            self.lscroll = self.sel + 1 - self.vis;
        }
        let ascent = self.cv.font.ascent;
        let (left, colw, lineh) = (self.left, self.colw, self.lineh);
        if self.list.is_empty() {
            self.cv.draw_text("No notes yet. Ctrl+N starts one.".as_bytes(), left, self.top + ascent, MUTED);
        }
        for k in self.lscroll..self.list.len().min(self.lscroll + self.vis) {
            let y = self.top + (k - self.lscroll) as i32 * lineh;
            let base = y + ascent;
            if k == self.sel {
                self.cv.fill(left - 16, y - (lineh - (FONT_PX as i32)) / 2 - 2, colw + 32, lineh, SEL);
            }
            let e = &self.list[k];
            let (title, conflict) = (e.title.clone(), e.conflict);
            let tag = if conflict { " \u{00B7} conflict copy" } else { "" };
            let tagw = self.cv.width(tag.as_bytes());
            let end = if title.is_empty() {
                self.cv.draw_text("(empty)".as_bytes(), left, base, MUTED)
            } else {
                self.cv.draw_clipped(title.as_bytes(), left, base, FG, colw - tagw)
            };
            if conflict {
                self.cv.draw_text(tag.as_bytes(), end, base, MUTED);
            }
        }
        let hint = "Enter opens \u{00B7} Ctrl+N new \u{00B7} fn+Backspace deletes \u{00B7} Esc back";
        let base = self.cv.h - self.top / 2 + ascent / 2;
        self.cv.draw_clipped(hint.as_bytes(), left, base, MUTED, colw);
    }

    // ---- files ----
    /// Write the note. A file that changed on disk since we read it (Syncthing) is first moved
    /// aside as a conflict copy, so neither version is lost. Never creates an empty file.
    fn save(&mut self) {
        let Some(path) = self.path.clone() else { return };
        let on_disk = stamp(&path);
        if self.t.is_empty() && on_disk.is_none() {
            self.dirty = false;
            return;
        }
        let kept = on_disk.is_some() && on_disk != self.stamp && fs::rename(&path, conflict_path(&path)).is_ok();
        match write_atomic(&path, &self.t) {
            Ok(()) => {
                self.dirty = false;
                self.stamp = stamp(&path);
                if kept {
                    self.notice = Some("Changed elsewhere too: the other version is kept as a conflict copy.".into());
                } else if self.notice.as_deref() == Some(SAVE_FAILED) {
                    self.notice = None;
                }
            }
            Err(_) => self.notice = Some(SAVE_FAILED.into()),
        }
    }

    /// something in the folder changed; returns true if the screen needs redrawing
    fn on_disk_change(&mut self) -> bool {
        if self.in_list {
            self.rescan(None);
            return true;
        }
        let Some(path) = &self.path else { return false };
        if self.dirty {
            return false; // the save that is due keeps both versions
        }
        let now = stamp(path);
        if now.is_none() || now == self.stamp {
            return false; // unchanged, or deleted elsewhere: keep what is on screen
        }
        let Ok(t) = fs::read(path) else { return false };
        self.t = t;
        self.stamp = now;
        self.cur = self.cur.min(self.t.len());
        while self.cur > 0 && self.cur < self.t.len() && self.t[self.cur] & 0xC0 == 0x80 {
            self.cur -= 1;
        }
        self.goalx = None;
        true
    }

    /// reread the folder; select `prefer`, else the entry selected before
    fn rescan(&mut self, prefer: Option<PathBuf>) {
        let Some(dir) = &self.dir else { return };
        let keep = prefer.or_else(|| self.list.get(self.sel).map(|e| e.path.clone()));
        let mut v = Vec::new();
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            let Ok(md) = e.metadata() else { continue };
            if !is_note(&name) || !md.is_file() {
                continue;
            }
            let title = match fs::read(e.path()) {
                Ok(t) => title_of(&t),
                Err(_) => "(unreadable)".into(),
            };
            v.push(Entry {
                conflict: name.contains(".sync-conflict-"),
                path: e.path(),
                title,
                mtime: md.modified().unwrap_or(UNIX_EPOCH),
            });
        }
        v.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| b.path.cmp(&a.path)));
        self.list = v;
        self.sel = keep.and_then(|p| self.list.iter().position(|e| e.path == p)).unwrap_or(0);
    }

    fn leave_note(&mut self) {
        if self.dirty {
            self.save();
        }
        self.notice = None;
    }

    fn open(&mut self, path: PathBuf) {
        self.leave_note();
        match fs::read(&path) {
            Ok(t) => {
                self.stamp = stamp(&path);
                self.cur = t.len();
                self.t = t;
                self.path = Some(path);
                self.dirty = false;
                self.goalx = None;
                self.scroll = 0;
                self.in_list = false;
            }
            // never edit (and later autosave over) a file we could not read
            Err(e) => self.notice = Some(format!("could not read {}: {e}", path.display())),
        }
    }

    fn new_note(&mut self) {
        let Some(dir) = &self.dir else { return };
        let path = new_note_path(dir);
        self.leave_note();
        self.path = Some(path);
        self.stamp = None;
        self.t.clear();
        self.cur = 0;
        self.dirty = false;
        self.goalx = None;
        self.scroll = 0;
        self.in_list = false;
    }

    fn show_list(&mut self) {
        self.leave_note();
        self.rescan(self.path.clone());
        self.in_list = true;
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
        for k in keys(b) {
            if k == Key::Quit {
                return true;
            }
            if self.in_list {
                self.list_key(k);
            } else {
                self.edit_key(k);
            }
        }
        false
    }

    fn edit_key(&mut self, k: Key) {
        match k {
            Key::Byte(c) => self.insert(&[c]),
            Key::Enter => self.insert(b"\n"),
            Key::Tab => self.insert(b"    "),
            Key::Bksp => {
                if self.cur > 0 {
                    self.erase(prev_char(&self.t, self.cur), self.cur);
                }
            }
            Key::Del => {
                if self.cur < self.t.len() {
                    let len = dec(&self.t, self.cur).1;
                    self.erase(self.cur, self.cur + len);
                }
            }
            Key::WordBack => self.delete_word_back(),
            Key::Save => self.save(),
            Key::New => self.new_note(),
            Key::Esc => {
                if self.dir.is_some() {
                    self.show_list();
                }
            }
            Key::Quit => {}
            _ => {
                self.layout(); // earlier keys of this read may have edited the text
                let cl = self.line_of(self.cur);
                match k {
                    Key::Up => self.move_vert(-1),
                    Key::Down => self.move_vert(1),
                    Key::PgUp => self.move_vert(1 - self.vis as isize),
                    Key::PgDn => self.move_vert(self.vis as isize - 1),
                    Key::Right => {
                        if self.cur < self.t.len() {
                            self.cur += dec(&self.t, self.cur).1;
                        }
                        self.goalx = None;
                    }
                    Key::Left => {
                        self.cur = prev_char(&self.t, self.cur);
                        self.goalx = None;
                    }
                    Key::Home => {
                        self.cur = self.ls[cl];
                        self.goalx = None;
                    }
                    Key::End => {
                        self.cur = self.line_limit(cl);
                        self.goalx = None;
                    }
                    _ => {}
                }
            }
        }
    }

    fn list_key(&mut self, k: Key) {
        if let Some(p) = self.confirm_delete.take() {
            self.notice = None;
            if k == Key::Enter {
                match fs::remove_file(&p) {
                    Ok(()) => {
                        if self.path.as_ref() == Some(&p) {
                            self.path = None;
                            self.stamp = None;
                            self.t.clear();
                            self.cur = 0;
                        }
                    }
                    Err(e) => self.notice = Some(format!("could not delete: {e}")),
                }
                self.rescan(None);
            }
            return;
        }
        let last = self.list.len().saturating_sub(1);
        match k {
            Key::Up => self.sel = self.sel.saturating_sub(1),
            Key::Down => self.sel = (self.sel + 1).min(last),
            Key::PgUp => self.sel = self.sel.saturating_sub(self.vis - 1),
            Key::PgDn => self.sel = (self.sel + self.vis - 1).min(last),
            Key::Home => self.sel = 0,
            Key::End => self.sel = last,
            Key::Enter => {
                if let Some(e) = self.list.get(self.sel) {
                    self.open(e.path.clone());
                }
            }
            Key::New => self.new_note(),
            Key::Esc => {
                if self.path.is_some() {
                    self.in_list = false;
                }
            }
            Key::Del => {
                if let Some(e) = self.list.get(self.sel) {
                    let name = if e.title.is_empty() { "(empty)" } else { &e.title };
                    self.notice = Some(format!("Delete \u{201C}{name}\u{201D}? Enter deletes it, any other key keeps it."));
                    self.confirm_delete = Some(e.path.clone());
                }
            }
            _ => {}
        }
    }
}

/// write to .NAME.tmp, fsync, rename over NAME, fsync the directory
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".tmp");
    let tmp = path.with_file_name(name);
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

fn shot(out: &str, input: &str) -> io::Result<()> {
    let mut ed = Ed::new(1280, 800);
    if Path::new(input).is_dir() {
        ed.dir = Some(input.into());
        ed.rescan(None);
        ed.in_list = true;
    } else {
        ed.t = fs::read(input)?;
        ed.cur = ed.t.len();
    }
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

/// watch DIR for files appearing, changing, moving and disappearing; -1 if that fails
fn watch(dir: &Path) -> libc::c_int {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return -1 };
    unsafe {
        let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_DELETE | libc::IN_CREATE;
        if fd >= 0 && libc::inotify_add_watch(fd, c.as_ptr(), mask) < 0 {
            libc::close(fd);
            return -1;
        }
        fd
    }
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
        eprintln!("usage: notes DIR | notes -n | notes --shot OUT.ppm PATH");
        std::process::exit(2);
    }
    let dir = (args[1] != "-n").then(|| PathBuf::from(&args[1]));
    if let Some(d) = &dir {
        if let Err(e) = fs::create_dir_all(d).and_then(|_| fs::read_dir(d).map(drop)) {
            eprintln!("notes: {}: {e}", d.display());
            std::process::exit(1);
        }
    }

    let fb = Fb::open().unwrap_or_else(|e| {
        eprintln!("notes: {e}");
        std::process::exit(1);
    });
    let mut ed = Ed::new(fb.w, fb.h);
    let ino = dir.as_deref().map_or(-1, watch);
    match dir {
        None => ed.notice = Some("no storage found \u{2014} nothing you write here is saved".into()),
        Some(d) => {
            ed.dir = Some(d);
            ed.rescan(None);
            match ed.list.first() {
                Some(e) => {
                    let p = e.path.clone();
                    ed.in_list = true; // stays there if the newest note can't be read
                    ed.open(p);
                }
                None => ed.new_note(),
            }
        }
    }

    let tty = raw_tty();
    ed.render();
    fb.present(&ed.cv.back);
    let mut buf = [0u8; 512];
    while !QUIT.load(Ordering::Relaxed) {
        // sleep until a key or a change in the folder; wake after 1 s only to autosave
        let timeout = if ed.dirty && ed.path.is_some() { 1000 } else { -1 };
        let mut fds = [
            libc::pollfd { fd: tty, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: ino, events: libc::POLLIN, revents: 0 },
        ];
        let r = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
        if r < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if r == 0 {
            ed.save();
            ed.render();
            fb.present(&ed.cv.back);
            continue;
        }
        if fds[1].revents & libc::POLLIN != 0 {
            while read_some(ino, &mut buf) > 0 {} // the events only say "look again"
            if ed.on_disk_change() {
                ed.render();
                fb.present(&ed.cv.back);
            }
        }
        if fds[0].revents & libc::POLLIN == 0 {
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
    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("notes-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn folder(name: &str, files: &[(&str, &str)]) -> Ed {
        let d = tmpdir(name);
        for (n, t) in files {
            fs::write(d.join(n), t).unwrap();
        }
        let mut e = Ed::new(1280, 800);
        e.dir = Some(d);
        e.rescan(None);
        e.in_list = true;
        e
    }
    fn names(e: &Ed) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(e.dir.as_ref().unwrap())
            .unwrap()
            .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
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

    #[test]
    fn lone_esc_versus_sequences() {
        assert_eq!(keys(b"\x1b"), vec![Key::Esc]);
        assert_eq!(keys(b"\x1b[A\x1b"), vec![Key::Up, Key::Esc]);
        assert_eq!(keys(b"\x1bx"), vec![Key::Byte(b'x')]);
        assert_eq!(keys(b"\x0e\x11"), vec![Key::New, Key::Quit]);
    }

    #[test]
    fn dates() {
        assert_eq!(utc(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(utc(1796688000 + 3661), (2026, 12, 8, 1, 1, 1));
        assert_eq!(utc(951782400), (2000, 2, 29, 0, 0, 0));
    }

    #[test]
    fn list_shows_notes_only_newest_first() {
        let e = folder(
            "list",
            &[("a.md", "\n  # Alpha\nbody"), ("b.txt", "beta"), (".x.md.tmp", "temp"), ("pic.png", "")],
        );
        // same-second mtimes fall back to name order, newest name first
        let titles: Vec<&str> = e.list.iter().map(|x| x.title.as_str()).collect();
        assert_eq!(titles.len(), 2);
        assert!(titles.contains(&"Alpha") && titles.contains(&"beta"));
        let c = folder("conflict", &[("n.sync-conflict-20261208-101010-ABCDEFG.md", "x")]);
        assert!(c.list[0].conflict);
    }

    #[test]
    fn new_note_is_only_written_once_it_has_text() {
        let mut e = folder("new", &[]);
        e.handle(b"\x0e\x1b"); // Ctrl+N, Esc
        assert!(names(&e).is_empty());
        e.handle(b"\x0eHello");
        e.save();
        let n = names(&e);
        assert_eq!(n.len(), 1);
        assert!(n[0].ends_with(".md") && n[0].len() == "YYYYMMDDHHMM.md".len(), "{n:?}");
        assert_eq!(fs::read(e.path.as_ref().unwrap()).unwrap(), b"Hello");
        e.handle(b"\x1b");
        assert!(e.in_list);
        assert_eq!(e.list[0].title, "Hello");
    }

    #[test]
    fn reloads_when_changed_elsewhere() {
        let mut e = folder("reload", &[("n.md", "mine")]);
        e.handle(b"\r"); // open
        assert_eq!(s(&e), "mine");
        fs::write(e.dir.as_ref().unwrap().join("n.md"), "theirs, longer").unwrap();
        assert!(e.on_disk_change());
        assert_eq!(s(&e), "theirs, longer");
        assert!(!e.on_disk_change(), "a second look finds nothing new");
        e.handle(b"!"); // our own save must not count as a change elsewhere
        e.save();
        assert!(!e.on_disk_change());
        assert_eq!(names(&e), vec!["n.md"]);
    }

    #[test]
    fn unsaved_typing_plus_change_elsewhere_keeps_both() {
        let mut e = folder("both", &[("n.md", "base")]);
        e.handle(b"\r\x1b[F ours");
        let p = e.dir.as_ref().unwrap().join("n.md");
        fs::write(&p, "base theirs").unwrap();
        assert!(!e.on_disk_change(), "no reload over unsaved typing");
        e.save();
        assert_eq!(fs::read_to_string(&p).unwrap(), "base ours");
        let n = names(&e);
        assert_eq!(n.len(), 2, "{n:?}");
        let other = n.iter().find(|x| x.contains(".sync-conflict-") && x.ends_with("-mac.md")).unwrap();
        assert_eq!(fs::read_to_string(e.dir.as_ref().unwrap().join(other)).unwrap(), "base theirs");
        assert!(e.notice.is_some());
    }

    #[test]
    fn delete_needs_enter() {
        let mut e = folder("delete", &[("n.md", "x")]);
        e.handle(b"\x1b[3~x");
        assert_eq!(names(&e), vec!["n.md"]);
        e.handle(b"\x1b[3~\r");
        assert!(names(&e).is_empty());
        assert!(e.list.is_empty());
    }
}
