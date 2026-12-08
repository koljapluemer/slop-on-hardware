//! Calendar: one big text on the left, the next ten days on the right.
//!
//! The text is one record, vault/calendar/appointments.json ({"text": ...}). A line that starts
//! with a date, `2026-12-08 big family lunch`, is an appointment; any other line is kept as
//! written. The right side lists today and the nine days after it, each day's appointments in
//! alphabetical order (so `09:00 dentist` comes before `14:00 call`); a day with none is left
//! out, except today and tomorrow. Dates are UTC days (the host only gives UTC).
//!
//! Typing edits the text; it is saved on Enter, Ctrl+S and when the view is left. Ctrl+N starts
//! a line with today's date. A Syncthing conflict copy is merged with Ctrl+D then Enter: its
//! lines that the text lacks are added at the end, and the copy goes away.

#![no_std]
extern crate alloc;

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use view_sdk::{self as sdk, json, key, Status};

const TYPE: &str = "calendar";
const ID: &str = "appointments";
const DAYS: i64 = 10;
const TOP: i32 = 30; // first baseline
const GAP: i32 = 28; // between the text and the calendar

struct Calendar {
    lines: Vec<Vec<u8>>, // UTF-8, typed a byte at a time
    row: usize,
    col: usize, // byte offset, on a char boundary
    top: usize, // first line shown
    dirty: bool,
    unreadable: bool, // appointments.json isn't JSON: never overwrite it
    conflicts: Vec<(String, String)>, // id, text
    confirm: bool,
    notice: Option<String>,
}

fn why(s: Status) -> String {
    match s {
        Status::Refused => "not saved: the schema refused it (is vault/calendar/schema.json there?)".into(),
        Status::Changed => "changed elsewhere meanwhile; look again".into(),
        _ => "could not save".into(),
    }
}

// ---- dates -------------------------------------------------------------------------

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// `2026-12-08 big family lunch` -> (day number, "big family lunch")
fn appointment(line: &str) -> Option<(i64, &str)> {
    let line = line.trim_start();
    let b = line.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    if b.len() > 10 && !b[10].is_ascii_whitespace() {
        return None;
    }
    let num = |r: core::ops::Range<usize>| -> Option<i64> {
        b[r.clone()].iter().all(u8::is_ascii_digit).then(|| line[r].parse().ok())?
    };
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || civil_from_days(days_from_civil(y, m, d)) != (y, m, d) {
        return None;
    }
    let what = line[10..].trim();
    (!what.is_empty()).then(|| (days_from_civil(y, m, d), what))
}

fn day_header(day: i64, today: i64) -> String {
    const WD: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
    const MON: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
    let (_, m, d) = civil_from_days(day);
    let date = format!("{} {} {}", WD[(day + 3).rem_euclid(7) as usize], d, MON[(m - 1) as usize]);
    match day - today {
        0 => format!("TODAY · {date}"),
        1 => format!("TOMORROW · {date}"),
        _ => date,
    }
}

// ---- the text -----------------------------------------------------------------------

fn is_cont(b: u8) -> bool {
    b & 0xC0 == 0x80
}

