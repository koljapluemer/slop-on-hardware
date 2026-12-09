//! Write a view for notes (host API 3; 2 lets views use the type `notes`, 3 adds `ids` and `read`) in Rust: implement `View`, then `export_view!(MyView)`.
//! Build with `cargo build --release --target wasm32-unknown-unknown`; see ../build.sh.
//!
//! Coordinates are relative to the text column: (0, 0) is its top left, `column_width()` its
//! width. Text is drawn at a baseline; `line_height()` is the editor's line spacing. Drawing
//! only works inside `render`, which starts on a clear screen every time.

#![no_std]
extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

pub use serde_json::{self, json, Value};

#[global_allocator]
static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable() // a trap: the host stops the view and says so
}

mod sys {
    #[link(wasm_import_module = "notes")]
    extern "C" {
        pub fn text(x: i32, base: i32, p: *const u8, n: usize, maxw: i32) -> i32;
        pub fn label(x: i32, base: i32, p: *const u8, n: usize, maxw: i32) -> i32;
        pub fn width(p: *const u8, n: usize) -> i32;
        pub fn rect(x: i32, y: i32, w: i32, h: i32);
        pub fn icon(p: *const u8, n: usize, x: i32, y: i32) -> i32;
        pub fn column_width() -> i32;
        pub fn column_height() -> i32;
        pub fn line_height() -> i32;
        pub fn input_set(p: *const u8, n: usize);
        pub fn input_focus(on: i32);
        pub fn input_draw(x: i32, base: i32, maxw: i32);
        pub fn input_len() -> i32;
        pub fn input_read(p: *mut u8);
        pub fn list(tp: *const u8, tn: usize) -> i32;
        pub fn ids(tp: *const u8, tn: usize) -> i32;
        pub fn read(tp: *const u8, tn: usize, ip: *const u8, il: usize) -> i32;
        pub fn write(tp: *const u8, tn: usize, ip: *const u8, il: usize, jp: *const u8, jn: usize) -> i32;
        pub fn delete(tp: *const u8, tn: usize, ip: *const u8, il: usize) -> i32;
        pub fn take_len() -> i32;
        pub fn take(p: *mut u8);
        pub fn now() -> i64;
    }
}

/// what a view gets from `key`: the code, and for `BYTE` the byte (part of UTF-8 text)
pub mod key {
    pub const BYTE: i32 = 1;
    pub const ENTER: i32 = 2;
    pub const TAB: i32 = 3;
    pub const BACKSPACE: i32 = 4;
    pub const DELETE: i32 = 5; // fn+Backspace on the Mac
    pub const WORD_BACK: i32 = 6; // Ctrl+W, Alt+Backspace
    pub const UP: i32 = 7;
    pub const DOWN: i32 = 8;
    pub const LEFT: i32 = 9;
    pub const RIGHT: i32 = 10;
    pub const HOME: i32 = 11;
    pub const END: i32 = 12;
    pub const PAGE_UP: i32 = 13;
    pub const PAGE_DOWN: i32 = 14;
    pub const ESC: i32 = 15;
    pub const SAVE: i32 = 16; // Ctrl+S
    pub const CTRL_D: i32 = 17;
    pub const NEW: i32 = 18; // Ctrl+N
    pub const SEARCH: i32 = 19; // Ctrl+P
}

/// why a write or delete didn't happen
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Refused,    // not valid for the type's schema.json
    Io,         // the disk said no
    BadName,    // a type or id the host doesn't allow
    Changed,    // changed since it was listed: list again
    Other(i32), // from a newer host
}

fn status(code: i32) -> Result<(), Status> {
    match code {
        0 => Ok(()),
        1 => Err(Status::Refused),
        2 => Err(Status::Io),
        3 => Err(Status::BadName),
        4 => Err(Status::Changed),
        n => Err(Status::Other(n)),
    }
}

pub trait View {
    fn new() -> Self;
    fn render(&mut self, shortcuts: bool);
    fn key(&mut self, code: i32, byte: u8);
    /// something in the vault changed (Syncthing, another view): list again
    fn changed(&mut self) {}
    /// the view is being left or the Mac powers off: save, false to stay
    fn flush(&mut self) -> bool {
        true
    }
}

/// `export_view!(MyView);` once, in the view's crate
#[macro_export]
macro_rules! export_view {
    ($t:ty) => {
        static mut VIEW: Option<$t> = None;
        fn view() -> &'static mut $t {
            // SAFETY: a view runs single-threaded and the host never calls in reentrantly
            unsafe { (*core::ptr::addr_of_mut!(VIEW)).get_or_insert_with(<$t as $crate::View>::new) }
        }
        #[no_mangle]
        pub extern "C" fn init() {
            view();
        }
        #[no_mangle]
        pub extern "C" fn render(shortcuts: i32) {
            $crate::View::render(view(), shortcuts != 0)
        }
        #[no_mangle]
        pub extern "C" fn key(code: i32, byte: i32) {
            $crate::View::key(view(), code, byte as u8)
        }
        #[no_mangle]
        pub extern "C" fn changed() {
            $crate::View::changed(view())
        }
        #[no_mangle]
        pub extern "C" fn flush() -> i32 {
            $crate::View::flush(view()) as i32
        }
    };
}

