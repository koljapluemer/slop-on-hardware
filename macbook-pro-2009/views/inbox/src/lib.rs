//! Inbox: port plain text into notes, one inbox item at a time.
//!
//! The inbox is vault/inbox, one record per item, `{"content": "..."}` (anything imported from
//! elsewhere). The oldest item is shown on the left, read-only; on the right you write a note
//! from it. The note is a real note (vault/notes/UUID.json, a theadoc-core note) and is saved on every edit: there's
//! never anything unsaved, so every action below is safe at any moment.
//!
//!   Ctrl+N       another note from the same item (the one written so far stays)
//!   Ctrl+S       done: the item is ported, it leaves the inbox, the next one comes
//!   Ctrl+P       postpone: the item goes to the back of the queue (this session only)
//!   Ctrl+D Enter delete the item from the inbox (notes already made from it stay)
//!   PgUp/PgDn    scroll the item
//!
//! Clearing a note's text deletes that note again, so no empty notes are left behind.
//!
//! State: the queue is the inbox's ids (oldest first) with this session's postponed ids moved
//! to the back; only the item shown is read (inboxes hold thousands), kept by id across
//! re-lists. The draft is the text being written plus the id of the note it is saved as (None
//! until it has text). Needs host API 4 (notes as core-note JSON, ids, read).

#![no_std]
extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use view_sdk::{self as sdk, json, key, Status};

const INBOX: &str = "inbox";
const NOTES: &str = "notes";
const TOP: i32 = 24; // baseline of the pane headers
const GAP: i32 = 28; // between the panes

/// the item shown
struct Shown {
    id: String,
    content: Option<String>,      // None: the file isn't a readable inbox record
    rows: Vec<(usize, usize)>, // its visual rows, wrapped at `wrapped_at`
    wrapped_at: i32,
}

/// the note being written: text as lines of UTF-8 (typed a byte at a time), and the note it
/// is saved as
struct Draft {
    lines: Vec<Vec<u8>>,
    row: usize,
    col: usize, // byte offset, on a char boundary
    top: usize, // first visual row shown
    note: Option<String>,
    unsaved: bool, // the last save failed: try again on the next edit, and on flush
}

impl Draft {
    fn new() -> Draft {
        Draft { lines: vec![Vec::new()], row: 0, col: 0, top: 0, note: None, unsaved: false }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (k, l) in self.lines.iter().enumerate() {
            if k > 0 {
                out.push(b'\n');
            }
            out.extend_from_slice(l);
        }
        out
    }

    fn is_blank(&self) -> bool {
        self.lines.iter().all(|l| l.iter().all(u8::is_ascii_whitespace))
    }
}

enum Mode {
    Write,
    ConfirmDelete,
}

struct Inbox {
    queue: Vec<String>, // inbox ids: oldest first, postponed ones last
    postponed: Vec<String>,
    shown: Option<Shown>,
    made: Vec<String>, // ids of the notes made from the current item
    draft: Draft,
    src_top: usize, // first visual row of the item shown
    mode: Mode,
    notice: Option<String>,
}

fn why(s: Status) -> String {
    match s {
        Status::Refused => "not saved: the schema refused it".into(),
        Status::Changed => "changed elsewhere meanwhile; look again".into(),
        Status::BadName => "not allowed: a type or id the host refuses".into(),
        _ => "could not save".into(),
    }
}

fn is_cont(b: u8) -> bool {
    b & 0xC0 == 0x80
}

fn next_char(s: &[u8], i: usize) -> usize {
    let mut i = i + 1;
    while i < s.len() && is_cont(s[i]) {
        i += 1;
    }
    i
}

fn width(s: &[u8]) -> i32 {
    sdk::width(&String::from_utf8_lossy(s))
}

/// soft-wrap one line to `w`: byte ranges, breaking after spaces; measured a word at a time,
/// a character at a time only for a word wider than `w`
fn wrap(s: &[u8], w: i32) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    loop {
        let mut end = start;
        while end < s.len() {
            let mut j = end;
            while j < s.len() && s[j] != b' ' {
                j += 1;
            }
            while j < s.len() && s[j] == b' ' {
                j += 1;
            }
            if width(&s[start..j]) > w {
                break;
            }
            end = j;
        }
        if end == s.len() {
            out.push((start, end));
            return out;
        }
        if end == start {
            end = next_char(s, start);
            while end < s.len() {
                let n = next_char(s, end);
                if width(&s[start..n]) > w {
                    break;
                }
                end = n;
            }
        }
        out.push((start, end));
        start = end;
    }
}

impl Inbox {
    fn current(&self) -> Option<&str> {
        self.shown.as_ref().map(|s| s.id.as_str())
    }

