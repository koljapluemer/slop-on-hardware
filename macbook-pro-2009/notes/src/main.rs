//! Plain-text notes with a framebuffer editor and full-text search.
//!
//!   notes DIR [VIEWS]                the notes folder (VAULT/notes) and the views folder
//!   notes -n                         edit in RAM
//!   notes --shot OUT.ppm PATH [QUERY] render a note or directory at 1280 × 800
//!   notes --shot OUT.ppm --settings   render the settings page with sample networks
//!   notes --shot OUT.ppm --view DIR VAULT   render a vibe-coded view (wasm.rs) on VAULT
//!
//! Ctrl+P or Esc opens the note switcher. Ctrl+N creates a draft, Ctrl+S saves,
//! and Ctrl+Q saves and powers off. In search, Enter opens and Ctrl+D deletes
//! after confirmation. Ctrl+O opens the settings page (Wi-Fi). The editor is the first of the
//! views (view.rs); Ctrl+Up/Down and Ctrl+1…0 switch between them.

//! Other programs (Syncthing) may change the folder at any time: the list follows it, and the
//! open note reloads when it changes on disk. If it changed while you had unsaved typing, the
//! other version is kept as a `.sync-conflict-` copy before yours is saved.

mod note;
mod records;
mod schema;
mod search;
mod session;
mod view;
mod wasm;
mod wifi;

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[global_allocator]
static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

static FONT_TTF: &[u8] = include_bytes!(env!("NOTES_FONT"));

// ---- look -------------------------------------------------------------------
const FONT_PX: f32 = 30.0; // ascent-to-descent height, like stb_truetype's ScaleForPixelHeight
const LINE_HEIGHT: i32 = 40;
const SEARCH_HEADER_HEIGHT: i32 = 64;
const RESULT_ROW_HEIGHT: i32 = 88;
const EXCERPT_LINE_HEIGHT: i32 = 32;
const SELECTION_RULE_HEIGHT: i32 = 4;
const RESULT_TOP_PADDING: i32 = 12;
const COL_MAX: i32 = 740; // text column width in px
const BG: u32 = 0xFF9100;
const FG: u32 = 0x000000;
const SEARCH_ICON: &[u8; 576] = include_bytes!("../assets/search.mask");
const CHECK_ICON: &[u8; 576] = include_bytes!("../assets/check.mask");
const MICRO_FONT: &[u8] = include_bytes!("../assets/Bytesized-Regular.ttf");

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
    fn new(data: &'static [u8], height: f32) -> Font {
        let font = fontdue::Font::from_bytes(data, fontdue::FontSettings::default()).expect("embedded font");
        let lm = font.horizontal_line_metrics(1.0).expect("font has horizontal metrics");
        let px = height / (lm.ascent - lm.descent);
        let face = ttf_parser::Face::parse(data, 0).expect("embedded font");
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
    micro: Font,
    // the text column every view writes in: x, top margin, width
    left: i32,
    top: i32,
    colw: i32,
}

impl Canvas {
    fn new(w: i32, h: i32) -> Canvas {
        let colw = (w - 120).min(COL_MAX);
        Canvas {
            w,
            h,
            back: vec![BG; (w * h) as usize],
            font: Font::new(FONT_TTF, FONT_PX),
            micro: Font::new(MICRO_FONT, 22.0),
            left: (w - colw) / 2,
            top: h / 9,
            colw,
        }
    }

    fn label(&mut self, text: &str, x: i32, base: i32, width: i32) -> i32 {
        std::mem::swap(&mut self.font, &mut self.micro);
        let end = self.draw_clipped(text.as_bytes(), x, base, FG, width);
        std::mem::swap(&mut self.font, &mut self.micro);
        end
    }

    fn icon(&mut self, mask: &[u8; 576], x: i32, y: i32) {
        for (i, &pixel) in mask.iter().enumerate() {
            if pixel != 0 {
                self.fill(x + (i % 24) as i32, y + (i / 24) as i32, 1, 1, FG);
            }
        }
    }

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
    Search,
    DeleteNote,
    New,
    Quit,
    Demo,
    Settings,
    ViewAt(usize), // Ctrl+1 … Ctrl+9, Ctrl+0: the first ten views
    PrevView,      // Ctrl+Up
    NextView,      // Ctrl+Down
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
                        (b'~', n @ 41..=50) => Key::ViewAt(n as usize - 41),
                        (b'~', 51) => Key::PrevView,
                        (b'~', 52) => Key::NextView,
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
            0x07 => Key::Demo,     // Ctrl+G
            0x04 => Key::DeleteNote, // Ctrl+D
            0x10 => Key::Search,  // Ctrl+P
            0x0e => Key::New,      // Ctrl+N
            0x0f => Key::Settings, // Ctrl+O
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
    data: Option<Vec<u8>>,
    words: Vec<search::Word>,
    version: Option<Stamp>,
    conflict: bool,
    mtime: SystemTime,
}

/// what identifies a file version for us: replaced (rename), rewritten or resized means changed
type Stamp = (u64, i64, i64, u64);

fn stamp(p: &Path) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(p).ok().map(|m| (m.ino(), m.mtime(), m.mtime_nsec(), m.size()))
}