// ---- drawing ------------------------------------------------------------------

/// text in the house serif; cut with an ellipsis past `maxw`. Returns where it ended.
pub fn text(x: i32, base: i32, s: &str, maxw: i32) -> i32 {
    unsafe { sys::text(x, base, s.as_ptr(), s.len(), maxw) }
}

/// a small pixel-font label, for hints and markers (write them in capitals)
pub fn label(x: i32, base: i32, s: &str, maxw: i32) -> i32 {
    unsafe { sys::label(x, base, s.as_ptr(), s.len(), maxw) }
}

pub fn width(s: &str) -> i32 {
    unsafe { sys::width(s.as_ptr(), s.len()) }
}

pub fn rect(x: i32, y: i32, w: i32, h: i32) {
    unsafe { sys::rect(x, y, w, h) }
}

/// a 24 × 24 Pixelarticons icon by name, top left at (x, y); false if there's none by that name
pub fn icon(name: &str, x: i32, y: i32) -> bool {
    unsafe { sys::icon(name.as_ptr(), name.len(), x, y) != 0 }
}

pub fn column_width() -> i32 {
    unsafe { sys::column_width() }
}

pub fn column_height() -> i32 {
    unsafe { sys::column_height() }
}

pub fn line_height() -> i32 {
    unsafe { sys::line_height() }
}

// ---- the text-input field -------------------------------------------------------
// One per view. While it has focus the host edits it on typing, Backspace, Delete, Ctrl+W
// and Left/Right/Home/End; every other key (Enter, Esc, Up, ...) still comes to `key`.

pub fn input_set(s: &str) {
    unsafe { sys::input_set(s.as_ptr(), s.len()) }
}

pub fn input_focus(on: bool) {
    unsafe { sys::input_focus(on as i32) }
}

/// draw the field (with its cursor while focused)
pub fn input_draw(x: i32, base: i32, maxw: i32) {
    unsafe { sys::input_draw(x, base, maxw) }
}

pub fn input_get() -> String {
    let mut buf = vec![0u8; unsafe { sys::input_len() } as usize];
    unsafe { sys::input_read(buf.as_mut_ptr()) };
    String::from_utf8(buf).unwrap_or_default()
}

// ---- records ----------------------------------------------------------------------

fn take() -> Vec<u8> {
    let mut buf = vec![0u8; unsafe { sys::take_len() } as usize];
    unsafe { sys::take(buf.as_mut_ptr()) };
    buf
}

/// one record file of a type
pub struct Record {
    pub id: String,
    pub conflict: bool, // a .sync-conflict- copy: show it, the user merges by hand
    pub record: Value,  // Null if the file isn't JSON
}

/// all records of a type (the folder vault/TYPE), newest first
pub fn list(ty: &str) -> Result<Vec<Record>, Status> {
    let n = unsafe { sys::list(ty.as_ptr(), ty.len()) };
    if n < 0 {
        status(-n)?;
    }
    let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(&take()) else { return Ok(Vec::new()) };
    Ok(items
        .into_iter()
        .map(|mut e| Record {
            id: e["id"].as_str().unwrap_or_default().into(),
            conflict: e["conflict"].as_bool().unwrap_or(false),
            record: e["record"].take(),
        })
        .collect())
}

/// just the ids of a type's records, newest first: for types too big to `list` whole
/// (host API 3)
pub fn ids(ty: &str) -> Result<Vec<String>, Status> {
    let n = unsafe { sys::ids(ty.as_ptr(), ty.len()) };
    if n < 0 {
        status(-n)?;
    }
    let ids = String::from_utf8(take()).unwrap_or_default();
    Ok(ids.split('\n').filter(|i| !i.is_empty()).map(String::from).collect())
}

/// one record (Null if the file isn't JSON); `Changed` if it's gone (host API 3)
pub fn read(ty: &str, id: &str) -> Result<Value, Status> {
    let n = unsafe { sys::read(ty.as_ptr(), ty.len(), id.as_ptr(), id.len()) };
    if n < 0 {
        status(-n)?;
    }
    Ok(serde_json::from_slice(&take()).unwrap_or(Value::Null))
}

/// a record is a conflict copy if its id says so
pub fn is_conflict(id: &str) -> bool {
    id.contains(".sync-conflict-")
}

/// write a record, checked against the type's schema.json; `id` "" makes a new one.
/// Returns its id.
pub fn write(ty: &str, id: &str, record: &Value) -> Result<String, Status> {
    let json = serde_json::to_vec(record).unwrap_or_default();
    status(unsafe { sys::write(ty.as_ptr(), ty.len(), id.as_ptr(), id.len(), json.as_ptr(), json.len()) })?;
    Ok(String::from_utf8(take()).unwrap_or_default())
}

pub fn delete(ty: &str, id: &str) -> Result<(), Status> {
    status(unsafe { sys::delete(ty.as_ptr(), ty.len(), id.as_ptr(), id.len()) })
}

/// seconds since 1970, UTC
pub fn now() -> i64 {
    unsafe { sys::now() }
}

/// today as YYYY-MM-DD, UTC
pub fn today() -> String {
    let days = now().div_euclid(86400);
    let z = days + 719468; // civil_from_days (H. Hinnant)
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    alloc::format!("{y:04}-{m:02}-{d:02}")
}