    fn reload(&mut self) {
        let mut queue = sdk::ids(INBOX).unwrap_or_default();
        queue.reverse(); // listed newest first; port the oldest first
        self.postponed.retain(|id| queue.contains(id));
        if !self.postponed.is_empty() {
            let pos = |id: &String| self.postponed.iter().position(|p| p == id);
            queue.sort_by_key(|id| pos(id).map_or(0, |k| k + 1)); // stable
        }
        self.queue = queue;
        let keep = self.current().filter(|id| self.queue.iter().any(|q| q == id)).map(String::from);
        match keep {
            Some(id) => self.read(id), // it may have changed: read it again, keep the draft
            None => self.open_first(),
        }
    }

    fn read(&mut self, id: String) {
        let content = sdk::read(INBOX, &id).ok().and_then(|r| r["content"].as_str().map(String::from));
        self.shown = Some(Shown { id, content, rows: Vec::new(), wrapped_at: -1 });
    }

    /// show the head of the queue with a fresh draft; whatever was written is already saved
    fn open_first(&mut self) {
        self.shown = None;
        if let Some(id) = self.queue.first().cloned() {
            self.read(id);
        }
        self.made.clear();
        self.draft = Draft::new();
        self.src_top = 0;
    }

    /// write the draft to its note: create it on the first text, delete it when emptied
    fn save(&mut self) -> bool {
        let bytes = self.draft.bytes();
        let Ok(text) = String::from_utf8(bytes) else { return true }; // half a character: wait
        let result = if self.draft.is_blank() {
            match self.draft.note.take() {
                Some(id) => {
                    self.made.retain(|m| *m != id);
                    sdk::delete(NOTES, &id).map_err(|e| {
                        self.draft.note = Some(id);
                        e
                    })
                }
                None => Ok(()),
            }
        } else {
            let id = self.draft.note.clone().unwrap_or_default();
            // a note is a theadoc-core note: keep whatever else it has gained (the host sets kind, id)
            let mut note = if id.is_empty() { json!({}) } else { sdk::read(NOTES, &id).unwrap_or(json!({})) };
            if !note.is_object() {
                note = json!({});
            }
            note["text"] = json!(text);
            sdk::write(NOTES, &id, &note).map(|id| {
                if !self.made.contains(&id) {
                    self.made.push(id.clone());
                }
                self.draft.note = Some(id);
            })
        };
        self.draft.unsaved = result.is_err();
        if let Err(s) = result {
            self.notice = Some(why(s));
        }
        !self.draft.unsaved
    }

    fn another(&mut self) {
        if self.draft.is_blank() || !self.save() {
            return;
        }
        self.draft = Draft::new();
    }

    /// take the current item out of the inbox (ported or thrown away) and show the next
    fn remove_current(&mut self) {
        if !self.save() {
            return;
        }
        let Some(id) = self.current().map(String::from) else { return };
        if let Err(s) = sdk::delete(INBOX, &id) {
            self.notice = Some(why(s));
            return self.reload();
        }
        self.shown = None;
        self.reload();
    }

    fn postpone(&mut self) {
        if !self.save() {
            return;
        }
        let Some(id) = self.current().map(String::from) else { return };
        self.postponed.retain(|p| *p != id);
        self.postponed.push(id);
        self.shown = None;
        self.reload();
    }

    // ---- editing the draft ----------------------------------------------------------

    fn clamp_col(&mut self) {
        let d = &mut self.draft;
        let l = &d.lines[d.row];
        d.col = d.col.min(l.len());
        while d.col > 0 && d.col < l.len() && is_cont(l[d.col]) {
            d.col -= 1;
        }
    }

    fn left(&mut self) {
        let d = &mut self.draft;
        if d.col > 0 {
            d.col -= 1;
            while d.col > 0 && is_cont(d.lines[d.row][d.col]) {
                d.col -= 1;
            }
        } else if d.row > 0 {
            d.row -= 1;
            d.col = d.lines[d.row].len();
        }
    }

    fn right(&mut self) {
        let d = &mut self.draft;
        let l = &d.lines[d.row];
        if d.col < l.len() {
            d.col = next_char(l, d.col);
        } else if d.row + 1 < d.lines.len() {
            d.row += 1;
            d.col = 0;
        }
    }

    fn word_back(&mut self) {
        let d = &mut self.draft;
        if d.col == 0 {
            return self.left();
        }
        let l = &d.lines[d.row];
        while d.col > 0 && l[d.col - 1] == b' ' {
            d.col -= 1;
        }
        while d.col > 0 && l[d.col - 1] != b' ' {
            d.col -= 1;
        }
    }

