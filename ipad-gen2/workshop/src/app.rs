//! The kiosk UI: search field, on-screen keyboard, results, the drawer's
//! details with its cabinet up close, and the whole wall with the hits lit.
//!
//! Two modes: *typing* (keyboard up, result list, small wall) and *browsing*
//! (one drawer's details, its cabinet zoomed in, the big wall). Rendering
//! records every tappable rectangle, so hit-testing always matches the screen.

use crate::board::{Board, Sticker, WALL_RGB};
use crate::device::{Battery, ChargeStatus};
use crate::gfx::{Canvas, Fonts, Pixmap, Rgb, Wt, H, W};

// ---- palette ------------------------------------------------------------------
const BG: Rgb = Rgb::hex(0x0f141b);
const PANEL: Rgb = Rgb::hex(0x171d26);
const LINE: Rgb = Rgb::hex(0x252d39);
const CAB: Rgb = Rgb::hex(0x222a35);
const TEXT: Rgb = Rgb::hex(0xeef1f5);
const MUTED: Rgb = Rgb::hex(0x9aa5b4);
const DIM: Rgb = Rgb::hex(0x667183);
const ACCENT: Rgb = Rgb::hex(0xff8a1f);
const ACCENT_SOFT: Rgb = Rgb::hex(0x8a4d17);
const INK: Rgb = Rgb::hex(0x141a22);
const EMPTY: Rgb = Rgb::hex(0x343d4b);
const MISSING: Rgb = Rgb::hex(0x262e3a);
const KEY: Rgb = Rgb::hex(0x2b3441);
const KEY_FN: Rgb = Rgb::hex(0x3a4556);
const KEY_DOWN: Rgb = Rgb::hex(0x56637a);

fn front(s: Sticker) -> Rgb {
    match s {
        Sticker::White => Rgb::hex(0xd3d9e2),
        Sticker::Yellow => Rgb::hex(0xeccb4f),
        Sticker::Blue => Rgb::hex(0x79b8de),
        Sticker::Green => Rgb::hex(0x93c46a),
        Sticker::Red => Rgb::hex(0xe48585),
        Sticker::Other => Rgb::hex(0xb9a3e0),
        Sticker::None => Rgb::hex(0x9099a8),
    }
}

// ---- layout ---------------------------------------------------------------------
const HEADER: i32 = 76;
const KB_Y: i32 = 436;
const KB_ROW: i32 = 66;
const LIST_W: i32 = 600;
const ROW_H: i32 = 64;
const LEFT_W: i32 = 448;

/// Searches offered on the start screen (shown only if they find something).
const SUGGEST: [&str; 10] =
    ["Widerstand", "LED", "Schraube", "Kabel", "Stecker", "Kondensator", "Diode", "Schalter", "Sensor", "Crimp"];

const KB_ROWS: [&[(&str, f32)]; 5] = [
    &[("1", 1.0), ("2", 1.0), ("3", 1.0), ("4", 1.0), ("5", 1.0), ("6", 1.0), ("7", 1.0), ("8", 1.0), ("9", 1.0), ("0", 1.0), ("⌫", 1.5)],
    &[("q", 1.0), ("w", 1.0), ("e", 1.0), ("r", 1.0), ("t", 1.0), ("z", 1.0), ("u", 1.0), ("i", 1.0), ("o", 1.0), ("p", 1.0), ("ü", 1.0)],
    &[("a", 1.0), ("s", 1.0), ("d", 1.0), ("f", 1.0), ("g", 1.0), ("h", 1.0), ("j", 1.0), ("k", 1.0), ("l", 1.0), ("ö", 1.0), ("ä", 1.0)],
    &[("y", 1.0), ("x", 1.0), ("c", 1.0), ("v", 1.0), ("b", 1.0), ("n", 1.0), ("m", 1.0), ("ß", 1.0), (",", 1.0), (".", 1.0), ("-", 1.0)],
    &[("Ω", 1.0), ("µ", 1.0), (" ", 5.0), ("Leeren", 1.8), ("Fertig", 2.2)],
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Field,
    Clear,
    Key(usize, usize),
    Result(usize),
    Drawer(usize),
    Prev,
    Next,
    List,
    Chip(usize),
    ListArea,
    CancelPower,
    ConfirmPower,
}

#[derive(Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Power {
    Normal,
    Confirm,
    Pending,
    Failed,
}

pub struct App {
    pub battery: Battery,
    pub power: Power,
    pub board: Board,
    pub cv: Canvas,
    fonts: Fonts,
    pub query: String,
    pub results: Vec<usize>,
    pub sel: Option<usize>,
    pub typing: bool,
    pub scroll: i32,
    pub pressed: Option<Target>,
    suggestions: Vec<(&'static str, usize)>,
    targets: Vec<(Rect, Target)>,
    /// The flattened wall photo, when every cabinet is placed on it.
    photo: Option<Pixmap>,
    /// `photo` scaled to the sizes the walls are shown at.
    scaled: Vec<Pixmap>,
}

impl App {
    pub fn new(board: Board, fonts: Fonts) -> App {
        let suggestions = SUGGEST
            .iter()
            .map(|s| (*s, board.search(s).len()))
            .filter(|(_, n)| *n > 0)
            .collect();
        let photo = match board.photo {
            Some((w, h)) if board.photo_complete() => Pixmap::from_rgb(w, h, WALL_RGB),
            _ => None,
        };
        App {
            battery: Battery::default(),
            power: Power::Normal,
            photo,
            scaled: Vec::new(),
            board,
            cv: Canvas::new(),
            fonts,
            query: String::new(),
            results: Vec::new(),
            sel: None,
            typing: false,
            scroll: 0,
            pressed: None,
            suggestions,
            targets: Vec::new(),
        }
    }

    /// Back to the start screen.
    pub fn reset(&mut self) {
        self.power = Power::Normal;
        self.query.clear();
        self.results.clear();
        self.sel = None;
        self.typing = false;
        self.scroll = 0;
        self.pressed = None;
    }

