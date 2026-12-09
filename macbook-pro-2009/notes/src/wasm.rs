//! Vibe-coded views: `VIEWS/<name>/manifest.json` + `view.wasm`, run by wasmi with fuel
//! metering. A view draws in the text column with the house fonts, reads keys, and lists and
//! writes records of a type in the vault (records.rs). It has no network and no files outside
//! the vault. A view that traps or runs out of fuel is stopped until its `view.wasm` changes.
//!
//! Host API version 4 (2 added the type `notes`, 3 ids and read, 4 made notes theadoc-core note JSON), module "notes" (strings are (ptr, len) UTF-8 in the view's memory;
//! x and y are relative to the text column, whose top left is (0, 0)):
//!
//!   text(x, base, ptr, len, maxw) -> end_x     Literata, cut with … past maxw
//!   label(x, base, ptr, len, maxw) -> end_x    Bytesized, for small caps hints
//!   width(ptr, len) -> w                       Literata width
//!   rect(x, y, w, h)                           ink
//!   icon(ptr, len, x, y) -> 1|0                a Pixelarticons icon by name, 24 × 24
//!   column_width() / column_height() / line_height() -> px
//!   input_set(ptr, len), input_focus(on)       the text-input field; while focused, the host
//!   input_draw(x, base, maxw)                  edits it on typing, Backspace, Delete, Ctrl+W,
//!   input_len() -> len, input_read(ptr)        Left/Right/Home/End; other keys go to the view
//!   list(tptr, tlen) -> len | -status          records of a type as JSON, into the take buffer
//!   ids(tptr, tlen) -> len | -status           API 3: just the ids, newest first, one per line
//!   read(tptr, tlen, iptr, ilen) -> len | -status   API 3: one record as JSON (4: it's gone)
//!   write(tptr, tlen, iptr, ilen, jptr, jlen) -> status   empty id: new; the id is taken
//!   delete(tptr, tlen, iptr, ilen) -> status
//!   take_len() -> len, take(ptr)               copy out the last result
//!   now() -> unix seconds (i64)
//!
//! status: 0 ok, 1 refused (schema), 2 io error, 3 bad type or id, 4 changed since listed.
//! The view exports `memory`, `render(shortcuts)`, `key(code, byte)`, and optionally `init()`,
//! `changed()` (something in the vault changed) and `flush() -> ok`. Key codes: see key_code.

use super::records::{Records, Status};
use super::view::{icon_by_name, Icon, View};
use super::*;
use serde_json::Value;
use wasmi::{Caller, Config, Engine, Instance, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, TrapCode, TypedFunc};

pub(super) const API: u64 = 4; // 2: the type `notes` (records.rs); 3: ids, read; 4: notes are core-note JSON
const FUEL: u64 = 50_000_000; // per call into the view: plenty for a frame, stops a runaway loop
const MEMORY: usize = 16 << 20;

/// one code per key a view can get; Byte comes with the byte
fn key_code(k: Key) -> Option<(i32, i32)> {
    Some(match k {
        Key::Byte(b) => (1, b as i32),
        Key::Enter => (2, 0),
        Key::Tab => (3, 0),
        Key::Bksp => (4, 0),
        Key::Del => (5, 0),
        Key::WordBack => (6, 0),
        Key::Up => (7, 0),
        Key::Down => (8, 0),
        Key::Left => (9, 0),
        Key::Right => (10, 0),
        Key::Home => (11, 0),
        Key::End => (12, 0),
        Key::PgUp => (13, 0),
        Key::PgDn => (14, 0),
        Key::Esc => (15, 0),
        Key::Save => (16, 0),
        Key::DeleteNote => (17, 0),
        Key::New => (18, 0),
        Key::Search => (19, 0),
        _ => return None,
    })
}

#[derive(Default)]
struct Input {
    text: Vec<u8>,
    cur: usize,
    focus: bool,
}

impl Input {
    /// true if the key was an edit of the field
    fn key(&mut self, k: Key) -> bool {
        let t = &mut self.text;
        match k {
            Key::Byte(b) => {
                t.insert(self.cur, b);
                self.cur += 1;
            }
            Key::Bksp if self.cur > 0 => {
                let p = prev_char(t, self.cur);
                t.drain(p..self.cur);
                self.cur = p;
            }
            Key::Del if self.cur < t.len() => {
                let n = dec(t, self.cur).1;
                t.drain(self.cur..self.cur + n);
            }
            Key::WordBack => {
                let mut p = self.cur;
                while p > 0 && t[p - 1] == b' ' {
                    p -= 1;
                }
                while p > 0 && t[p - 1] != b' ' {
                    p -= 1;
                }
                t.drain(p..self.cur);
                self.cur = p;
            }
            Key::Left if self.cur > 0 => self.cur = prev_char(t, self.cur),
            Key::Right if self.cur < t.len() => self.cur += dec(t, self.cur).1,
            Key::Home => self.cur = 0,
            Key::End => self.cur = t.len(),
            Key::Bksp | Key::Del | Key::Left | Key::Right => {}
            _ => return false,
        }
        true
    }
}