    /// delete from the cursor to where `step` moved it
    fn cut(&mut self, step: fn(&mut Self)) {
        let (r0, c0) = (self.draft.row, self.draft.col);
        step(self);
        let d = &mut self.draft;
        let (a, b) = if (d.row, d.col) < (r0, c0) { ((d.row, d.col), (r0, c0)) } else { ((r0, c0), (d.row, d.col)) };
        if a == b {
            return;
        }
        let tail = d.lines[b.0][b.1..].to_vec();
        d.lines.drain(a.0 + 1..=b.0);
        d.lines[a.0].truncate(a.1);
        d.lines[a.0].extend_from_slice(&tail);
        (d.row, d.col) = a;
    }

    /// the draft's visual rows at width `w`: (line, start, end)
    fn rows(&self, w: i32) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        for (k, l) in self.draft.lines.iter().enumerate() {
            for (s, e) in wrap(l, w) {
                out.push((k, s, e));
            }
        }
        out
    }

    /// the visual row the cursor is on
    fn cursor_row(&self, rows: &[(usize, usize, usize)]) -> usize {
        let d = &self.draft;
        rows.iter()
            .position(|&(l, s, e)| l == d.row && d.col >= s && (d.col < e || e == d.lines[l].len()))
            .unwrap_or(0)
    }

    /// Up/Down by visual rows, keeping the x position
    fn vertical(&mut self, by: isize, w: i32) {
        let rows = self.rows(w);
        let k = self.cursor_row(&rows);
        let (l, s, _) = rows[k];
        let x = width(&self.draft.lines[l][s..self.draft.col]);
        let t = (k as isize + by).clamp(0, rows.len() as isize - 1) as usize;
        let (l, s, e) = rows[t];
        let line = &self.draft.lines[l];
        // a wrapped row's last byte is its break: stay before it, or we'd be on the next row
        let limit = if e < line.len() { e - 1 } else { e };
        let mut col = s;
        while col < limit {
            let n = next_char(line, col);
            if n > limit || width(&line[s..n]) > x {
                break;
            }
            col = n;
        }
        (self.draft.row, self.draft.col) = (l, col);
    }

    fn edit(&mut self, code: i32, byte: u8, w: i32) {
        let before = (self.draft.lines.clone(), self.draft.unsaved);
        let page = ((sdk::column_height() - TOP) / sdk::line_height()).max(1) as isize;
        match code {
            key::BYTE if byte >= 0x20 && byte != 0x7f => {
                let d = &mut self.draft;
                d.lines[d.row].insert(d.col, byte);
                d.col += 1;
            }
            key::TAB => {
                let d = &mut self.draft;
                d.lines[d.row].insert(d.col, b' ');
                d.col += 1;
            }
            key::ENTER => {
                let d = &mut self.draft;
                let tail = d.lines[d.row].split_off(d.col);
                d.lines.insert(d.row + 1, tail);
                (d.row, d.col) = (d.row + 1, 0);
            }
            key::BACKSPACE => self.cut(Self::left),
            key::DELETE => self.cut(Self::right),
            key::WORD_BACK => self.cut(Self::word_back),
            key::LEFT => self.left(),
            key::RIGHT => self.right(),
            key::UP => self.vertical(-1, w),
            key::DOWN => self.vertical(1, w),
            key::HOME => self.draft.col = 0,
            key::END => self.draft.col = self.draft.lines[self.draft.row].len(),
            key::PAGE_UP => self.src_top = self.src_top.saturating_sub(page as usize),
            key::PAGE_DOWN => self.src_top += page as usize, // clamped when drawn
            _ => {}
        }
        self.clamp_col();
        if self.draft.lines != before.0 || before.1 {
            self.save();
        }
    }

    // ---- drawing ------------------------------------------------------------------

    fn draw_item(&mut self, w: i32) {
        let lh = sdk::line_height();
        let h = sdk::column_height();
        let Some(shown) = &mut self.shown else { return };
        let head = format!("{}{}", if sdk::is_conflict(&shown.id) { "CONFLICT COPY · " } else { "" }, shown.id);
        sdk::label(0, TOP, &head, w);
        let Some(content) = &shown.content else {
            sdk::label(0, TOP + lh, "UNREADABLE: NOT AN INBOX RECORD", w);
            sdk::label(0, TOP + lh + 24, "CTRL+P SKIPS IT, CTRL+D DELETES IT", w);
            return;
        };
        let b = content.as_bytes();
        if shown.wrapped_at != w {
            // wrapped once per item: offsets into the whole text, newlines between rows
            shown.rows.clear();
            let mut at = 0;
            for line in content.split('\n') {
                for (s, e) in wrap(line.as_bytes(), w) {
                    shown.rows.push((at + s, at + e));
                }
                at += line.len() + 1;
            }
            shown.wrapped_at = w;
        }
        let rows = &shown.rows;
        let fit = ((h - TOP) / lh).max(1) as usize;
        self.src_top = self.src_top.min(rows.len().saturating_sub(fit));
        let mut base = TOP + lh;
        for &(s, e) in rows.iter().skip(self.src_top).take(fit) {
            sdk::text(0, base, &String::from_utf8_lossy(&b[s..e]), w);
            base += lh;
        }
    }

    fn draw_draft(&mut self, x: i32, w: i32) {
        let lh = sdk::line_height();
        let h = sdk::column_height();
        let head = match (&self.draft.note, self.made.len()) {
            (Some(id), 1) => format!("SAVED · {id}"),
            (Some(id), n) => format!("SAVED · {id} · {n} MADE"),
            (None, 0) => "NEW NOTE".into(),
            (None, n) => format!("NEW NOTE · {n} MADE"),
        };
        sdk::label(x, TOP, &head, w);
        let rows = self.rows(w);
        let cur = self.cursor_row(&rows);
        let fit = ((h - TOP) / lh).max(1) as usize;
        let d = &mut self.draft;
        d.top = d.top.min(cur).max((cur + 1).saturating_sub(fit));
        let mut base = TOP + lh;
        for (k, &(l, s, e)) in rows.iter().enumerate().skip(d.top).take(fit) {
            let line = &d.lines[l];
            sdk::text(x, base, &String::from_utf8_lossy(&line[s..e]), w);
            if k == cur {
                sdk::rect(x + width(&line[s..d.col]), base - 24, 2, 30);
            }
            base += lh;
        }
    }
}