    pub fn is_home(&self) -> bool {
        self.query.is_empty() && self.sel.is_none() && !self.typing
    }

    fn set_query(&mut self, q: String) {
        self.query = q;
        self.results = self.board.search(&self.query);
        self.scroll = 0;
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Target> {
        self.targets.iter().rev().find(|(r, _)| r.has(x, y)).map(|(_, t)| *t)
    }

    pub fn max_scroll(&self) -> i32 {
        (self.results.len() as i32 * ROW_H - (KB_Y - HEADER)).max(0)
    }

    /// Keys act on touch-down (fast typing); everything else on release.
    pub fn acts_on_down(t: Target) -> bool {
        matches!(t, Target::Key(..))
    }

    pub fn act(&mut self, t: Target) {
        match t {
            Target::Field => {
                self.typing = true;
                self.scroll = 0;
            }
            Target::Clear => {
                self.set_query(String::new());
                self.sel = None;
            }
            Target::Key(r, k) => {
                let key = KB_ROWS[r][k].0;
                match key {
                    "⌫" => {
                        let mut q = self.query.clone();
                        q.pop();
                        self.set_query(q);
                    }
                    "Leeren" => self.set_query(String::new()),
                    "Fertig" => {
                        self.typing = false;
                        self.sel = self.results.first().copied();
                    }
                    " " if self.query.is_empty() || self.query.ends_with(' ') => {}
                    _ if self.query.chars().count() < 40 => {
                        let q = format!("{}{key}", self.query);
                        self.set_query(q);
                    }
                    _ => {}
                }
            }
            Target::Result(i) => {
                self.sel = self.results.get(i).copied();
                self.typing = false;
            }
            Target::Drawer(d) => {
                if !self.results.contains(&d) {
                    self.set_query(String::new());
                }
                self.sel = Some(d);
                self.typing = false;
            }
            Target::Prev | Target::Next => {
                let n = self.results.len();
                if let Some(p) = self.sel.and_then(|s| self.results.iter().position(|&r| r == s)) {
                    let p = if t == Target::Next { (p + 1) % n } else { (p + n - 1) % n };
                    self.sel = Some(self.results[p]);
                }
            }
            Target::List => {
                self.typing = true;
                let p = self.sel.and_then(|s| self.results.iter().position(|&r| r == s)).unwrap_or(0);
                self.scroll = (p as i32 * ROW_H - ROW_H).clamp(0, self.max_scroll());
            }
            Target::Chip(i) => {
                let q = self.suggestions[i].0.to_string();
                self.set_query(q);
                self.sel = self.results.first().copied();
                self.typing = false;
            }
            Target::CancelPower => self.power = Power::Normal,
            Target::ConfirmPower => self.power = Power::Pending,
            Target::ListArea => {}
        }
    }

    // ---- drawing helpers ------------------------------------------------------
    fn text(&mut self, x: i32, base: i32, s: &str, w: Wt, px: f32, c: Rgb) -> i32 {
        self.fonts.draw(&mut self.cv, x as f32, base as f32, s, w, px, c) as i32
    }

    fn text_c(&mut self, cx: i32, base: i32, s: &str, w: Wt, px: f32, c: Rgb) {
        let tw = self.fonts.width(s, w, px);
        self.fonts.draw(&mut self.cv, cx as f32 - tw / 2.0, base as f32, s, w, px, c);
    }

    fn text_r(&mut self, rx: i32, base: i32, s: &str, w: Wt, px: f32, c: Rgb) -> i32 {
        let tw = self.fonts.width(s, w, px);
        self.fonts.draw(&mut self.cv, rx as f32 - tw, base as f32, s, w, px, c);
        tw as i32
    }

    fn target(&mut self, x: i32, y: i32, w: i32, h: i32, t: Target) {
        self.targets.push((Rect { x, y, w, h }, t));
    }

    /// Pill button with a label; returns its width.
    fn pill(&mut self, x: i32, y: i32, h: i32, s: &str, px: f32, fg: Rgb, bg: Rgb, t: Option<Target>) -> i32 {
        let w = self.fonts.width(s, Wt::SemiBold, px) as i32 + h;
        let bg = if t.is_some() && self.pressed == t { bg.mix(TEXT, 0.25) } else { bg };
        self.cv.rrect(x, y, w, h, h as f32 / 2.0, bg);
        self.text_c(x + w / 2, y + h / 2 + (px * 0.36) as i32, s, Wt::SemiBold, px, fg);
        if let Some(t) = t {
            self.target(x, y, w, h, t);
        }
        w
    }

    // ---- screen -------------------------------------------------------------------
    pub fn render(&mut self) {
        self.targets.clear();
        self.cv.clear(BG);
        if self.typing {
            self.render_list();
            let (x, y) = (LIST_W + 16, HEADER + 10);
            self.wall(x, y, W - x - 14, KB_Y - y - 10, true);
            self.render_keyboard();
        } else {
            self.cv.rect(0, HEADER, LEFT_W, H - HEADER, PANEL);
            self.cv.rect(LEFT_W, HEADER, 1, H - HEADER, LINE);
            match self.sel {
                Some(d) => self.render_detail(d),
                None => self.render_home(),
            }
            let (x, y) = (LEFT_W + 18, HEADER + 8);
            self.wall(x, y, W - x - 14, H - y - 12, false);
        }
        self.render_header();
        if self.power != Power::Normal {
            self.render_power();
        }
    }

    fn render_power(&mut self) {
        self.targets.clear();
        let (x, y, w, h) = (282, 274, 460, 220);
        self.cv.rrect(x - 2, y - 2, w + 4, h + 4, 22.0, DIM);
        self.cv.rrect(x, y, w, h, 20.0, PANEL);
        let (title, message) = match self.power {
            Power::Confirm => ("iPad ausschalten?", "Das iPad wird vollständig ausgeschaltet."),
            Power::Pending => ("iPad wird ausgeschaltet …", "Bitte warten."),
            Power::Failed => ("Ausschalten fehlgeschlagen", "Bitte erneut versuchen."),
            Power::Normal => return,
        };
        self.text_c(W / 2, y + 56, title, Wt::Bold, 29.0, TEXT);
        self.text_c(W / 2, y + 95, message, Wt::Regular, 19.0, MUTED);
        if self.power != Power::Pending {
            self.pill(x + 24, y + 138, 52, "Abbrechen", 20.0, TEXT, KEY, Some(Target::CancelPower));
            self.pill(x + 244, y + 138, 52, "Ausschalten", 20.0, INK, ACCENT, Some(Target::ConfirmPower));
        }
    }

    fn render_header(&mut self) {
        self.cv.rect(0, 0, W, HEADER, BG);
        self.cv.rect(0, HEADER - 1, W, 1, LINE);
        let (fx, fy, fw, fh) = (16, 14, if self.typing { LIST_W - 32 } else { LEFT_W - 32 }, 48);
        let field_bg = if self.typing { Rgb::hex(0x222b37) } else { Rgb::hex(0x1c232d) };
        if self.typing {
            self.cv.rrect(fx - 2, fy - 2, fw + 4, fh + 4, 26.0, ACCENT);
        }
        self.cv.rrect(fx, fy, fw, fh, 24.0, field_bg);
        self.target(fx, fy, fw, fh, Target::Field);
        // magnifier
        let (mx, my) = (fx + 26, fy + 22);
        self.cv.circle(mx as f32, my as f32, 9.0, MUTED);
        self.cv.circle(mx as f32, my as f32, 6.5, field_bg);
        self.cv.line(mx as f32 + 6.0, my as f32 + 6.0, mx as f32 + 12.0, my as f32 + 12.0, 3.2, MUTED);
        let tx = fx + 48;
        let max_w = fw - 48 - 48;
        if self.query.is_empty() {
            let hint = if self.typing { "Bauteil, Deutsch oder Englisch …" } else { "Bauteil suchen …" };
            let w = self.text(tx, fy + 32, hint, Wt::Regular, 21.0, DIM);
            if self.typing {
                self.cv.rect(tx - 2, fy + 12, 2, 26, ACCENT);
                let _ = w;
            }
        } else {
            // show the end of a long query
            let mut shown: String = self.query.clone();
            while self.fonts.width(&shown, Wt::SemiBold, 22.0) > max_w as f32 {
                shown.remove(0);
            }
            let w = self.text(tx, fy + 32, &shown, Wt::SemiBold, 22.0, TEXT);
            if self.typing {
                self.cv.rect(tx + w + 2, fy + 12, 2, 26, ACCENT);
            }
            // clear button
            let (cx, cy) = (fx + fw - 26, fy + fh / 2);
            self.cv.circle(cx as f32, cy as f32, 13.0, if self.pressed == Some(Target::Clear) { KEY_DOWN } else { KEY_FN });
            let d = 5.0;
            let (cxf, cyf) = (cx as f32, cy as f32);
            self.cv.line(cxf - d, cyf - d, cxf + d, cyf + d, 2.4, TEXT);
            self.cv.line(cxf - d, cyf + d, cxf + d, cyf - d, 2.4, TEXT);
            self.target(fx + fw - 52, fy, 52, fh, Target::Clear);
        }
        let rx = W - 18;
        let (status, color) = match self.battery.status {
            ChargeStatus::Charging => ("Lädt", Rgb::hex(0x93c46a)),
            ChargeStatus::Discharging => ("Akkubetrieb", TEXT),
            ChargeStatus::Full => ("Voll", Rgb::hex(0x93c46a)),
            ChargeStatus::NotCharging => ("Lädt nicht", TEXT),
            ChargeStatus::Unknown => ("Status unbekannt", MUTED),
        };
        let level = self.battery.percent.map_or_else(|| "—".into(), |n| format!("{n} %"));
        let color = match self.battery.percent {
            Some(0..=15) if self.battery.status != ChargeStatus::Charging => Rgb::hex(0xe48585),
            _ => color,
        };
        let width = self.text_r(rx, 34, &level, Wt::Bold, 21.0, color);
        let bx = rx - width - 41;
        self.cv.rrect(bx, 17, 29, 17, 3.0, color);
        self.cv.rrect(bx + 2, 19, 25, 13, 1.0, BG);
        self.cv.rect(bx + 30, 22, 3, 7, color);
        if let Some(n) = self.battery.percent {
            self.cv.rect(bx + 4, 21, (21 * i32::from(n) + 99) / 100, 9, color);
        }
        self.text_r(rx, 57, status, Wt::Regular, 15.0, MUTED);
        self.cv.rect(W - 168, 15, 1, 46, LINE);

        // Title or hit count beside the battery status.
        let rx = W - 186;
        if self.typing && !self.query.is_empty() {
            let n = self.results.len();
            let s = match n {
                0 => "keine Treffer".to_string(),
                1 => "1 Treffer".to_string(),
                n => format!("{n} Treffer"),
            };
            self.text_r(rx, 46, &s, Wt::SemiBold, 20.0, if n == 0 { DIM } else { ACCENT });
        } else {
            self.text_r(rx, 38, "Bodo Replacement", Wt::Bold, 27.0, TEXT);
            let s = format!("{} Fächer · {} Schränke", self.board.drawers.len(), self.board.n_cabinets());
            self.text_r(rx, 60, &s, Wt::Regular, 15.0, MUTED);
        }
    }

    fn render_home(&mut self) {
        let x = 32;
        let mut y = HEADER + 78;
        self.text(x, y, "Bodo", Wt::Bold, 58.0, TEXT);
        y += 62;
        let w = self.text(x, y, "Replacement", Wt::Bold, 58.0, ACCENT);
        self.cv.rrect(x, y + 14, w, 5, 2.5, ACCENT_SOFT);
        y += 62;
        self.text(x, y, "Wo finde ich …?", Wt::SemiBold, 24.0, TEXT);
        y += 34;
        let help = "Suche oben nach einem Bauteil – oder tippe rechts auf ein Fach, um zu sehen, was drin ist.";
        let lines = self.fonts.wrap(help, Wt::Regular, 19.0, (LEFT_W - 2 * x) as f32);
        for l in lines {
            self.text(x, y, &l, Wt::Regular, 19.0, MUTED);
            y += 28;
        }
        y += 34;
        self.text(x, y, "OFT GESUCHT", Wt::SemiBold, 14.0, DIM);
        y += 16;
        let (mut cx, mut cy) = (x, y);
        for i in 0..self.suggestions.len() {
            let s = self.suggestions[i].0;
            let w = self.fonts.width(s, Wt::SemiBold, 18.0) as i32 + 44;
            if cx + w > LEFT_W - x {
                cx = x;
                cy += 56;
            }
            self.pill(cx, cy, 44, s, 18.0, TEXT, KEY, Some(Target::Chip(i)));
            cx += w + 10;
        }
        // legend at the bottom
        let ly = H - 64;
        self.text(x, ly, "FARBEN = ETIKETTEN AM FACH", Wt::SemiBold, 13.0, DIM);
        let mut lx = x;
        for (s, name) in [(Sticker::White, "weiß"), (Sticker::Yellow, "gelb"), (Sticker::Blue, "blau"), (Sticker::Green, "grün"), (Sticker::None, "ohne")] {
            self.cv.rrect(lx, ly + 14, 16, 16, 4.0, front(s));
            lx += 22;
            lx += self.text(lx, ly + 27, name, Wt::Regular, 15.0, MUTED) + 16;
        }
    }

    fn render_detail(&mut self, d: usize) {
        let x = 28;
        let tw = LEFT_W - 2 * x;
        let mut y = HEADER + 16;
        let (unit, place, label, en, syn, sticker) = {
            let dr = &self.board.drawers[d];
            (dr.unit, self.board.place(dr), dr.label.clone(), dr.en.clone(), dr.syn.clone(), dr.color)
        };
        // hit stepper on top, when the search found several drawers
        let n = self.results.len();
        if let Some(p) = self.results.iter().position(|&r| r == d).filter(|_| n > 1) {
            let bw = 50;
            for (bx, t, prev) in [(x, Target::Prev, true), (x + bw + 8, Target::Next, false)] {
                let c = if self.pressed == Some(t) { KEY_DOWN } else { KEY };
                self.cv.rrect(bx, y, bw, 42, 12.0, c);
                let (cx, cy) = ((bx + bw / 2) as f32, (y + 21) as f32);
                let s = if prev { 1.0 } else { -1.0 };
                self.cv.line(cx + 4.0 * s, cy - 8.0, cx - 4.0 * s, cy, 3.0, TEXT);
                self.cv.line(cx - 4.0 * s, cy, cx + 4.0 * s, cy + 8.0, 3.0, TEXT);
                self.target(bx, y - 8, bw, 58, t);
            }
            let s = format!("Treffer {} von {n}", p + 1);
            self.text(x + 2 * bw + 22, y + 28, &s, Wt::SemiBold, 18.0, TEXT);
            let lw = self.fonts.width("Alle Treffer", Wt::SemiBold, 16.0) as i32 + 40;
            self.pill(LEFT_W - x - lw, y + 1, 40, "Alle Treffer", 16.0, TEXT, KEY, Some(Target::List));
            y += 52;
        }
        // location line with the sticker colour
        y += 26;
        self.cv.rrect(x, y - 15, 18, 18, 4.0, front(sticker));
        self.text(x + 28, y, &place.to_uppercase(), Wt::Bold, 17.0, ACCENT);
        y += 8;
        if label.trim().is_empty() {
            y += 36;
            self.text(x, y, "Fach ohne Beschriftung", Wt::Bold, 30.0, MUTED);
            y += 6;
        } else {
            let (px, lines) = self.fonts.fit(&label, Wt::Bold, 34.0, 22.0, tw as f32, 2);
            for l in lines {
                y += (px * 1.2) as i32;
                self.text(x, y, &l, Wt::Bold, px, TEXT);
            }
        }
        if !en.is_empty() && en != label {
            for l in self.fonts.wrap(&en, Wt::Regular, 19.0, tw as f32).into_iter().take(2) {
                y += 27;
                self.text(x, y, &l, Wt::Regular, 19.0, MUTED);
            }
        }
        if !syn.is_empty() {
            let s = format!("auch: {}", syn.join(", "));
            let (px, lines) = self.fonts.fit(&s, Wt::Regular, 15.0, 15.0, tw as f32, 2);
            y += 2;
            for l in lines {
                y += 21;
                self.text(x, y, &l, Wt::Regular, px, DIM);
            }
        }
        // the cabinet, close up, in all the room that is left
        let top = y + 36;
        let zh = (H - 16 - top).clamp(280, 480);
        self.cabinet_zoom(unit, d, x - 12, H - 16 - zh, LEFT_W - 2 * x + 24, zh);
    }

    fn render_list(&mut self) {
        let (top, bottom) = (HEADER, KB_Y);
        self.target(0, top, LIST_W, bottom - top, Target::ListArea);
        if self.query.is_empty() {
            let mut y = top + 64;
            self.text(32, y, "Was suchst du?", Wt::Bold, 30.0, TEXT);
            y += 36;
            for l in ["Deutsch oder Englisch, auch Werte wie 4k7,", "4,7 kΩ oder 100 nF. Tippe Fertig, um alle", "Treffer an der Wand zu sehen."] {
                self.text(32, y, l, Wt::Regular, 18.0, MUTED);
                y += 27;
            }
            return;
        }
        if self.results.is_empty() {
            let s = format!("Nichts gefunden für „{}“", self.query.trim());
            let s = self.fonts.ellipsize(&s, Wt::SemiBold, 22.0, (LIST_W - 64) as f32);
            self.text(32, top + 70, &s, Wt::SemiBold, 22.0, TEXT);
            self.text(32, top + 104, "Versuch ein anderes Wort, z. B. auf Englisch.", Wt::Regular, 18.0, MUTED);
            return;
        }
        let first = (self.scroll / ROW_H).max(0) as usize;
        for i in first..self.results.len() {
            let y = top + i as i32 * ROW_H - self.scroll;
            if y >= bottom {
                break;
            }
            let d = self.results[i];
            let (label, en, color, place) = {
                let dr = &self.board.drawers[d];
                let u = &self.board.units[dr.unit];
                (dr.label.clone(), dr.en.clone(), dr.color, format!("{} · {}/{}", u.id, dr.row, dr.col))
            };
            if self.pressed == Some(Target::Result(i)) || self.sel == Some(d) {
                self.cv.rect(0, y, LIST_W, ROW_H, Rgb::hex(0x1d2530));
            }
            self.cv.rrect(24, y + 18, 14, 14, 4.0, front(color));
            let pw = self.fonts.width(&place, Wt::SemiBold, 16.0) as i32 + 28;
            let lw = (LIST_W - 56 - pw - 36) as f32;
            let l = self.fonts.ellipsize(&label, Wt::SemiBold, 20.0, lw);
            self.text(52, y + 31, &l, Wt::SemiBold, 20.0, TEXT);
            if !en.is_empty() && en != label {
                let e = self.fonts.ellipsize(&en, Wt::Regular, 15.0, lw);
                self.text(52, y + 52, &e, Wt::Regular, 15.0, MUTED);
            }
            self.pill(LIST_W - 24 - pw, y + 16, 32, &place, 16.0, ACCENT, Rgb::hex(0x2a2119), None);
            self.cv.rect(52, y + ROW_H - 1, LIST_W - 52, 1, LINE);
            let (ty, th) = (y.max(top), (y + ROW_H).min(bottom) - y.max(top));
            self.target(0, ty, LIST_W, th, Target::Result(i));
        }
        // scroll indicator
        let ms = self.max_scroll();
        if ms > 0 {
            let vh = bottom - top;
            let bar = (vh * vh / (vh + ms)).max(30);
            let by = top + (vh - bar) * self.scroll / ms;
            self.cv.rrect(LIST_W - 6, by + 4, 4, bar - 8, 2.0, DIM);
        }
    }

    fn render_keyboard(&mut self) {
        self.cv.rect(0, KB_Y, W, H - KB_Y, Rgb::hex(0x0a0e13));
        self.cv.rect(0, KB_Y, W, 1, LINE);
        let (m, gap) = (8, 7);
        for (r, row) in KB_ROWS.iter().enumerate() {
            let units: f32 = row.iter().map(|k| k.1).sum();
            let unit_w = (W - 2 * m - gap * (row.len() as i32 - 1)) as f32 / units;
            let y = KB_Y + 8 + r as i32 * KB_ROW;
            let mut x = m as f32;
            for (k, &(key, u)) in row.iter().enumerate() {
                let w = (unit_w * u).round() as i32;
                let t = Target::Key(r, k);
                let special = matches!(key, "⌫" | "Leeren" | "Fertig");
                let mut bg = if special { KEY_FN } else { KEY };
                if key == "Fertig" {
                    bg = ACCENT;
                }
                if self.pressed == Some(t) {
                    bg = if key == "Fertig" { ACCENT.mix(TEXT, 0.3) } else { KEY_DOWN };
                }
                let xi = x.round() as i32;
                let kh = KB_ROW - gap;
                self.cv.rrect(xi, y, w, kh, 10.0, bg);
                let (cx, by) = (xi + w / 2, y + kh / 2);
                match key {
                    "⌫" => {
                        // backspace glyph: arrow-shaped outline with an x
                        let (cxf, cyf) = (cx as f32, by as f32);
                        self.cv.line(cxf - 16.0, cyf, cxf - 8.0, cyf - 9.0, 2.6, TEXT);
                        self.cv.line(cxf - 16.0, cyf, cxf - 8.0, cyf + 9.0, 2.6, TEXT);
                        self.cv.line(cxf - 8.0, cyf - 9.0, cxf + 15.0, cyf - 9.0, 2.6, TEXT);
                        self.cv.line(cxf - 8.0, cyf + 9.0, cxf + 15.0, cyf + 9.0, 2.6, TEXT);
                        self.cv.line(cxf + 15.0, cyf - 9.0, cxf + 15.0, cyf + 9.0, 2.6, TEXT);
                        self.cv.line(cxf - 3.0, cyf - 4.0, cxf + 6.0, cyf + 4.0, 2.4, TEXT);
                        self.cv.line(cxf - 3.0, cyf + 4.0, cxf + 6.0, cyf - 4.0, 2.4, TEXT);
                    }
                    " " => self.text_c(cx, by + 7, "Leerzeichen", Wt::Regular, 17.0, MUTED),
                    "Leeren" | "Fertig" => {
                        let c = if key == "Fertig" { INK } else { TEXT };
                        self.text_c(cx, by + 7, key, Wt::SemiBold, 20.0, c);
                    }
                    _ => self.text_c(cx, by + 9, key, Wt::Regular, 26.0, TEXT),
                }
                // generous hit areas: the gaps belong to a key too
                self.target(xi - gap / 2, y - gap / 2, w + gap, KB_ROW, t);
                x += (w + gap) as f32;
            }
        }
    }

    /// Where the wall photo goes in (x, y, w, h): (x, y, w, h, scale).
    fn photo_frame(&self, x: i32, y: i32, w: i32, h: i32, mini: bool) -> Option<(i32, i32, i32, i32, f32)> {
        let p = self.photo.as_ref()?;
        let col_hdr = if mini { 0 } else { 26 };
        let s = (w as f32 / p.w as f32).min((h - col_hdr) as f32 / p.h as f32);
        let (pw, ph) = ((p.w as f32 * s).round() as i32, (p.h as f32 * s).round() as i32);
        Some((x + (w - pw) / 2, y + col_hdr, pw, ph, s))
    }

    /// Unit rectangles of the wall laid out in (x, y, w, h); returns for each
    /// unit (x, y, w, h, row height) and the column header height used. With
    /// the photo, cabinets sit where they are on it and other units get no room.
    fn wall_layout(&self, x: i32, y: i32, w: i32, h: i32, mini: bool) -> (Vec<(i32, i32, i32, i32, f32)>, i32) {
        if let Some((px, py, _, _, s)) = self.photo_frame(x, y, w, h, mini) {
            let out = self.board.units.iter().map(|u| match u.at {
                Some([ux, uy, uw, uh]) if u.cabinet => {
                    let (x0, y0) = ((px as f32 + ux * s).round() as i32, (py as f32 + uy * s).round() as i32);
                    let (x1, y1) = ((px as f32 + (ux + uw) * s).round() as i32, (py as f32 + (uy + uh) * s).round() as i32);
                    (x0, y0, x1 - x0, y1 - y0, (y1 - y0) as f32 / u.rows as f32)
                }
                _ => (0, 0, 0, 0, 0.0),
            });
            return (out.collect(), py - y);
        }
        let n = self.board.columns.len().max(1) as i32;
        let gap = if mini { 10 } else { 16 };
        let colw = (w - gap * (n - 1)) / n;
        let col_hdr = if mini { 0 } else { 26 };
        let unit_hdr = if mini { 0 } else { 17 };
        let unit_gap = if mini { 5 } else { 9 };
        const OTHER: f32 = 1.4; // height of a non-cabinet unit, in drawer rows
        let mut rh = f32::MAX;
        for c in 0..self.board.columns.len() {
            let us: Vec<_> = self.board.units.iter().filter(|u| u.column == c).collect();
            let rows: f32 = us.iter().map(|u| if u.cabinet { u.rows as f32 } else { OTHER }).sum();
            let fixed = col_hdr + us.len() as i32 * unit_hdr + (us.len() as i32 - 1).max(0) * unit_gap;
            if rows > 0.0 {
                rh = rh.min((h - fixed) as f32 / rows);
            }
        }
        let rh = rh.min(if mini { 14.0 } else { 26.0 });
        let mut out = vec![(0, 0, 0, 0, rh); self.board.units.len()];
        let mut ys = vec![y + col_hdr; self.board.columns.len()];
        for (i, u) in self.board.units.iter().enumerate() {
            let cx = x + u.column as i32 * (colw + gap);
            let uh = (if u.cabinet { u.rows as f32 } else { OTHER } * rh).round() as i32;
            let uy = ys[u.column] + unit_hdr;
            out[i] = (cx, uy, colw, uh, rh);
            ys[u.column] = uy + uh + unit_gap;
        }
        (out, col_hdr)
    }

    /// The whole wall, hits lit; tapping a drawer selects it.
    fn wall(&mut self, x: i32, y: i32, w: i32, h: i32, mini: bool) {
        let (units, col_hdr) = self.wall_layout(x, y, w, h, mini);
        let searching = !self.query.trim().is_empty();
        let sel_unit = self.sel.map(|d| self.board.drawers[d].unit);
        let frame = self.photo_frame(x, y, w, h, mini);
        let photo = frame.is_some();
        if let Some((px, py, pw, ph, _)) = frame {
            if !self.scaled.iter().any(|p| p.w == pw && p.h == ph) {
                let p = self.photo.as_ref().unwrap().scaled(pw, ph);
                self.scaled.truncate(1); // the mini and the big wall
                self.scaled.push(p);
            }
            // dimmed so that lit drawers (shown undimmed) stand out
            let dim = if searching { 0.62 } else if self.sel.is_some() { 0.42 } else { 0.12 };
            let img = self.scaled.iter().find(|p| p.w == pw && p.h == ph).unwrap();
            self.cv.pixmap(img, px, py, 0, 0, pw, ph, BG, dim);
        }
        if col_hdr > 0 {
            for c in 0..self.board.columns.len() {
                let Some(u) = (0..units.len()).find(|&i| self.board.units[i].column == c && units[i].2 > 0) else { continue };
                let (ux, _, uw, _, _) = units[u];
                let name = self.board.columns[c].clone();
                self.text_c(ux + uw / 2, y + 18, &name, Wt::Bold, 18.0, MUTED);
            }
        }
        for (ui, &(ux, uy, uw, uh, rh)) in units.iter().enumerate() {
            let u = &self.board.units[ui];
            let (id, cabinet, rows, cols, note) = (u.id.clone(), u.cabinet, u.rows, u.cols, u.note.clone());
            let here = sel_unit == Some(ui);
            if photo {
                if cabinet {
                    self.wall_photo_unit(ui, (ux, uy, uw, uh), frame.unwrap(), here, mini, searching);
                }
                continue;
            }
            if !mini {
                self.text(ux + 2, uy - 4, &id, Wt::SemiBold, 13.0, if here { ACCENT } else { DIM });
            }
            if !cabinet {
                self.cv.rrect(ux, uy, uw, uh, 6.0, Rgb::hex(0x161c24));
                if !mini && uh >= 18 {
                    let s = self.fonts.ellipsize(&note.trim_end_matches('.'), Wt::Regular, 12.0, (uw - 16) as f32);
                    self.text(ux + 8, uy + uh / 2 + 4, &s, Wt::Regular, 12.0, DIM);
                }
                continue;
            }
            let pad = if mini { 2 } else { 3 };
            if here && !mini {
                self.cv.rrect(ux - 4, uy - 4, uw + 8, uh + 8, 9.0, ACCENT_SOFT);
            }
            self.cv.rrect(ux, uy, uw, uh, if mini { 3.0 } else { 6.0 }, CAB);
            let cw = (uw - 2 * pad) as f32 / cols as f32;
            let rhi = (uh - 2 * pad) as f32 / rows as f32;
            let _ = rh;
            let cell = |r: i32, c: i32, rs: i32, cs: i32| {
                let x0 = ux + pad + (cw * (c - 1) as f32).round() as i32;
                let y0 = uy + pad + (rhi * (r - 1) as f32).round() as i32;
                let x1 = ux + pad + (cw * (c - 1 + cs) as f32).round() as i32;
                let y1 = uy + pad + (rhi * (r - 1 + rs) as f32).round() as i32;
                (x0 + 1, y0 + 1, x1 - x0 - 2, y1 - y0 - 2)
            };
            let mut covered = vec![false; (rows * cols) as usize];
            let mut lit: Vec<(i32, i32, i32, i32, bool)> = Vec::new();
            for di in 0..self.board.drawers.len() {
                let dr = &self.board.drawers[di];
                if dr.unit != ui {
                    continue;
                }
                for r in dr.row..dr.row + dr.rs {
                    for c in dr.col..dr.col + dr.cs {
                        covered[((r - 1) * cols + c - 1) as usize] = true;
                    }
                }
                let (cx, cy, cww, chh) = cell(dr.row, dr.col, dr.rs, dr.cs);
                let empty = dr.label.trim().is_empty();
                let hit = searching && self.results.contains(&di);
                let mut c = if empty { EMPTY } else { front(dr.color) };
                if searching && !hit {
                    c = c.mix(Rgb::hex(0x7d8594), 0.6).mix(BG, 0.7);
                } else if !searching && self.sel.is_some() && !here {
                    c = c.mix(BG, 0.35);
                }
                let r = if mini { 1.5 } else { 2.5 };
                self.cv.rrect(cx, cy, cww, chh, r, c);
                if hit || self.sel == Some(di) {
                    lit.push((cx, cy, cww, chh, self.sel == Some(di)));
                }
                self.targets.push((Rect { x: cx - 1, y: cy - 1, w: cww + 2, h: chh + 2 }, Target::Drawer(di)));
            }
            for r in 1..=rows {
                for c in 1..=cols {
                    if !covered[((r - 1) * cols + c - 1) as usize] {
                        let (cx, cy, cww, chh) = cell(r, c, 1, 1);
                        self.cv.rrect(cx, cy, cww, chh, 2.0, MISSING);
                    }
                }
            }
            // lit drawers on top, the selected one with a halo
            for (cx, cy, cww, chh, is_sel) in lit {
                if is_sel {
                    let g = if mini { 3 } else { 5 };
                    self.cv.rrect(cx - g, cy - g, cww + 2 * g, chh + 2 * g, 5.0, TEXT);
                    self.cv.rrect(cx - 1, cy - 1, cww + 2, chh + 2, 3.0, ACCENT);
                } else {
                    self.cv.rrect(cx, cy, cww, chh, 2.5, ACCENT);
                }
            }
        }
    }

    /// A cabinet on the wall photo: only lit drawers are drawn, undimmed and framed.
    fn wall_photo_unit(&mut self, ui: usize, (ux, uy, uw, uh): (i32, i32, i32, i32), frame: (i32, i32, i32, i32, f32), here: bool, mini: bool, searching: bool) {
        let (px, py, pw, ph, _) = frame;
        let (rows, cols) = (self.board.units[ui].rows, self.board.units[ui].cols);
        let (cw, rh) = (uw as f32 / cols as f32, uh as f32 / rows as f32);
        if here && !mini {
            self.cv.outline(ux - 4, uy - 4, uw + 8, uh + 8, 2, ACCENT);
        }
        let mut lit = Vec::new();
        for di in 0..self.board.drawers.len() {
            let dr = &self.board.drawers[di];
            if dr.unit != ui {
                continue;
            }
            let x0 = ux + (cw * (dr.col - 1) as f32).round() as i32;
            let y0 = uy + (rh * (dr.row - 1) as f32).round() as i32;
            let x1 = ux + (cw * (dr.col - 1 + dr.cs) as f32).round() as i32;
            let y1 = uy + (rh * (dr.row - 1 + dr.rs) as f32).round() as i32;
            let (cx, cy, cww, chh) = (x0, y0, x1 - x0, y1 - y0);
            let is_sel = self.sel == Some(di);
            if is_sel || (searching && self.results.contains(&di)) {
                lit.push((cx, cy, cww, chh, is_sel));
            }
            self.targets.push((Rect { x: cx, y: cy, w: cww, h: chh }, Target::Drawer(di)));
        }
        let img = self.scaled.iter().find(|p| p.w == pw && p.h == ph).unwrap();
        for &(cx, cy, cww, chh, _) in &lit {
            self.cv.pixmap(img, cx, cy, cx - px, cy - py, cww, chh, BG, 0.0);
        }
        for (cx, cy, cww, chh, is_sel) in lit {
            if is_sel {
                let g = if mini { 3 } else { 4 };
                self.cv.outline(cx - g, cy - g, cww + 2 * g, chh + 2 * g, g, TEXT);
                self.cv.outline(cx, cy, cww, chh, 2, ACCENT);
            } else {
                self.cv.outline(cx, cy, cww, chh, if mini { 2 } else { 3 }, ACCENT);
            }
        }
        if !mini {
            let id = self.board.units[ui].id.clone();
            let (fg, bg) = if here { (INK, ACCENT) } else { (TEXT, BG) };
            self.pill(ux + 3, uy + 3, 18, &id, 12.0, fg, bg, None);
        }
    }

    /// One cabinet big enough to read its labels, the drawer `d` marked.
    fn cabinet_zoom(&mut self, ui: usize, d: usize, x: i32, y: i32, w: i32, h: i32) {
        let (rows, cols) = (self.board.units[ui].rows, self.board.units[ui].cols);
        let pad = 6;
        let rh = ((h - 2 * pad) / rows).min(64);
        let uh = rh * rows + 2 * pad;
        let y = y + h - uh; // sit at the bottom of the area
        self.cv.rrect(x, y, w, uh, 10.0, CAB);
        let cw = (w - 2 * pad) as f32 / cols as f32;
        let cell = |r: i32, c: i32, rs: i32, cs: i32| {
            let x0 = x + pad + (cw * (c - 1) as f32).round() as i32;
            let x1 = x + pad + (cw * (c - 1 + cs) as f32).round() as i32;
            let y0 = y + pad + rh * (r - 1);
            (x0 + 2, y0 + 2, x1 - x0 - 4, rh * rs - 4)
        };
        let searching = !self.query.trim().is_empty();
        let mut covered = vec![false; (rows * cols) as usize];
        let mut sel_rect = None;
        let mut labels = Vec::new();
        for di in 0..self.board.drawers.len() {
            if self.board.drawers[di].unit != ui {
                continue;
            }
            let (row, col, rs, cs, color, label) = {
                let dr = &self.board.drawers[di];
                (dr.row, dr.col, dr.rs, dr.cs, dr.color, dr.label.clone())
            };
            for r in row..row + rs {
                for c in col..col + cs {
                    covered[((r - 1) * cols + c - 1) as usize] = true;
                }
            }
            let (cx, cy, cww, chh) = cell(row, col, rs, cs);
            let empty = label.trim().is_empty();
            let is_sel = di == d;
            let hit = searching && self.results.contains(&di);
            let bg = if is_sel { ACCENT } else if empty { EMPTY } else { front(color) };
            self.cv.rrect(cx, cy, cww, chh, 5.0, bg);
            if hit && !is_sel {
                self.cv.rframe(cx, cy, cww, chh, 5.0, 3, ACCENT, bg);
            }
            if is_sel {
                sel_rect = Some((cx, cy, cww, chh));
            }
            if !empty {
                let fg = if bg.luma() > 140.0 { INK } else { TEXT };
                labels.push((cx, cy, cww, chh, label, fg, is_sel));
            }
            self.target(cx, cy, cww, chh, Target::Drawer(di));
        }
        for r in 1..=rows {
            for c in 1..=cols {
                if !covered[((r - 1) * cols + c - 1) as usize] {
                    let (cx, cy, cww, chh) = cell(r, c, 1, 1);
                    self.cv.rrect(cx, cy, cww, chh, 5.0, MISSING);
                }
            }
        }
        // one text size for the whole cabinet: the largest at which every
        // label fits its drawer (ellipsized below the floor)
        let lines_for = |chh: i32, px: f32| (((chh - 6) as f32 / (px * 1.18)) as usize).clamp(1, 4);
        let mut px = 16.0f32;
        while px > 11.5 {
            let ok = labels.iter().all(|(_, _, cww, chh, l, _, _)| {
                self.fonts.wrap(l, Wt::SemiBold, px, (*cww - 10) as f32).len() <= lines_for(*chh, px)
            });
            if ok {
                break;
            }
            px -= 0.5;
        }
        for (cx, cy, cww, chh, label, fg, is_sel) in labels {
            let wt = if is_sel { Wt::Bold } else { Wt::SemiBold };
            let (px, lines) = self.fonts.fit(&label, wt, px, px, (cww - 10) as f32, lines_for(chh, px));
            let lh = (px * 1.18).round() as i32;
            let mut by = cy + (chh - lh * lines.len() as i32) / 2 + (px * 0.92) as i32;
            for l in lines {
                self.text_c(cx + cww / 2, by, &l, wt, px, fg);
                by += lh;
            }
        }
        if let Some((cx, cy, cww, chh)) = sel_rect {
            // halo around the drawer so it reads at a glance
            for (g, a) in [(7, 60u32), (5, 120), (3, 255)] {
                for (xx, yy, ww, hh) in [(cx - g, cy - g, cww + 2 * g, g), (cx - g, cy + chh, cww + 2 * g, g), (cx - g, cy, g, chh), (cx + cww, cy, g, chh)] {
                    for py in yy.max(0)..(yy + hh).min(H) {
                        for px in xx.max(0)..(xx + ww).min(W) {
                            self.cv.put(px, py, TEXT, a);
                        }
                    }
                }
            }
        }
        let id = self.board.units[ui].id.clone();
        self.text(x + 4, y - 8, &format!("Schrank {id}"), Wt::SemiBold, 14.0, DIM);
    }
}

/// Renders sample screens to $PREVIEW_DIR/*.ppm on the host:
/// `PREVIEW_DIR=/tmp/x cargo test --target x86_64-unknown-linux-gnu -- --ignored previews`
#[cfg(test)]
mod preview {
    use super::*;