struct Host {
    cv: *mut Canvas, // set only while a call that may draw is running
    input: Input,
    take: Vec<u8>,
    records: Records,
    limits: StoreLimits,
}

impl Host {
    fn canvas(&mut self) -> Option<&mut Canvas> {
        // SAFETY: `cv` points at the caller's &mut Canvas for the duration of one call into
        // the view (WasmView::call) and is null otherwise; nothing else touches it meanwhile.
        unsafe { self.cv.as_mut() }
    }
}

type Ctx<'a> = Caller<'a, Host>;

fn trap(msg: &str) -> wasmi::Error {
    wasmi::Error::new(msg.to_owned())
}

fn bytes(c: &Ctx, ptr: i32, len: i32) -> Result<Vec<u8>, wasmi::Error> {
    let mem = c.get_export("memory").and_then(|e| e.into_memory()).ok_or_else(|| trap("no memory"))?;
    let (p, n) = (ptr as u32 as usize, len as u32 as usize);
    mem.data(c).get(p..p + n).map(<[u8]>::to_vec).ok_or_else(|| trap("out of bounds"))
}

fn text(c: &Ctx, ptr: i32, len: i32) -> Result<String, wasmi::Error> {
    String::from_utf8(bytes(c, ptr, len)?).map_err(|_| trap("not UTF-8"))
}

fn put(c: &mut Ctx, ptr: i32, data: &[u8]) -> Result<(), wasmi::Error> {
    let mem = c.get_export("memory").and_then(|e| e.into_memory()).ok_or_else(|| trap("no memory"))?;
    let p = ptr as u32 as usize;
    mem.data_mut(c).get_mut(p..p + data.len()).ok_or_else(|| trap("out of bounds"))?.copy_from_slice(data);
    Ok(())
}

fn status(r: Result<(), Status>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(s) => s as i32,
    }
}

/// draw text or a label at column coordinates, cut at the column's right edge
fn draw(c: &mut Ctx, x: i32, base: i32, ptr: i32, len: i32, maxw: i32, label: bool) -> Result<i32, wasmi::Error> {
    let s = bytes(c, ptr, len)?;
    let Some(cv) = c.data_mut().canvas() else { return Ok(x) };
    let w = maxw.min(cv.colw - x);
    if x < 0 || w <= 0 {
        return Ok(x);
    }
    let (left, top) = (cv.left, cv.top);
    let end = if label {
        cv.label(&String::from_utf8_lossy(&s), left + x, top + base, w)
    } else {
        cv.draw_clipped(&s, left + x, top + base, FG, w)
    };
    Ok(end - left)
}