impl sdk::View for Inbox {
    fn new() -> Self {
        let mut v = Inbox {
            queue: Vec::new(),
            postponed: Vec::new(),
            shown: None,
            made: Vec::new(),
            draft: Draft::new(),
            src_top: 0,
            mode: Mode::Write,
            notice: None,
        };
        v.reload();
        v
    }

    fn changed(&mut self) {
        self.reload();
    }

    fn flush(&mut self) -> bool {
        !self.draft.unsaved || self.save()
    }

    fn render(&mut self, shortcuts: bool) {
        let w = sdk::column_width();
        let left = (w - GAP) * 9 / 20;
        let right = left + GAP;
        let n = self.queue.len();
        if self.shown.is_some() {
            self.draw_item(left); // first: it wraps the item, which the status line counts
        }
        if let Some(msg) = &self.notice {
            sdk::label(0, -20, &msg.to_uppercase(), w);
        } else if let Mode::ConfirmDelete = self.mode {
            sdk::label(0, -20, "ENTER DELETES THIS ITEM FROM THE INBOX   ANY OTHER KEY KEEPS IT", w);
        } else if n > 0 {
            let later = if self.postponed.is_empty() { String::new() } else { format!(" · {} POSTPONED", self.postponed.len()) };
            let fit = ((sdk::column_height() - TOP) / sdk::line_height()).max(1) as usize;
            let rows = self.shown.as_ref().map_or(0, |s| s.rows.len());
            let scroll = if rows > fit {
                format!(" · ROWS {}-{} OF {rows}, PGUP/PGDN", self.src_top + 1, (self.src_top + fit).min(rows))
            } else {
                String::new()
            };
            sdk::label(0, -20, &format!("INBOX · {n} LEFT{later}{scroll}"), w);
        }
        if self.shown.is_none() {
            sdk::label(0, TOP, "THE INBOX IS EMPTY", w);
            sdk::label(0, TOP + 24, "IMPORT TEXT AS VAULT/INBOX/ID.JSON WITH ONE FIELD, CONTENT", w);
            return;
        }
        sdk::rect(left + GAP / 2, 0, 1, sdk::column_height());
        self.draw_draft(right, w - right);
        if shortcuts {
            sdk::label(0, sdk::column_height() + 20, "CTRL+S DONE   CTRL+N ANOTHER NOTE   CTRL+P POSTPONE   CTRL+D DELETE ITEM", w);
        }
    }

    fn key(&mut self, code: i32, byte: u8) {
        if let Mode::ConfirmDelete = self.mode {
            self.mode = Mode::Write;
            if code == key::ENTER {
                self.remove_current();
            }
            return;
        }
        if self.shown.is_none() {
            return;
        }
        self.notice = None;
        let w = sdk::column_width();
        let right = w - ((w - GAP) * 9 / 20 + GAP);
        match code {
            key::SAVE => self.remove_current(),
            key::NEW => self.another(),
            key::SEARCH => self.postpone(),
            key::CTRL_D => self.mode = Mode::ConfirmDelete,
            _ => self.edit(code, byte, right),
        }
    }
}

view_sdk::export_view!(Inbox);