fn is_note(name: &str) -> bool {
    note::is_note(name)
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

/// DIR/UUID.json and the new note's fields
fn new_note_path(dir: &Path) -> (PathBuf, note::Fields) {
    let id = note::new_id();
    (dir.join(format!("{id}.json")), note::fresh(&id))
}

/// DIR/YYYYMMDDHHMM.EXT, with -2, -3, .. if taken: notes and records alike
fn new_id_path(dir: &Path, ext: &str) -> PathBuf {
    let (y, mo, d, h, mi, _) = utc(now_secs());
    let id = format!("{y:04}{mo:02}{d:02}{h:02}{mi:02}");
    let mut p = dir.join(format!("{id}.{ext}"));
    let mut k = 2;
    while p.exists() {
        p = dir.join(format!("{id}-{k}.{ext}"));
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
fn append_excerpt(out: &mut String, bytes: &[u8]) {
    for c in String::from_utf8_lossy(bytes).chars() {
        if c.is_whitespace() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
}

const SAVE_FAILED: &str = "could not save";

struct Ed {
    t: Vec<u8>,
    cur: usize,
    dirty: bool,
    goalx: Option<f32>, // x the cursor aims for when moving up and down
    path: Option<PathBuf>, // the open note; None: nothing to save to
    fields: note::Fields,  // the open note's other fields, written back untouched
    stamp: Option<Stamp>,  // the open note's file as we last read or wrote it
    notice: Option<String>, // shown muted at the top, e.g. when not saving
    ls: Vec<usize>, // ls[k] = byte offset where visual line k starts
    lineh: i32,
    vis: usize,
    scroll: usize,
    // the folder and its list
    dir: Option<PathBuf>,
    in_list: bool,
    list: Vec<Entry>, // newest first
    sel: usize,
    lscroll: usize,
    confirm_delete: Option<(PathBuf, Option<Stamp>)>,
    query: Vec<u8>,
    query_cur: usize,
    results: Vec<(usize, Option<search::Hit>)>,
    positions: HashMap<PathBuf, usize>,
    saved: bool,
}

impl Ed {
    fn new(cv: &Canvas) -> Ed {
        let lineh = LINE_HEIGHT;
        Ed {
            t: Vec::new(),
            cur: 0,
            dirty: false,
            goalx: None,
            path: None,
            fields: note::Fields::new(),
            stamp: None,
            notice: None,
            ls: Vec::new(),
            lineh,
            vis: ((cv.h - 2 * cv.top) / lineh).max(1) as usize,
            scroll: 0,
            dir: None,
            in_list: false,
            list: Vec::new(),
            sel: 0,
            lscroll: 0,
            confirm_delete: None,
            query: Vec::new(),
            query_cur: 0,
            results: Vec::new(),
            positions: HashMap::new(),
            saved: false,
        }
    }

    fn reset_notebook(&mut self, dir: PathBuf) {
        self.t.clear();
        self.cur = 0;
        self.dirty = false;
        self.goalx = None;
        self.path = None;
        self.stamp = None;
        self.notice = None;
        self.ls.clear();
        self.scroll = 0;
        self.dir = Some(dir);
        self.in_list = true;
        self.list.clear();
        self.sel = 0;
        self.lscroll = 0;
        self.confirm_delete = None;
        self.query.clear();
        self.query_cur = 0;
        self.results.clear();
        self.positions.clear();
        self.saved = false;
        self.rescan(None);
        if let Some(entry) = self.list.first() {
            self.open(entry.path.clone(), false);
        } else {
            self.new_note();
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
    fn measure(&mut self, cv: &mut Canvas, a: usize, b: usize) -> f32 {
        let (t, f) = (&self.t, &mut cv.font);
        let (mut x, mut prev, mut i) = (0.0, '\0', a);
        while i < b {
            let (c, len) = dec(t, i);
            x += f.step(prev, c);
            prev = c;
            i += len;
        }
        x
    }

    fn layout(&mut self, cv: &mut Canvas) {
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
            let a = cv.font.step(prev, c);
            if x + a > cv.colw as f32 && i > start && c != ' ' {
                self.ls.push(start);
                start = if brk > start { brk } else { i };
                brk = 0;
                x = self.measure(cv, start, i);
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

    fn pos_at_x(&mut self, cv: &mut Canvas, k: usize, gx: f32) -> usize {
        let (mut i, lim) = (self.ls[k], self.line_limit(k));
        let (mut x, mut prev) = (0.0, '\0');
        while i < lim {
            let (c, len) = dec(&self.t, i);
            let a = cv.font.step(prev, c);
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
    fn render(&mut self, cv: &mut Canvas, show_shortcuts: bool) {
        cv.back.fill(BG);
        let base = cv.h - cv.top / 3;
        let mut x = cv.left;
        let end = cv.left + cv.colw;
        if let Some(msg) = &self.notice {
            cv.draw_clipped(msg.as_bytes(), x, base, FG, cv.colw);
        } else if self.in_list {
            if show_shortcuts {
                cv.label("CTRL+N NEW   CTRL+D DELETE   ENTER OPEN   ESC BACK", x, base, cv.colw);
            }
        } else {
            if self.saved && !self.dirty {
                cv.icon(CHECK_ICON, x, base - 21);
                x = cv.label("SAVED", x + 30, base, end - x - 30) + 32;
            }
            if show_shortcuts && self.dir.is_some() {
                cv.label("CTRL+N NEW   CTRL+P NOTES   CTRL+S SAVE", x, base, end - x);
            }
        }
        if self.in_list {
            self.render_list(cv);
        } else {
            self.render_text(cv);
        }
    }

    fn render_text(&mut self, cv: &mut Canvas) {
        self.layout(cv);
        let cl = self.line_of(self.cur);
        if cl < self.scroll {
            self.scroll = cl;
        }
        if cl >= self.scroll + self.vis {
            self.scroll = cl + 1 - self.vis;
        }
        let (ascent, descent) = (cv.font.ascent, cv.font.descent);
        for k in self.scroll..self.ls.len().min(self.scroll + self.vis) {
            let base = cv.top + (k - self.scroll) as i32 * self.lineh + ascent;
            let line = &self.t[self.ls[k]..self.line_end(k)];
            cv.draw_text(line, cv.left, base, FG);
        }
        let cx = cv.left + (self.measure(cv, self.ls[cl], self.cur) + 0.5) as i32;
        let cy = cv.top + (cl - self.scroll) as i32 * self.lineh;
        cv.fill(cx - 1, cy - 2, 2, ascent - descent + 4, FG);
        if self.t.is_empty() && self.path.is_some() && self.stamp.is_none() {
            cv.label("START TYPING", cx + 14, cy + ascent, cv.colw - 14);
        }
    }

    fn result_rows(&self, cv: &Canvas) -> usize {
        ((cv.h - 2 * cv.top - SEARCH_HEADER_HEIGHT) / RESULT_ROW_HEIGHT).max(1) as usize
    }

    fn render_list(&mut self, cv: &mut Canvas) {
        let rows = self.result_rows(cv);
        self.lscroll = self.lscroll.min(self.sel).max((self.sel + 1).saturating_sub(rows));
        let (left, colw) = (cv.left, cv.colw);
        let ascent = cv.font.ascent;
        let query_x = left;
        let results_top = cv.top + SEARCH_HEADER_HEIGHT;
        let mut start = 0;
        while start < self.query_cur
            && cv.width(&self.query[start..self.query_cur]) > colw - 4
        {
            start += dec(&self.query, start).1;
        }
        let query_base = cv.top + ascent;
        cv.icon(SEARCH_ICON, left - 36, query_base - 21);
        cv.draw_clipped(&self.query[start..], query_x, query_base, FG, colw);
        let caret = query_x + cv.width(&self.query[start..self.query_cur]);
        cv.fill(caret, cv.top, 2, FONT_PX as i32, FG);

        if self.results.is_empty() {
            let text = if self.list.is_empty() { "NO NOTES" } else { "NO MATCHES" };
            cv.label(text, left, results_top + ascent + RESULT_TOP_PADDING, colw);
        }
        for k in self.lscroll..self.results.len().min(self.lscroll + rows) {
            let (index, hit) = &self.results[k];
            let entry = &self.list[*index];
            let y = results_top + (k - self.lscroll) as i32 * RESULT_ROW_HEIGHT;
            if k == self.sel {
                cv.fill(left, y, colw, SELECTION_RULE_HEIGHT, FG);
            }
            let base = y + ascent + RESULT_TOP_PADDING;
            let Some(data) = &entry.data else {
                cv.draw_text(b"(unreadable)", left, base, FG);
                continue;
            };
            let Some(first) = entry.words.first() else {
                let text = String::from_utf8_lossy(data);
                let text = text.trim();
                let text = if text.is_empty() { "(empty)" } else { text };
                cv.draw_clipped(text.as_bytes(), left, base, FG, colw);
                continue;
            };
            let (start, end) = hit.as_ref().map_or((first.start, first.end), |h| (h.start, h.end));
            let context = entry.words.partition_point(|word| word.start < start.saturating_sub(24));
            let from = entry.words[context].start;
            let to = entry.words.partition_point(|word| word.start < end.saturating_add(160));
            let to = entry.words.get(to).map_or(data.len(), |word| word.start);
            let mut excerpt = String::new();
            if from > first.start {
                excerpt.push_str("… ");
            }
            append_excerpt(&mut excerpt, &data[from..start]);
            let mark_start = excerpt.len();
            append_excerpt(&mut excerpt, &data[start..end]);
            let mark_end = excerpt.len();
            let mut context_end = end;
            while context_end < to && context_end - end < 200 {
                context_end += dec(data, context_end).1;
            }
            append_excerpt(&mut excerpt, &data[end..context_end]);
            excerpt.truncate(excerpt.trim_end().len());
            if context_end < data.len() {
                excerpt.push('…');
            }
            if entry.conflict {
                excerpt.insert_str(0, "Conflict copy · ");
            }
            let shift = if entry.conflict { "Conflict copy · ".len() } else { 0 };
            let bytes = excerpt.as_bytes();
            let split = bytes.iter().enumerate().filter(|(_, c)| **c == b' ')
                .take_while(|(i, _)| cv.width(&bytes[..*i]) <= colw)
                .map(|(i, _)| i).last().unwrap_or(bytes.len());
            let second = (split + 1).min(bytes.len());
            let text_lines = if cv.width(bytes) <= colw {
                [(0, bytes.len()), (bytes.len(), bytes.len())]
            } else {
                [(0, split), (second, bytes.len())]
            };
            for (row, (a, b)) in text_lines.into_iter().enumerate() {
                let baseline = base + row as i32 * EXCERPT_LINE_HEIGHT;
                cv.draw_clipped(&bytes[a..b], left, baseline, FG, colw);
                if hit.is_some() {
                    let lo = (mark_start + shift).max(a);
                    let hi = (mark_end + shift).min(b);
                    if lo < hi {
                        let x = cv.width(&bytes[a..lo]);
                        let w = cv.width(&bytes[a..hi]).min(colw) - x;
                        cv.fill(left + x, baseline + 5, w, 1, FG);
                    }
                }
            }
        }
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
        let kept = on_disk.is_some() && on_disk != self.stamp;
        if kept && fs::rename(&path, conflict_path(&path)).is_err() {
            self.notice = Some(SAVE_FAILED.into());
            return;
        }
        match write_atomic(&path, &note::encode(&self.fields, &self.t)) {
            Ok(()) => {
                self.saved = true;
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
        let Ok((t, fields)) = note::read(path) else { return false };
        self.t = t;
        self.fields = fields;
        self.stamp = now;
        self.cur = self.cur.min(self.t.len());
        while self.cur > 0 && self.cur < self.t.len() && self.t[self.cur] & 0xC0 == 0x80 {
            self.cur -= 1;
        }
        self.goalx = None;
        true
    }

    fn selected(&self) -> Option<&Entry> {
        self.results.get(self.sel).map(|(i, _)| &self.list[*i])
    }

    fn filter(&mut self, prefer: Option<PathBuf>) {
        let query = search::words(&self.query);
        self.results = self.list.iter().enumerate().filter_map(|(i, entry)| {
            if self.query.iter().all(u8::is_ascii_whitespace) {
                Some((i, None))
            } else {
                search::best(&query, &entry.words).map(|hit| (i, Some(hit)))
            }
        }).collect();
        self.results.sort_by_key(|(_, hit)| hit.as_ref().map(|h| h.rank));
        self.sel = prefer.and_then(|path| self.results.iter().position(|(i, _)| self.list[*i].path == path))
            .unwrap_or(0);
    }

    /// Keep the cached text and normalized words for unchanged files.
    fn rescan(&mut self, prefer: Option<PathBuf>) {
        let Some(dir) = &self.dir else { return };
        let keep = prefer.or_else(|| self.selected().map(|e| e.path.clone()));
        let mut old: HashMap<_, _> = self.list.drain(..).map(|e| (e.path.clone(), e)).collect();
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            let Ok(md) = e.metadata() else { continue };
            if !is_note(&name) || !md.is_file() {
                continue;
            }
            let path = e.path();
            let version = stamp(&path);
            if let Some(entry) = old.remove(&path) {
                if version.is_some() && entry.version == version && entry.data.is_some() {
                    self.list.push(entry);
                    continue;
                }
            }
            let data = fs::read(&path).ok().and_then(|b| note::parse(&b)).map(|(t, f)| note::display(&t, &f));
            let words = search::words(data.as_deref().unwrap_or_default());
            self.list.push(Entry {
                conflict: name.contains(".sync-conflict-"),
                path,
                data,
                words,
                version,
                mtime: md.modified().unwrap_or(UNIX_EPOCH),
            });
        }
        self.list.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| b.path.cmp(&a.path)));
        self.filter(keep);
        if let Some((path, version)) = &self.confirm_delete {
            if self.selected().is_none_or(|entry| &entry.path != path || entry.version != *version) {
                self.confirm_delete = None;
                self.notice = Some("The selection changed. Press Ctrl+D to delete.".into());
            }
        }
    }

    fn flush_note(&mut self) -> bool {
        if self.dirty {
            self.save();
        }
        !self.dirty
    }

    fn remember_position(&mut self) {
        if let Some(path) = &self.path {
            self.positions.insert(path.clone(), self.cur);
        }
    }

    fn open(&mut self, path: PathBuf, find_passage: bool) {
        if !self.flush_note() {
            return;
        }
        let version = stamp(&path);
        match note::read(&path) {
            Ok((t, fields)) => {
                let passage = if find_passage {
                    let Some(hit) = search::best(&search::words(&self.query), &search::words(&t)) else {
                        self.rescan(None);
                        self.notice = Some("The match changed on disk.".into());
                        return;
                    };
                    Some(hit.start)
                } else {
                    None
                };
                self.remember_position();
                self.stamp = version;
                self.cur = passage.or_else(|| self.positions.get(&path).copied()).unwrap_or(t.len()).min(t.len());
                while self.cur > 0 && self.cur < t.len() && t[self.cur] & 0xC0 == 0x80 {
                    self.cur -= 1;
                }
                self.t = t;
                self.fields = fields;
                self.path = Some(path);
                self.saved = false;
                self.goalx = None;
                self.scroll = 0;
                self.notice = None;
                self.in_list = false;
            }
            Err(e) => {
                if self.in_list {
                    self.rescan(None);
                }
                self.notice = Some(format!("could not read {}: {e}", path.display()));
            }
        }
    }

    fn new_note(&mut self) {
        if self.dir.is_none() || !self.flush_note() {
            return;
        }
        let (path, fields) = new_note_path(self.dir.as_ref().unwrap());
        self.remember_position();
        self.path = Some(path);
        self.fields = fields;
        self.stamp = None;
        self.t.clear();
        self.cur = 0;
        self.saved = false;
        self.goalx = None;
        self.scroll = 0;
        self.notice = None;
        self.in_list = false;
    }

    fn show_list(&mut self) {
        self.query.clear();
        self.query_cur = 0;
        self.lscroll = 0;
        self.rescan(None);
        self.sel = self.list.iter().position(|e| Some(&e.path) != self.path.as_ref()).unwrap_or(0);
        self.in_list = true;
    }

    // ---- keys ----
    fn move_vert(&mut self, cv: &mut Canvas, dl: isize) {
        let cl = self.line_of(self.cur);
        let g = match self.goalx {
            Some(g) => g,
            None => self.measure(cv, self.ls[cl], self.cur),
        };
        let k = cl as isize + dl;
        self.cur = if k < 0 {
            0
        } else if k as usize >= self.ls.len() {
            self.t.len()
        } else {
            self.pos_at_x(cv, k as usize, g)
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

    fn handle_key(&mut self, cv: &mut Canvas, key: Key) {
        if self.in_list {
            self.list_key(cv, key);
        } else {
            self.edit_key(cv, key);
        }
    }

    fn edit_key(&mut self, cv: &mut Canvas, k: Key) {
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
            Key::Esc | Key::Search => {
                if self.dir.is_some() {
                    self.show_list();
                }
            }
            Key::Quit => {}
            _ => {
                self.layout(cv); // earlier keys of this read may have edited the text
                let cl = self.line_of(self.cur);
                match k {
                    Key::Up => self.move_vert(cv, -1),
                    Key::Down => self.move_vert(cv, 1),
                    Key::PgUp => self.move_vert(cv, 1 - self.vis as isize),
                    Key::PgDn => self.move_vert(cv, self.vis as isize - 1),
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

    fn list_key(&mut self, cv: &mut Canvas, k: Key) {
        if let Some((path, version)) = self.confirm_delete.take() {
            self.notice = None;
            if k == Key::Enter {
                if stamp(&path) != version {
                    self.notice = Some("The note changed. Select it again to delete.".into());
                } else {
                    match fs::remove_file(&path) {
                        Ok(()) => {
                            self.positions.remove(&path);
                            if self.path.as_ref() == Some(&path) {
                                self.path = None;
                                self.stamp = None;
                                self.t.clear();
                                self.cur = 0;
                                self.dirty = false;
                                self.saved = false;
                            }
                        }
                        Err(e) => self.notice = Some(format!("could not delete: {e}")),
                    }
                }
                self.rescan(None);
            }
            return;
        }
        let last = self.results.len().saturating_sub(1);
        let page = self.result_rows(cv);
        let start = self.query_cur;
        let changed = match k {
            Key::Byte(c) => {
                self.query.insert(start, c);
                self.query_cur += 1;
                true
            }
            Key::Bksp | Key::WordBack if start > 0 => {
                let mut from = prev_char(&self.query, start);
                if k == Key::WordBack {
                    for word in search::words(&self.query[..start]).into_iter().rev().take(1) {
                        from = word.start;
                    }
                }
                self.query.drain(from..start);
                self.query_cur = from;
                true
            }
            Key::Del if start < self.query.len() => {
                self.query.drain(start..start + dec(&self.query, start).1);
                true
            }
            _ => false,
        };
        if changed {
            self.lscroll = 0;
            self.filter(None);
            return;
        }
        match k {
            Key::Left => self.query_cur = prev_char(&self.query, start),
            Key::Right if start < self.query.len() => self.query_cur += dec(&self.query, start).1,
            Key::Home => self.query_cur = 0,
            Key::End => self.query_cur = self.query.len(),
            Key::Up => self.sel = self.sel.saturating_sub(1),
            Key::Down => self.sel = (self.sel + 1).min(last),
            Key::PgUp => self.sel = self.sel.saturating_sub(page),
            Key::PgDn => self.sel = (self.sel + page).min(last),
            Key::Enter => {
                if let Some(e) = self.selected() {
                    self.open(e.path.clone(), self.results[self.sel].1.is_some());
                }
            }
            Key::Save => self.save(),
            Key::New => self.new_note(),
            Key::Esc | Key::Search => {
                if self.path.is_some() {
                    self.in_list = false;
                } else if self.list.is_empty() {
                    self.new_note();
                }
            }
            Key::DeleteNote => {
                if let Some(e) = self.selected() {
                    let path = e.path.clone();
                    if self.path.as_ref() == Some(&path) && !self.flush_note() {
                        return;
                    }
                    self.confirm_delete = Some((path.clone(), stamp(&path)));
                    self.notice = Some("Delete selected note? Enter deletes, Esc cancels.".into());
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

fn shot(out: &str, input: &str, query: Option<&str>) -> io::Result<()> {
    let mut cv = Canvas::new(1280, 800);
    let mut ed = Ed::new(&cv);
    if input == "--settings" {
        let mut w = wifi::Wifi::sample(
            "wpa_state=COMPLETED\nssid=Home\nip_address=192.168.178.23\n",
            "network id / ssid / bssid / flags\n0\tHome\tany\t[CURRENT]\n1\tPhone hotspot\tany\t\n",
            "bssid / frequency / signal level / flags / ssid\n\
             a\t5180\t-48\t[WPA2-PSK-CCMP][ESS]\tHome\n\
             b\t2437\t-66\t[WPA2-PSK-CCMP][ESS]\tFRITZ!Box 7590 XY\n\
             c\t2462\t-71\t[ESS]\tCafe Ost Guest\n\
             d\t2412\t-80\t[RSN-SAE-CCMP][ESS]\tNeighbour WPA3\n",
        );
        w.render(&mut cv, query.is_some());
        view::Rail::default().draw(&mut cv, &[view::NOTES_ICON], 0, false);
        return write_ppm(out, &cv);
    }
    if Path::new(input).is_dir() {
        ed.dir = Some(input.into());
        ed.query = query.unwrap_or_default().as_bytes().to_vec();
        ed.query_cur = ed.query.len();
        ed.rescan(None);
        ed.in_list = true;
    } else {
        if query.is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a search query requires a notes directory"));
        }
        ed.t = note::read(Path::new(input))?.0;
        ed.dir = Path::new(input).parent().map(Path::to_path_buf);
        ed.cur = ed.t.len();
    }
    ed.render(&mut cv, false);
    view::Rail::default().draw(&mut cv, &[view::NOTES_ICON], 0, false);
    write_ppm(out, &cv)
}

/// one vibe-coded view on a vault, headless: the dev loop on the PC
fn shot_view(out: &str, dir: &Path, vault: &Path) -> io::Result<()> {
    use view::View;
    let mut cv = Canvas::new(1280, 800);
    let mut v = wasm::WasmView::load(dir, vault)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no manifest.json and view.wasm there"))?;
    v.render(&mut cv, false);
    if let Some(why) = v.take_failure() {
        eprintln!("notes: {why}");
    }
    view::Rail::default().draw(&mut cv, &[view::NOTES_ICON, v.icon()], 1, false);
    write_ppm(out, &cv)
}

fn write_ppm(out: &str, cv: &Canvas) -> io::Result<()> {
    let mut ppm = format!("P6\n{} {}\n255\n", cv.w, cv.h).into_bytes();
    for p in &cv.back {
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

// The console sends nothing usable for Ctrl+digit (Ctrl+3 is ESC, Ctrl+8 is DEL) and the same
// bytes for Ctrl+Up as for Up, so while notes runs, the kernel keymap sends our own sequences
// for them: ESC [ 41 ~ … ESC [ 52 ~ (see keys()), through function-key strings F21 and up,
// which the default keymap leaves unused.
const KDGKBENT: libc::Ioctl = 0x4B46;
const KDSKBENT: libc::Ioctl = 0x4B47;
const KDGKBSENT: libc::Ioctl = 0x4B48;
const KDSKBSENT: libc::Ioctl = 0x4B49;
const CTRL_TABLE: u8 = 1 << 2; // KG_CTRL
const KT_FN: u16 = 1;
const FIRST_FREE_FN: u8 = 30; // K_F21
/// keycodes of 1 … 9, 0, Up, Down: Ctrl plus these become ESC [ 41 ~ … ESC [ 52 ~
const VIEW_KEYCODES: [u8; 12] = [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 103, 108];

#[repr(C)]
struct KbEntry {
    table: u8,
    index: u8,
    value: u16,
}

#[repr(C)]
struct KbString {
    func: u8,
    string: [u8; 512],
}

/// what the keymap held before bind_view_keys, put back by restore_tty
static KEYMAP: OnceLock<Vec<(KbEntry, KbString)>> = OnceLock::new();

/// best effort: without it (no permission) views just can't be switched by key
fn bind_view_keys(fd: libc::c_int) {
    let mut saved = Vec::new();
    for (i, &code) in VIEW_KEYCODES.iter().enumerate() {
        let func = FIRST_FREE_FN + i as u8;
        let mut old = (KbEntry { table: CTRL_TABLE, index: code, value: 0 }, KbString { func, string: [0; 512] });
        if unsafe { libc::ioctl(fd, KDGKBENT, &mut old.0) != 0 || libc::ioctl(fd, KDGKBSENT, &mut old.1) != 0 } {
            break;
        }
        let mut new = KbString { func, string: [0; 512] };
        let seq = format!("\x1b[{}~", 41 + i);
        new.string[..seq.len()].copy_from_slice(seq.as_bytes());
        let entry = KbEntry { table: CTRL_TABLE, index: code, value: KT_FN << 8 | func as u16 };
        saved.push(old);
        if unsafe { libc::ioctl(fd, KDSKBSENT, &new) != 0 || libc::ioctl(fd, KDSKBENT, &entry) != 0 } {
            break;
        }
    }
    let _ = KEYMAP.set(saved);
}
static QUIT: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_: libc::c_int) {
    QUIT.store(true, Ordering::Relaxed);
}

/// back to text mode and cooked input, so the shell init falls back to is usable
fn restore_tty() {
    if let Some((fd, tio)) = TTY.get() {
        unsafe {
            libc::ioctl(*fd, KDSETMODE, KD_TEXT);
            for (entry, string) in KEYMAP.get().into_iter().flatten() {
                libc::ioctl(*fd, KDSKBSENT, string);
                libc::ioctl(*fd, KDSKBENT, entry);
            }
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
        bind_view_keys(fd);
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

// The console input stream omits modifier presses and releases.
fn console_ctrl_held(fd: libc::c_int) -> bool {
    const TIOCL_GETSHIFTSTATE: u8 = 6;
    const CTRL_MASK: u8 = (1 << 2) | (1 << 6) | (1 << 7); // KG_CTRL, KG_CTRLL, KG_CTRLR
    let mut state = TIOCL_GETSHIFTSTATE;
    let result = unsafe { libc::ioctl(fd, libc::TIOCLINUX as libc::Ioctl, &mut state) };
    result == 0 && state & CTRL_MASK != 0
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

/// one more folder for an inotify fd from `watch`; again for the same folder is harmless
fn add_watch(fd: libc::c_int, dir: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return };
    if fd >= 0 {
        let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_DELETE | libc::IN_CREATE;
        unsafe { libc::inotify_add_watch(fd, c.as_ptr(), mask) };
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 6 && args[1] == "--shot" && args[3] == "--view" {
        if let Err(e) = shot_view(&args[2], Path::new(&args[4]), Path::new(&args[5])) {
            eprintln!("notes: {e}");
            std::process::exit(1);
        }
        return;
    }
    if (4..=5).contains(&args.len()) && args[1] == "--shot" {
        if let Err(e) = shot(&args[2], &args[3], args.get(4).map(String::as_str)) {
            eprintln!("notes: {e}");
            std::process::exit(1);
        }
        return;
    }
    if !(2..=3).contains(&args.len()) || (args[1] == "-n" && args.len() == 3) {
        eprintln!("usage: notes DIR [VIEWS] | notes -n | notes --shot OUT.ppm PATH [QUERY] | notes --shot OUT.ppm --view DIR VAULT");
        std::process::exit(2);
    }
    let dir = (args[1] != "-n").then(|| PathBuf::from(&args[1]));
    let views = args.get(2).map(PathBuf::from);
    for d in dir.iter().chain(&views) {
        if let Err(e) = fs::create_dir_all(d).and_then(|_| fs::read_dir(d).map(drop)) {
            eprintln!("notes: {}: {e}", d.display());
            std::process::exit(1);
        }
    }

    let fb = Fb::open().unwrap_or_else(|e| {
        eprintln!("notes: {e}");
        std::process::exit(1);
    });
    let mut session = session::Session::new(fb.w, fb.h, dir, views);
    let tty = raw_tty();
    let mut ctrl_held = console_ctrl_held(tty);
    session.render(ctrl_held);
    fb.present(&session.cv.back);
    let mut last_activity = Instant::now();
    let mut buf = [0u8; 512];
    while !QUIT.load(Ordering::Relaxed) {
        let timeout = session.timeout(last_activity.elapsed());
        // Check the console modifier state even when no character was typed.
        let poll_timeout = if session.demo_active() {
            timeout
        } else if timeout < 0 {
            60
        } else {
            timeout.min(60)
        };
        let (ino, vino) = (session.watch_fd(), session.views_fd());
        let mut fds = [
            libc::pollfd { fd: tty, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: ino, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: vino, events: libc::POLLIN, revents: 0 },
        ];
        let r = unsafe { libc::poll(fds.as_mut_ptr(), 3, poll_timeout) };
        if r < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        let held = !session.demo_active() && console_ctrl_held(tty);
        let mut redraw = held != ctrl_held;
        ctrl_held = held;
        if r == 0 && session.timeout(last_activity.elapsed()) == 0 {
            session.on_timeout();
            last_activity = Instant::now();
            redraw = true;
        }
        if fds[1].revents & libc::POLLIN != 0 {
            while read_some(ino, &mut buf) > 0 {} // the events only say "look again"
            redraw |= session.on_disk_change();
            last_activity = Instant::now();
        }
        if fds[2].revents & libc::POLLIN != 0 {
            while read_some(vino, &mut buf) > 0 {}
            session.on_views_change();
            redraw = true;
        }
        let mut len = if fds[0].revents & libc::POLLIN != 0 {
            read_some(tty, &mut buf[..256])
        } else {
            0
        };
        if len == 0 {
            if redraw {
                session.render(ctrl_held);
                fb.present(&session.cv.back);
            }
            continue;
        }
        // a lone ESC byte may be followed by the rest of its sequence a moment later
        if buf[len - 1] == 0x1b || (len >= 2 && buf[len - 2] == 0x1b) {
            if poll_in(tty, 30) > 0 {
                len += read_some(tty, &mut buf[len..len + 256]);
            }
        }
        if session.handle(&buf[..len]) {
            break;
        }
        last_activity = Instant::now();
        session.render(ctrl_held);
        fb.present(&session.cv.back);
    }
    session.shutdown();
    restore_tty();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// an editor with its own canvas, so the tests can type at it
    struct T {
        e: Ed,
        cv: Canvas,
    }

    impl std::ops::Deref for T {
        type Target = Ed;
        fn deref(&self) -> &Ed {
            &self.e
        }
    }

    impl std::ops::DerefMut for T {
        fn deref_mut(&mut self) -> &mut Ed {
            &mut self.e
        }
    }

    impl T {
        fn new() -> T {
            let cv = Canvas::new(1280, 800);
            T { e: Ed::new(&cv), cv }
        }
        fn handle(&mut self, b: &[u8]) {
            for k in keys(b) {
                self.e.handle_key(&mut self.cv, k);
            }
        }
        fn layout(&mut self) {
            self.e.layout(&mut self.cv);
        }
        fn render(&mut self, shortcuts: bool) {
            self.e.render(&mut self.cv, shortcuts);
        }
    }

    fn ed(text: &str) -> T {
        let mut e = T::new();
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
    fn folder(name: &str, files: &[(&str, &str)]) -> T {
        let d = tmpdir(name);
        for (n, t) in files {
            fs::write(d.join(n), if n.ends_with(".json") { nj(t) } else { t.to_string() }).unwrap();
        }
        let mut e = T::new();
        e.dir = Some(d);
        e.rescan(None);
        e.in_list = true;
        e
    }
    /// a note file's bytes with this text
    fn nj(text: &str) -> String {
        serde_json::json!({"kind": "note", "id": "x", "text": text}).to_string()
    }
    /// a note file's text
    fn text_of(p: &Path) -> String {
        String::from_utf8(note::read(p).unwrap().0).unwrap()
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
        e.render(false);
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
    fn view_keys() {
        assert_eq!(keys(b"\x1b[41~\x1b[50~"), vec![Key::ViewAt(0), Key::ViewAt(9)]);
        assert_eq!(keys(b"\x1b[51~\x1b[52~"), vec![Key::PrevView, Key::NextView]);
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
            &[("a.json", "\n  # Alpha\nbody"), ("b.json", "beta"), ("old.md", "not a note any more"), (".x.json.tmp", "temp"), ("pic.png", "")],
        );
        // same-second mtimes fall back to name order, newest name first
        let bodies: Vec<&[u8]> = e.list.iter().map(|x| x.data.as_deref().unwrap()).collect();
        assert_eq!(bodies.len(), 2);
        assert!(bodies.contains(&b"\n  # Alpha\nbody".as_slice()) && bodies.contains(&b"beta".as_slice()));
        let c = folder("conflict", &[("n.sync-conflict-20261208-101010-ABCDEFG.json", "x")]);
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
        assert!(n[0].ends_with(".json") && n[0].len() == 36 + ".json".len(), "{n:?}");
        assert_eq!(text_of(e.path.as_ref().unwrap()), "Hello");
        e.handle(b"\x1b");
        assert!(e.in_list);
        assert_eq!(e.list[0].data.as_deref(), Some(b"Hello".as_slice()));
    }

    #[test]
    fn reloads_when_changed_elsewhere() {
        let mut e = folder("reload", &[("n.json", "mine")]);
        e.handle(b"\r"); // open
        assert_eq!(s(&e), "mine");
        fs::write(e.dir.as_ref().unwrap().join("n.json"), nj("theirs, longer")).unwrap();
        assert!(e.on_disk_change());
        assert_eq!(s(&e), "theirs, longer");
        assert!(!e.on_disk_change(), "a second look finds nothing new");
        e.handle(b"!"); // our own save must not count as a change elsewhere
        e.save();
        assert!(!e.on_disk_change());
        assert_eq!(names(&e), vec!["n.json"]);
    }

    #[test]
    fn unsaved_typing_plus_change_elsewhere_keeps_both() {
        let mut e = folder("both", &[("n.json", "base")]);
        e.handle(b"\r\x1b[F ours");
        let p = e.dir.as_ref().unwrap().join("n.json");
        fs::write(&p, nj("base theirs")).unwrap();
        assert!(!e.on_disk_change(), "no reload over unsaved typing");
        e.save();
        assert_eq!(text_of(&p), "base ours");
        let n = names(&e);
        assert_eq!(n.len(), 2, "{n:?}");
        let other = n.iter().find(|x| x.contains(".sync-conflict-") && x.ends_with("-mac.json")).unwrap();
        assert_eq!(text_of(&e.dir.as_ref().unwrap().join(other)), "base theirs");
        assert!(e.notice.is_some());
    }

    #[test]
    fn delete_needs_enter() {
        let mut e = folder("delete", &[("n.json", "x")]);
        e.handle(b"\x04x");
        assert_eq!(names(&e), vec!["n.json"]);
        e.handle(b"\x04\r");
        assert!(names(&e).is_empty());
        assert!(e.list.is_empty());
    }

    #[test]
    fn search_ranks_body_matches_and_opens_at_utf8_offset() {
        let body = "行頭\n\nEarlier text. Café battery replacement instructions.";
        let mut e = folder("search", &[("exact.json", body), ("prefix.json", "Cafe battery replacements"), ("loose.json", "Café battx repxl")]);
        e.handle(b"cafe battery replacement");
        assert_eq!(e.selected().unwrap().path.file_name().unwrap(), "exact.json");
        e.handle(b"\r");
        assert_eq!(e.cur, body.find("Café").unwrap());
        e.handle(b"\x10batt repl");
        assert_eq!(e.query, b"batt repl");
        assert_eq!(e.results.len(), 3);
        e.handle(b"\x1b");
        assert_eq!(e.cur, body.find("Café").unwrap());
        assert!(!e.in_list);
    }

    #[test]
    fn search_refresh_preserves_selection_and_rechecks_stale_hit() {
        let mut e = folder("refresh-search", &[("a.json", "battery"), ("b.json", "battery")]);
        e.handle(b"battery\x1b[B");
        let selected = e.selected().unwrap().path.clone();
        let other = e.dir.as_ref().unwrap().join("c.json");
        fs::write(other, nj("battery")).unwrap();
        assert!(e.on_disk_change());
        assert_eq!(e.selected().unwrap().path, selected);
        fs::write(&selected, nj("changed")).unwrap();
        e.handle(b"\r");
        assert!(e.in_list);
        assert!(e.notice.is_some());
        assert_eq!(e.results.len(), 2);
    }

    #[test]
    fn failed_save_keeps_draft_when_switching_or_creating() {
        let mut e = folder("failed-switch", &[("a.json", "a"), ("b.json", "b")]);
        e.handle(b"\r draft");
        let path = e.path.clone().unwrap();
        let temp = path.with_file_name(format!(".{}.tmp", path.file_name().unwrap().to_string_lossy()));
        fs::create_dir(temp).unwrap();
        e.handle(b"\x10\r\x0e");
        assert!(e.in_list && e.dirty);
        assert_eq!(e.path, Some(path));
        assert!(s(&e).contains("draft"));
        assert_eq!(e.notice.as_deref(), Some(SAVE_FAILED));
        e.handle(b"\x1b");
        assert!(!e.in_list);
    }

    #[test]
    fn disappeared_note_keeps_current_draft() {
        let mut e = folder("stale-open", &[("a.json", "a"), ("b.json", "b")]);
        e.handle(b"\r\x10");
        let current = e.path.clone();
        fs::remove_file(&e.selected().unwrap().path).unwrap();
        e.handle(b"\r");
        assert!(e.in_list && e.notice.is_some());
        assert_eq!(e.path, current);
    }

}
