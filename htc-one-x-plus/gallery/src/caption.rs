//! LVGL owns the caption editor and draws into the same RGB canvas as the gallery.
use crate::gfx::Canvas;
use crate::store::MAX_CAPTION;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

static FONT: &[u8] = include_bytes!("../assets/fonts/NotoSans-Regular.ttf");

unsafe extern "C" {
    fn gallery_caption_open(text: *const c_char, limit: i32, font: *const u8, font_size: usize);
    fn gallery_caption_touch(x: i32, y: i32, pressed: bool) -> bool;
    fn gallery_caption_draw(pixels: *mut u8);
    fn gallery_caption_text() -> *const c_char;
}

pub fn open(text: &str) {
    let text = CString::new(text).expect("caption contains no NUL");
    unsafe { gallery_caption_open(text.as_ptr(), MAX_CAPTION as i32, FONT.as_ptr(), FONT.len()) };
}

pub fn touch(x: i32, y: i32, pressed: bool) -> bool {
    unsafe { gallery_caption_touch(x, y, pressed) }
}

pub fn draw(canvas: &mut Canvas) {
    unsafe { gallery_caption_draw(canvas.px.as_mut_ptr().cast()) };
}

pub fn text() -> String {
    unsafe { CStr::from_ptr(gallery_caption_text()) }.to_string_lossy().into_owned()
}