impl Calendar {
    fn text(&self) -> String {
        let mut out = Vec::new();
        for (k, l) in self.lines.iter().enumerate() {
            if k > 0 {
                out.push(b'\n');
            }
            out.extend_from_slice(l);
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn set_text(&mut self, t: &str) {
        self.lines = t.split('\n').map(|l| l.as_bytes().to_vec()).collect();
        self.row = self.row.min(self.lines.len() - 1);
        self.clamp_col();
    }

    fn clamp_col(&mut self) {
        let l = &self.lines[self.row];
        self.col = self.col.min(l.len());
        while self.col > 0 && self.col < l.len() && is_cont(l[self.col]) {
            self.col -= 1;
        }
    }

    fn reload(&mut self) {
        let list = sdk::list(TYPE).unwrap_or_default();
        self.conflicts.clear();
        self.unreadable = false;
        for r in list {
            let text = r.record["text"].as_str().map(str::to_owned);
            if r.conflict {
                self.conflicts.push((r.id, text.unwrap_or_default()));
            } else if r.id == ID {
                match text {
                    Some(t) if !self.dirty => self.set_text(&t),
                    Some(_) => {}
                    None => self.unreadable = true,
                }
            }
        }
    }

    fn save(&mut self) -> bool {
        if !self.dirty {
            return true;
        }
        if self.unreadable {
            self.notice = Some("not saved: calendar/appointments.json is unreadable; fix it on the PC".into());
            return false;
        }
        match sdk::write(TYPE, ID, &json!({"text": self.text()})) {
            Ok(_) => {
                self.dirty = false;
                self.notice = None;
                true
            }
            Err(s) => {
                self.notice = Some(why(s));
                false
            }
        }
    }

    /// add the conflict copy's lines the text lacks, then delete the copy
    fn merge(&mut self) {
        let Some((id, text)) = self.conflicts.first().cloned() else { return };
        for line in text.split('\n') {
            if !line.trim().is_empty() && !self.lines.iter().any(|l| l == line.as_bytes()) {
                if self.lines.last().is_some_and(|l| l.is_empty()) {
                    self.lines.pop();
                }
                self.lines.push(line.as_bytes().to_vec());
                self.dirty = true;
            }
        }
        if !self.dirty || self.save() {
            if let Err(s) = sdk::delete(TYPE, &id) {
                self.notice = Some(why(s));
            }
        }
        self.reload();
    }

    fn insert(&mut self, b: u8) {
        self.lines[self.row].insert(self.col, b);
        self.col += 1;
        self.dirty = true;
    }

    fn left(&mut self) {
        if self.col > 0 {
            self.col -= 1;
            while self.col > 0 && is_cont(self.lines[self.row][self.col]) {
                self.col -= 1;
            }
        } else if self.row > 0 {
            self.row -= 1;
            self.col = self.lines[self.row].len();
        }
    }

    fn right(&mut self) {
        let l = &self.lines[self.row];
        if self.col < l.len() {
            self.col += 1;
            while self.col < l.len() && is_cont(l[self.col]) {
                self.col += 1;
            }
        } else if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.col = 0;
        }
    }

    /// delete from the cursor to where `step` moved it
    fn cut(&mut self, step: fn(&mut Self)) {
        let (r0, c0) = (self.row, self.col);
        step(self);
        let (a, b) = if (self.row, self.col) < (r0, c0) { ((self.row, self.col), (r0, c0)) } else { ((r0, c0), (self.row, self.col)) };
        if a == b {
            return;
        }
        let tail = self.lines[b.0][b.1..].to_vec();
        self.lines.drain(a.0 + 1..=b.0);
        self.lines[a.0].truncate(a.1);
        self.lines[a.0].extend_from_slice(&tail);
        (self.row, self.col) = a;
        self.dirty = true;
    }

    fn word_back(&mut self) {
        let l = &self.lines[self.row];
        if self.col == 0 {
            return self.left();
        }
        while self.col > 0 && l[self.col - 1] == b' ' {
            self.col -= 1;
        }
        while self.col > 0 && l[self.col - 1] != b' ' {
            self.col -= 1;
        }
    }

    fn rows(&self) -> usize {
        ((sdk::column_height() - TOP) / sdk::line_height() + 1).max(1) as usize
    }

    fn draw_text(&mut self, w: i32) {
        let lh = sdk::line_height();
        let rows = self.rows();
        self.top = self.top.min(self.row).max((self.row + 1).saturating_sub(rows));
        let mut base = TOP;
        for (k, l) in self.lines.iter().enumerate().skip(self.top).take(rows) {
            if k == self.row {
                // scroll the line sideways so the cursor stays in sight
                let mut start = 0;
                while start < self.col && sdk::width(&String::from_utf8_lossy(&l[start..self.col])) > w - 4 {
                    start += 1;
                    while start < self.col && is_cont(l[start]) {
                        start += 1;
                    }
                }
                sdk::text(0, base, &String::from_utf8_lossy(&l[start..]), w);
                let x = sdk::width(&String::from_utf8_lossy(&l[start..self.col]));
                sdk::rect(x, base - 24, 2, 30);
            } else {
                sdk::text(0, base, &String::from_utf8_lossy(l), w);
            }
            base += lh;
        }
        if self.lines.len() == 1 && self.lines[0].is_empty() {
            sdk::label(0, TOP + lh, "ONE PER LINE:", w);
            sdk::label(0, TOP + lh + 24, &format!("{} BIG FAMILY LUNCH", sdk::today()), w);
        }
    }

    fn draw_days(&self, x: i32, w: i32) {
        let lh = sdk::line_height();
        let h = sdk::column_height();
        let today = sdk::now().div_euclid(86400);
        let text = self.text();
        let mut by_day: Vec<Vec<&str>> = vec![Vec::new(); DAYS as usize];
        for line in text.split('\n') {
            if let Some((day, what)) = appointment(line) {
                if (today..today + DAYS).contains(&day) {
                    by_day[(day - today) as usize].push(what);
                }
            }
        }
        let mut base = TOP;
        for (k, events) in by_day.iter_mut().enumerate() {
            if events.is_empty() && k >= 2 {
                continue;
            }
            if base > h {
                break;
            }
            events.sort_by_key(|e| e.to_lowercase());
            sdk::label(x, base - 6, &day_header(today + k as i64, today), w);
            base += lh - 8;
            if events.is_empty() {
                sdk::label(x, base - 6, "NOTHING", w);
                base += lh - 12;
            }
            for e in events.iter() {
                if base > h {
                    break;
                }
                sdk::text(x, base, e, w);
                base += lh;
            }
            base += 14;
        }
    }
}

impl sdk::View for Calendar {
    fn new() -> Self {
        let mut c = Calendar {
            lines: vec![Vec::new()],
            row: 0,
            col: 0,
            top: 0,
            dirty: false,
            unreadable: false,
            conflicts: Vec::new(),
            confirm: false,
            notice: None,
        };
        c.reload();
        c
    }