fn linker(engine: &Engine) -> Linker<Host> {
    let mut l = Linker::<Host>::new(engine);
    let m = "notes";
    l.func_wrap(m, "text", |mut c: Ctx, x: i32, base: i32, p: i32, n: i32, w: i32| draw(&mut c, x, base, p, n, w, false))
        .unwrap();
    l.func_wrap(m, "label", |mut c: Ctx, x: i32, base: i32, p: i32, n: i32, w: i32| draw(&mut c, x, base, p, n, w, true))
        .unwrap();
    l.func_wrap(m, "width", |mut c: Ctx, p: i32, n: i32| -> Result<i32, wasmi::Error> {
        let s = bytes(&c, p, n)?;
        Ok(c.data_mut().canvas().map_or(0, |cv| cv.width(&s)))
    })
    .unwrap();
    l.func_wrap(m, "rect", |mut c: Ctx, x: i32, y: i32, w: i32, h: i32| {
        if let Some(cv) = c.data_mut().canvas() {
            let (x0, x1) = (x.max(0), x.saturating_add(w).min(cv.colw));
            if x1 > x0 {
                cv.fill(cv.left + x0, cv.top.saturating_add(y), x1 - x0, h, FG);
            }
        }
    })
    .unwrap();
    l.func_wrap(m, "icon", |mut c: Ctx, p: i32, n: i32, x: i32, y: i32| -> Result<i32, wasmi::Error> {
        let Some(icon) = icon_by_name(&text(&c, p, n)?) else { return Ok(0) };
        if let Some(cv) = c.data_mut().canvas() {
            if x >= 0 && x + 24 <= cv.colw {
                cv.icon(&icon, cv.left + x, cv.top.saturating_add(y));
            }
        }
        Ok(1)
    })
    .unwrap();
    l.func_wrap(m, "column_width", |mut c: Ctx| c.data_mut().canvas().map_or(COL_MAX, |cv| cv.colw)).unwrap();
    l.func_wrap(m, "column_height", |mut c: Ctx| c.data_mut().canvas().map_or(0, |cv| cv.h - 2 * cv.top)).unwrap();
    l.func_wrap(m, "line_height", || LINE_HEIGHT).unwrap();

    l.func_wrap(m, "input_set", |mut c: Ctx, p: i32, n: i32| -> Result<(), wasmi::Error> {
        let t = bytes(&c, p, n)?;
        let input = &mut c.data_mut().input;
        input.cur = t.len();
        input.text = t;
        Ok(())
    })
    .unwrap();
    l.func_wrap(m, "input_focus", |mut c: Ctx, on: i32| c.data_mut().input.focus = on != 0).unwrap();
    l.func_wrap(m, "input_len", |c: Ctx| c.data().input.text.len() as i32).unwrap();
    l.func_wrap(m, "input_read", |mut c: Ctx, p: i32| {
        let t = c.data().input.text.clone();
        put(&mut c, p, &t)
    })
    .unwrap();
    l.func_wrap(m, "input_draw", |mut c: Ctx, x: i32, base: i32, maxw: i32| {
        let host = c.data_mut();
        let (t, cur, focus) = (host.input.text.clone(), host.input.cur, host.input.focus);
        let Some(cv) = host.canvas() else { return };
        let w = maxw.min(cv.colw - x);
        if x < 0 || w <= 4 {
            return;
        }
        // scroll so the cursor stays in sight
        let mut start = 0;
        while start < cur && cv.width(&t[start..cur]) > w - 4 {
            start += dec(&t, start).1;
        }
        let (x0, y0) = (cv.left + x, cv.top + base);
        cv.draw_clipped(&t[start..], x0, y0, FG, w);
        if focus {
            let caret = x0 + cv.width(&t[start..cur]);
            cv.fill(caret, y0 - cv.font.ascent, 2, FONT_PX as i32, FG);
        }
    })
    .unwrap();

    l.func_wrap(m, "list", |mut c: Ctx, tp: i32, tn: i32| -> Result<i32, wasmi::Error> {
        let ty = text(&c, tp, tn)?;
        let host = c.data_mut();
        Ok(match host.records.list(&ty) {
            Ok(json) => {
                host.take = json;
                host.take.len() as i32
            }
            Err(s) => -(s as i32),
        })
    })
    .unwrap();
    l.func_wrap(m, "ids", |mut c: Ctx, tp: i32, tn: i32| -> Result<i32, wasmi::Error> {
        let ty = text(&c, tp, tn)?;
        let host = c.data_mut();
        Ok(match host.records.ids(&ty) {
            Ok(ids) => {
                host.take = ids;
                host.take.len() as i32
            }
            Err(s) => -(s as i32),
        })
    })
    .unwrap();
    l.func_wrap(m, "read", |mut c: Ctx, tp: i32, tn: i32, ip: i32, il: i32| -> Result<i32, wasmi::Error> {
        let (ty, id) = (text(&c, tp, tn)?, text(&c, ip, il)?);
        let host = c.data_mut();
        Ok(match host.records.read(&ty, &id) {
            Ok(json) => {
                host.take = json;
                host.take.len() as i32
            }
            Err(s) => -(s as i32),
        })
    })
    .unwrap();
    l.func_wrap(
        m,
        "write",
        |mut c: Ctx, tp: i32, tn: i32, ip: i32, il: i32, jp: i32, jn: i32| -> Result<i32, wasmi::Error> {
            let (ty, id, json) = (text(&c, tp, tn)?, text(&c, ip, il)?, bytes(&c, jp, jn)?);
            let host = c.data_mut();
            Ok(match host.records.write(&ty, &id, &json) {
                Ok(id) => {
                    host.take = id.into_bytes();
                    0
                }
                Err(s) => s as i32,
            })
        },
    )
    .unwrap();
    l.func_wrap(m, "delete", |mut c: Ctx, tp: i32, tn: i32, ip: i32, il: i32| -> Result<i32, wasmi::Error> {
        let (ty, id) = (text(&c, tp, tn)?, text(&c, ip, il)?);
        Ok(status(c.data_mut().records.delete(&ty, &id)))
    })
    .unwrap();
    l.func_wrap(m, "take_len", |c: Ctx| c.data().take.len() as i32).unwrap();
    l.func_wrap(m, "take", |mut c: Ctx, p: i32| {
        let t = std::mem::take(&mut c.data_mut().take);
        put(&mut c, p, &t)
    })
    .unwrap();
    l.func_wrap(m, "now", now_secs).unwrap();
    l
}