    fn dump(app: &mut App, name: &str) {
        app.render();
        let dir = std::env::var("PREVIEW_DIR").unwrap();
        let mut out = format!("P6\n{W} {H}\n255\n").into_bytes();
        out.extend(app.cv.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
        std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
    }

    fn tap(app: &mut App, t: Target) {
        app.act(t);
    }

    #[test]
    #[ignore]
    fn previews() {
        let board = Board::parse(include_str!(concat!(env!("OUT_DIR"), "/board.tsv")));
        let mut app = App::new(board, Fonts::load());
        let t0 = std::time::Instant::now();
        dump(&mut app, "1-home");
        eprintln!("first render {:?}", t0.elapsed());
        tap(&mut app, Target::Field);
        dump(&mut app, "2-typing-empty");
        for (k, q) in ["s", "st", "ste", "stec", "steck"].iter().enumerate() {
            app.query = q.to_string();
            app.results = app.board.search(q);
            let _ = k;
        }
        app.pressed = Some(Target::Key(1, 4));
        let t0 = std::time::Instant::now();
        dump(&mut app, "3-typing-steck");
        eprintln!("typing render {:?}", t0.elapsed());
        app.pressed = None;
        tap(&mut app, Target::Key(4, 4));
        dump(&mut app, "4-detail");
        tap(&mut app, Target::Next);
        tap(&mut app, Target::Next);
        dump(&mut app, "5-detail-3rd");
        app.reset();
        app.query = "4k7".into();
        app.results = app.board.search("4k7");
        app.sel = app.results.first().copied();
        dump(&mut app, "6-resistor");
        app.reset();
        app.query = "xyzzy".into();
        app.results = app.board.search("xyzzy");
        app.typing = true;
        dump(&mut app, "7-nothing");
        app.reset();
        tap(&mut app, Target::Drawer(5));
        dump(&mut app, "8-tapped-drawer");
    }
}
