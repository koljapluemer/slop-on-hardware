//! Todos: one record per file in vault/todos (schema: title, done, due, note).
//!
//! Open ones first, then by due date. Up/Down select, Space ticks off, Enter edits the title,
//! Ctrl+N adds one, Ctrl+D or fn+Backspace then Enter deletes (how conflict copies go away).

#![no_std]
extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::format;
use view_sdk::{self as sdk, json, key, Status, Value};

const TYPE: &str = "todos";
const RULE: i32 = 4; // the selection rule above a row, like the notes list
const ROW: i32 = 56;

struct Todo {
    id: String,
    conflict: bool,
    record: Value,
}

impl Todo {
    fn title(&self) -> &str {
        self.record["title"].as_str().unwrap_or("(no title)")
    }
    fn done(&self) -> bool {
        self.record["done"].as_bool().unwrap_or(false)
    }
    fn due(&self) -> Option<&str> {
        self.record["due"].as_str()
    }
}

enum Mode {
    List,
    Add,
    Edit, // the title of the selected one
    ConfirmDelete,
}

struct Todos {
    items: Vec<Todo>,
    sel: usize,
    scroll: usize,
    mode: Mode,
    notice: Option<String>,
}

fn why(s: Status) -> String {
    match s {
        Status::Refused => "not saved: the schema refused it".into(),
        Status::Changed => "changed elsewhere meanwhile; look again".into(),
        _ => "could not save".into(),
    }
}

impl Todos {
    fn reload(&mut self) {
        let keep = self.items.get(self.sel).map(|t| t.id.clone());
        self.items = match sdk::list(TYPE) {
            Ok(list) => list.into_iter().map(|r| Todo { id: r.id, conflict: r.conflict, record: r.record }).collect(),
            Err(_) => Vec::new(),
        };
        // open first, then by due date (none last); the list is newest first, sort is stable
        self.items.sort_by(|a, b| {
            (a.done(), a.due().is_none(), a.due()).cmp(&(b.done(), b.due().is_none(), b.due()))
        });
        if let Some(id) = keep {
            if let Some(k) = self.items.iter().position(|t| t.id == id) {
                self.sel = k;
            }
        }
        self.sel = self.sel.min(self.items.len().saturating_sub(1));
    }

    fn save(&mut self, id: &str, record: Value) {
        match sdk::write(TYPE, id, &record) {
            Ok(new) => {
                self.notice = None;
                self.reload();
                if let Some(k) = self.items.iter().position(|t| t.id == new) {
                    self.sel = k;
                }
            }
            Err(s) => self.notice = Some(why(s)),
        }
    }

    fn start_input(&mut self, mode: Mode, text: &str) {
        sdk::input_set(text);
        sdk::input_focus(true);
        self.mode = mode;
    }

    fn end_input(&mut self) {
        sdk::input_focus(false);
        self.mode = Mode::List;
    }

    fn rows(&self) -> usize {
        ((sdk::column_height() - ROW) / ROW).max(1) as usize
    }
}

impl sdk::View for Todos {
    fn new() -> Self {
        let mut t = Todos { items: Vec::new(), sel: 0, scroll: 0, mode: Mode::List, notice: None };
        t.reload();
        t
    }

    fn changed(&mut self) {
        self.reload();
    }

    fn render(&mut self, shortcuts: bool) {
        let w = sdk::column_width();
        let mut base = 30;
        if let Some(n) = &self.notice {
            sdk::label(0, -20, &n.to_uppercase(), w);
        }
        if let Mode::Add = self.mode {
            sdk::icon("checkbox", 0, base - 21);
            sdk::input_draw(36, base, w - 36);
            base += ROW;
        }
        if self.items.is_empty() && !matches!(self.mode, Mode::Add) {
            sdk::label(0, base, "NO TODOS", w);
        }
        let rows = self.rows();
        self.scroll = self.scroll.min(self.sel).max((self.sel + 1).saturating_sub(rows));
        let today = sdk::today();
        for (k, t) in self.items.iter().enumerate().skip(self.scroll).take(rows) {
            if k == self.sel && !matches!(self.mode, Mode::Add) {
                sdk::rect(0, base - 34, w, RULE);
            }
            sdk::icon(if t.done() { "checkbox-on" } else { "checkbox" }, 0, base - 21);
            let mut right = w;
            if let Some(due) = t.due() {
                let hint = if !t.done() && due < today.as_str() { format!("{due} OVERDUE") } else { due.to_string() };
                right = w - 190;
                sdk::label(right + 16, base, &hint, 174);
            }
            if k == self.sel && matches!(self.mode, Mode::Edit) {
                sdk::input_draw(36, base, right - 36);
            } else {
                let title = if t.conflict { format!("Conflict copy · {}", t.title()) } else { t.title().to_string() };
                sdk::text(36, base, &title, right - 36);
            }
            if k == self.sel && matches!(self.mode, Mode::ConfirmDelete) {
                sdk::label(36, base + 22, "ENTER DELETES THIS TODO   ANY OTHER KEY KEEPS IT", w - 36);
            }
            base += ROW;
        }
        if shortcuts {
            let hint = match self.mode {
                Mode::List => "CTRL+N NEW   SPACE DONE   ENTER EDIT   CTRL+D DELETE",
                _ => "ENTER SAVE   ESC CANCEL",
            };
            sdk::label(0, sdk::column_height() + 20, hint, w);
        }
    }

    fn key(&mut self, code: i32, byte: u8) {
        match self.mode {
            Mode::Add | Mode::Edit => match code {
                key::ENTER => {
                    let title = sdk::input_get();
                    let title = title.trim();
                    let adding = matches!(self.mode, Mode::Add);
                    self.end_input();
                    if title.is_empty() {
                        return;
                    }
                    if adding {
                        self.save("", json!({"title": title, "done": false}));
                    } else if let Some(t) = self.items.get(self.sel) {
                        let (id, mut r) = (t.id.clone(), t.record.clone());
                        r["title"] = title.into();
                        self.save(&id, r);
                    }
                }
                key::ESC => self.end_input(),
                _ => {}
            },
            Mode::ConfirmDelete => {
                self.mode = Mode::List;
                if code == key::ENTER {
                    if let Some(t) = self.items.get(self.sel) {
                        match sdk::delete(TYPE, &t.id.clone()) {
                            Ok(()) => self.notice = None,
                            Err(s) => self.notice = Some(why(s)),
                        }
                        self.reload();
                    }
                }
            }
            Mode::List => match code {
                key::UP => self.sel = self.sel.saturating_sub(1),
                key::DOWN => self.sel = (self.sel + 1).min(self.items.len().saturating_sub(1)),
                key::PAGE_UP => self.sel = self.sel.saturating_sub(self.rows()),
                key::PAGE_DOWN => self.sel = (self.sel + self.rows()).min(self.items.len().saturating_sub(1)),
                key::HOME => self.sel = 0,
                key::END => self.sel = self.items.len().saturating_sub(1),
                key::NEW => self.start_input(Mode::Add, ""),
                key::ENTER if !self.items.is_empty() => {
                    let title = self.items[self.sel].title().to_string();
                    self.start_input(Mode::Edit, &title);
                }
                key::BYTE if byte == b' ' => {
                    if let Some(t) = self.items.get(self.sel) {
                        let (id, mut r) = (t.id.clone(), t.record.clone());
                        r["done"] = (!t.done()).into();
                        self.save(&id, r);
                    }
                }
                key::CTRL_D | key::DELETE if !self.items.is_empty() => self.mode = Mode::ConfirmDelete,
                _ => {}
            },
        }
    }
}

view_sdk::export_view!(Todos);