    fn changed(&mut self) {
        self.reload();
    }

    fn flush(&mut self) -> bool {
        self.save()
    }

    fn render(&mut self, shortcuts: bool) {
        let w = sdk::column_width();
        let left = (w - GAP) * 11 / 20;
        let right = left + GAP;
        if let Some(n) = &self.notice {
            sdk::label(0, -20, &n.to_uppercase(), w);
        } else if self.confirm {
            sdk::label(0, -20, "ENTER MERGES THE CONFLICT COPY IN   ANY OTHER KEY KEEPS IT", w);
        } else if !self.conflicts.is_empty() {
            sdk::label(0, -20, "CONFLICT COPY · CTRL+D THEN ENTER MERGES ITS LINES IN", w);
        }
        self.draw_text(left);
        sdk::rect(left + GAP / 2, 0, 1, sdk::column_height());
        self.draw_days(right, w - right);
        if shortcuts {
            sdk::label(0, sdk::column_height() + 20, "CTRL+N NEW DATED LINE   CTRL+S SAVE   CTRL+D MERGE CONFLICT", w);
        }
    }

    fn key(&mut self, code: i32, byte: u8) {
        if self.confirm {
            self.confirm = false;
            if code == key::ENTER {
                self.merge();
            }
            return;
        }
        self.notice = None;
        match code {
            key::BYTE if byte >= 0x20 && byte != 0x7f => self.insert(byte),
            key::TAB => self.insert(b' '),
            key::ENTER => {
                let tail = self.lines[self.row].split_off(self.col);
                self.lines.insert(self.row + 1, tail);
                (self.row, self.col) = (self.row + 1, 0);
                self.dirty = true;
                self.save();
            }
            key::NEW => {
                let line = format!("{} ", sdk::today()).into_bytes();
                self.col = line.len();
                if self.lines[self.row].is_empty() {
                    self.lines[self.row] = line;
                } else {
                    self.row += 1;
                    self.lines.insert(self.row, line);
                }
                self.dirty = true;
            }
            key::BACKSPACE => self.cut(Self::left),
            key::DELETE => self.cut(Self::right),
            key::WORD_BACK => self.cut(Self::word_back),
            key::LEFT => self.left(),
            key::RIGHT => self.right(),
            key::UP | key::DOWN | key::PAGE_UP | key::PAGE_DOWN => {
                let n = if matches!(code, key::UP | key::DOWN) { 1 } else { self.rows() };
                self.row = if matches!(code, key::UP | key::PAGE_UP) {
                    self.row.saturating_sub(n)
                } else {
                    (self.row + n).min(self.lines.len() - 1)
                };
                self.clamp_col();
            }
            key::HOME => self.col = 0,
            key::END => self.col = self.lines[self.row].len(),
            key::SAVE => {
                if self.save() {
                    self.notice = Some("saved".to_string());
                }
            }
            key::CTRL_D if !self.conflicts.is_empty() => self.confirm = true,
            _ => {}
        }
    }
}

view_sdk::export_view!(Calendar);