#[derive(Clone, Copy)]
struct Exports {
    render: TypedFunc<i32, ()>,
    key: TypedFunc<(i32, i32), ()>,
    changed: Option<TypedFunc<(), ()>>,
    flush: Option<TypedFunc<(), i32>>,
}

struct Running {
    store: Store<Host>,
    f: Exports,
}

fn start(wasm: &[u8], vault: &Path) -> Result<Running, String> {
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, wasm).map_err(|e| e.to_string())?;
    let host = Host {
        cv: std::ptr::null_mut(),
        input: Input::default(),
        take: Vec::new(),
        records: Records::new(vault),
        limits: StoreLimitsBuilder::new().memory_size(MEMORY).instances(1).build(),
    };
    let mut store = Store::new(&engine, host);
    store.limiter(|h| &mut h.limits);
    store.set_fuel(FUEL).map_err(|e| e.to_string())?;
    let instance: Instance = linker(&engine).instantiate_and_start(&mut store, &module).map_err(|e| why(&e))?;
    let missing = |name| format!("it has no {name} export of the right type");
    let render = instance.get_typed_func(&store, "render").map_err(|_| missing("render"))?;
    let key = instance.get_typed_func(&store, "key").map_err(|_| missing("key"))?;
    let changed = instance.get_typed_func(&store, "changed").ok();
    let flush = instance.get_typed_func(&store, "flush").ok();
    if let Ok(init) = instance.get_typed_func::<(), ()>(&store, "init") {
        init.call(&mut store, ()).map_err(|e| why(&e))?;
    }
    Ok(Running { store, f: Exports { render, key, changed, flush } })
}

fn why(e: &wasmi::Error) -> String {
    if e.as_trap_code() == Some(TrapCode::OutOfFuel) {
        "it ran too long".into()
    } else {
        e.to_string()
    }
}

pub(super) struct WasmView {
    pub(super) dir: PathBuf,
    pub(super) name: String,
    pub(super) order: Option<i64>,
    icon: Icon,
    files: [Option<Stamp>; 3], // manifest.json, view.wasm, icon.mask as loaded
    vault: PathBuf,
    run: Option<Running>,
    problem: Option<String>, // shown instead of the view
    failure: Option<String>, // for the host, once
    bad_manifest: bool,      // nothing to run until the files change
}

const FILES: [&str; 3] = ["manifest.json", "view.wasm", "icon.mask"];

impl WasmView {
    /// None until both manifest.json and view.wasm are there
    pub(super) fn load(dir: &Path, vault: &Path) -> Option<WasmView> {
        let files = FILES.map(|f| stamp(&dir.join(f)));
        if files[0].is_none() || files[1].is_none() {
            return None;
        }
        let mut v = WasmView {
            dir: dir.to_owned(),
            name: dir.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            order: None,
            icon: icon_by_name("square-alert").unwrap(),
            files,
            vault: vault.to_owned(),
            run: None,
            problem: None,
            failure: None,
            bad_manifest: false,
        };
        if let Err(e) = v.read_manifest() {
            v.problem = Some(e);
            v.bad_manifest = true;
            return Some(v);
        }
        v.restart();
        Some(v)
    }

    fn read_manifest(&mut self) -> Result<(), String> {
        let m: Value = fs::read(self.dir.join("manifest.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or("manifest.json is not JSON")?;
        self.name = m["name"].as_str().ok_or("manifest.json has no name")?.to_owned();
        self.order = m["order"].as_i64();
        let api = m["api"].as_u64().ok_or("manifest.json has no api version")?;
        let mask = fs::read(self.dir.join("icon.mask")).ok().and_then(|b| Icon::try_from(b).ok());
        self.icon = match (mask, m["icon"].as_str()) {
            (Some(mask), _) => mask,
            (None, Some(name)) => icon_by_name(name).ok_or(format!("no icon called {name}"))?,
            (None, None) => icon_by_name("square").unwrap(),
        };
        if api > API {
            return Err(format!("needs a newer notes (host API {api}, this one has {API})"));
        }
        Ok(())
    }

    fn restart(&mut self) {
        self.run = None;
        match fs::read(self.dir.join("view.wasm")).map_err(|e| e.to_string()).and_then(|w| start(&w, &self.vault)) {
            Ok(r) => {
                self.run = Some(r);
                self.problem = None;
            }
            Err(e) => self.problem = Some(format!("could not start: {e}")),
        }
    }

    /// its files changed since it was loaded
    pub(super) fn stale(&self) -> bool {
        FILES.map(|f| stamp(&self.dir.join(f))) != self.files
    }

    /// call into the view with fresh fuel; a trap stops it
    fn call<R>(
        &mut self,
        cv: Option<&mut Canvas>,
        f: impl FnOnce(Exports, &mut Store<Host>) -> Result<R, wasmi::Error>,
    ) -> Option<R> {
        let run = self.run.as_mut()?;
        let store = &mut run.store;
        store.set_fuel(FUEL).ok()?;
        store.data_mut().cv = cv.map_or(std::ptr::null_mut(), |c| c as *mut Canvas);
        let result = f(run.f, store);
        store.data_mut().cv = std::ptr::null_mut();
        match result {
            Ok(r) => Some(r),
            Err(e) => {
                let reason = why(&e);
                self.failure = Some(format!("{} stopped: {reason}", self.name));
                self.problem = Some(format!("stopped: {reason}"));
                self.run = None;
                None
            }
        }
    }
}

impl View for WasmView {
    fn icon(&self) -> &Icon {
        &self.icon
    }

    fn render(&mut self, cv: &mut Canvas, shortcuts: bool) {
        cv.back.fill(BG);
        self.call(Some(&mut *cv), |f, s| f.render.call(s, shortcuts as i32));
        if let Some(p) = &self.problem {
            cv.back.fill(BG);
            let (left, top, colw) = (cv.left, cv.top, cv.colw);
            cv.draw_clipped(self.name.as_bytes(), left, top + 30, FG, colw);
            cv.draw_clipped(p.as_bytes(), left, top + 70, FG, colw);
        }
    }

    fn key(&mut self, cv: &mut Canvas, k: Key) {
        if let Some(run) = &mut self.run {
            let input = &mut run.store.data_mut().input;
            if input.focus && input.key(k) {
                return;
            }
        }
        let Some((code, byte)) = key_code(k) else { return };
        self.call(Some(cv), |f, s| f.key.call(s, (code, byte)));
    }

    fn on_disk_change(&mut self) -> bool {
        let Some(changed) = self.run.as_ref().and_then(|r| r.f.changed) else { return false };
        self.call(None, |_, s| changed.call(s, ()));
        true
    }

    fn flush(&mut self) -> bool {
        let Some(flush) = self.run.as_ref().and_then(|r| r.f.flush) else { return true };
        self.call(None, |_, s| flush.call(s, ())).is_none_or(|ok| ok != 0)
    }

    fn take_failure(&mut self) -> Option<String> {
        self.failure.take()
    }

    fn set_vault(&mut self, vault: &Path) {
        if self.vault != vault {
            self.vault = vault.to_owned();
            if !self.bad_manifest {
                self.restart();
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// VIEWS/<name>/ with a manifest and the module compiled from WAT
    pub(in super::super) fn view_dir(views: &Path, name: &str, api: u64, wat: &str) -> PathBuf {
        let d = views.join(name);
        fs::create_dir_all(&d).unwrap();
        let manifest = format!(r#"{{"name": "{name}", "icon": "checkbox", "api": {api}}}"#);
        fs::write(d.join("manifest.json"), manifest).unwrap();
        fs::write(d.join("view.wasm"), wat::parse_str(wat).unwrap()).unwrap();
        d
    }

    pub(in super::super) const HELLO: &str = r#"(module
        (import "notes" "text" (func $text (param i32 i32 i32 i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 16) "hello")
        (func (export "render") (param i32) (drop (call $text (i32.const 0) (i32.const 30) (i32.const 16) (i32.const 5) (i32.const 700))))
        (func (export "key") (param i32 i32)))"#;

    pub(in super::super) const RUNAWAY: &str = r#"(module
        (memory (export "memory") 1)
        (func (export "render") (param i32) (loop (br 0)))
        (func (export "key") (param i32 i32)))"#;

    fn ink(cv: &Canvas) -> usize {
        cv.back.iter().filter(|&&p| p != BG).count()
    }

    #[test]
    fn draws_in_the_column() {
        let d = tempfile::tempdir().unwrap();
        let mut v = WasmView::load(&view_dir(d.path(), "hello", API, HELLO), d.path()).unwrap();
        let mut cv = Canvas::new(1280, 800);
        v.render(&mut cv, false);
        assert!(v.problem.is_none(), "{:?}", v.problem);
        assert!(ink(&cv) > 50);
        // all of it inside the column
        for (i, &p) in cv.back.iter().enumerate() {
            if p != BG {
                let x = i as i32 % cv.w;
                assert!(x >= cv.left && x < cv.left + cv.colw);
            }
        }
        assert_eq!(v.icon(), &icon_by_name("checkbox").unwrap());
    }

    #[test]
    fn runaway_view_is_stopped() {
        let d = tempfile::tempdir().unwrap();
        let mut v = WasmView::load(&view_dir(d.path(), "loop", API, RUNAWAY), d.path()).unwrap();
        let mut cv = Canvas::new(1280, 800);
        v.render(&mut cv, false);
        assert!(v.take_failure().unwrap().contains("ran too long"));
        assert!(v.take_failure().is_none(), "said once");
        v.render(&mut cv, false); // shows why, without running anything
        assert!(v.run.is_none());
    }

    #[test]
    fn newer_api_and_broken_files_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let v = WasmView::load(&view_dir(d.path(), "new", API + 1, HELLO), d.path()).unwrap();
        assert!(v.run.is_none() && v.problem.as_ref().unwrap().contains("newer"));
        let dir = view_dir(d.path(), "bad", API, HELLO);
        fs::write(dir.join("view.wasm"), b"not wasm").unwrap();
        let v = WasmView::load(&dir, d.path()).unwrap();
        assert!(v.run.is_none() && v.problem.as_ref().unwrap().starts_with("could not start"));
        fs::remove_file(dir.join("view.wasm")).unwrap();
        assert!(WasmView::load(&dir, d.path()).is_none(), "half-synced: not yet a view");
    }

    #[test]
    fn writes_records_through_the_schema() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("todos")).unwrap();
        fs::write(d.path().join("todos/schema.json"), records::TODOS_SCHEMA).unwrap();
        // Enter writes a good todo, Tab one without "done"
        let wat = r#"(module
            (import "notes" "write" (func $write (param i32 i32 i32 i32 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (data (i32.const 16) "todos")
            (data (i32.const 32) "{\"title\":\"milk\",\"done\":false}")
            (data (i32.const 96) "{\"title\":\"milk\"}")
            (func (export "render") (param i32))
            (func (export "key") (param $code i32) (param i32)
                (i32.store8 (i32.const 0) (call $write (i32.const 16) (i32.const 5) (i32.const 0) (i32.const 0)
                    (select (i32.const 32) (i32.const 96) (i32.eq (local.get $code) (i32.const 2)))
                    (select (i32.const 29) (i32.const 16) (i32.eq (local.get $code) (i32.const 2)))))))"#;
        let mut v = WasmView::load(&view_dir(d.path(), "w", API, wat), d.path()).unwrap();
        let mut cv = Canvas::new(1280, 800);
        v.key(&mut cv, Key::Enter);
        v.key(&mut cv, Key::Tab);
        let names: Vec<String> = fs::read_dir(d.path().join("todos"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != "schema.json")
            .collect();
        assert_eq!(names.len(), 1, "only the good one: {names:?}");
        let r: Value = serde_json::from_slice(&fs::read(d.path().join("todos").join(&names[0])).unwrap()).unwrap();
        assert_eq!(r["title"], "milk");
    }

    #[test]
    fn input_field_edits() {
        let mut i = Input::default();
        for b in "grüße x".bytes() {
            assert!(i.key(Key::Byte(b)));
        }
        i.key(Key::WordBack);
        assert_eq!(i.text, "grüße ".as_bytes());
        i.key(Key::Bksp);
        i.key(Key::Left);
        i.key(Key::Bksp);
        assert_eq!(i.text, "grüe".as_bytes());
        i.key(Key::Home);
        i.key(Key::Del);
        assert_eq!(i.text, "rüe".as_bytes());
        assert!(!i.key(Key::Enter), "Enter goes to the view");
    }
}
