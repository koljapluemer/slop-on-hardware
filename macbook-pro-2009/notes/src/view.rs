//! Views: what the host shows in the text column, one at a time, and the rail of their icons
//! at the left edge. The editor is the first view; there is no fixed number of them.

use super::*;
use std::time::Duration;

pub(super) type Icon = [u8; 576];

pub(super) const NOTES_ICON: &Icon = include_bytes!("../assets/notes.mask");

/// every Pixelarticons icon, 1 bit per pixel, in the order of `ICON_NAMES` (svg2pack.py)
static ICON_BITS: &[u8] = include_bytes!("../assets/icons.bin");
static ICON_NAMES: &str = include_str!("../assets/icons.names");

/// a Pixelarticons icon by its name, e.g. "checkbox"
pub(super) fn icon_by_name(name: &str) -> Option<Icon> {
    // the names are sorted bytewise, so the lines can be searched in halves
    let names: Vec<&str> = ICON_NAMES.lines().collect();
    let k = names.binary_search(&name).ok()?;
    let bits = ICON_BITS.get(k * 72..k * 72 + 72)?;
    let mut icon = [0; 576];
    for (i, px) in icon.iter_mut().enumerate() {
        if bits[i / 8] & (128 >> (i % 8)) != 0 {
            *px = 255;
        }
    }
    Some(icon)
}

pub(super) trait View {
    fn icon(&self) -> &Icon;
    fn render(&mut self, cv: &mut Canvas, shortcuts: bool);
    fn key(&mut self, cv: &mut Canvas, k: Key);
    /// something in the vault changed; true if the screen needs redrawing
    fn on_disk_change(&mut self) -> bool {
        false
    }
    /// ms until `on_timeout` is due, -1 for never
    fn timeout(&self, _idle: Duration) -> i32 {
        -1
    }
    fn on_timeout(&mut self) {}
    /// save pending work before the view is left; false if that failed and we should stay
    fn flush(&mut self) -> bool {
        true
    }
    /// the view stopped (a vibe-coded one trapped or ran out of fuel): why, once
    fn take_failure(&mut self) -> Option<String> {
        None
    }
    /// the vault the views read changed (owner ↔ demo)
    fn set_vault(&mut self, _vault: &Path) {}
}

impl View for Ed {
    fn icon(&self) -> &Icon {
        NOTES_ICON
    }

    fn render(&mut self, cv: &mut Canvas, shortcuts: bool) {
        Ed::render(self, cv, shortcuts);
    }

    fn key(&mut self, cv: &mut Canvas, k: Key) {
        self.handle_key(cv, k);
    }

    fn on_disk_change(&mut self) -> bool {
        Ed::on_disk_change(self)
    }

    /// autosave a second after the last key
    fn timeout(&self, idle: Duration) -> i32 {
        if self.dirty && self.path.is_some() {
            Duration::from_secs(1).saturating_sub(idle).as_millis() as i32
        } else {
            -1
        }
    }

    fn on_timeout(&mut self) {
        self.save();
        if self.in_list && !self.dirty {
            self.rescan(None);
        }
    }

    fn flush(&mut self) -> bool {
        self.flush_note()
    }
}

const RAIL_X: i32 = 32;
const RAIL_STEP: i32 = 56;

/// the icons of all views, top to bottom; scrolls when they don't fit
#[derive(Default)]
pub(super) struct Rail {
    scroll: usize,
}

impl Rail {
    pub(super) fn draw(&mut self, cv: &mut Canvas, icons: &[&Icon], current: usize, digits: bool) {
        let rows = ((cv.h - 2 * cv.top) / RAIL_STEP).max(1) as usize;
        self.scroll = self.scroll.min(current).max((current + 1).saturating_sub(rows));
        self.scroll = self.scroll.min(icons.len().saturating_sub(rows));
        let end = icons.len().min(self.scroll + rows);
        for (k, icon) in icons.iter().enumerate().take(end).skip(self.scroll) {
            let y = cv.top + (k - self.scroll) as i32 * RAIL_STEP;
            cv.icon(icon, RAIL_X, y);
            if k == current {
                let (x0, y0, s) = (RAIL_X - 6, y - 6, 36);
                cv.fill(x0, y0, s, 2, FG);
                cv.fill(x0, y0 + s - 2, s, 2, FG);
                cv.fill(x0, y0, 2, s, FG);
                cv.fill(x0 + s - 2, y0, 2, s, FG);
            }
            if digits && k < 10 {
                cv.label(&((k + 1) % 10).to_string(), RAIL_X + 36, y + 21, 20);
            }
        }
        // more icons above or below: a small triangle pointing that way
        let mid = RAIL_X + 12;
        for r in 0..5 {
            if self.scroll > 0 {
                cv.fill(mid - r, cv.top - 22 + r, 2 * r + 1, 1, FG);
            }
            if end < icons.len() {
                let y = cv.top + (end - self.scroll) as i32 * RAIL_STEP - 18;
                cv.fill(mid - r, y + 4 - r, 2 * r + 1, 1, FG);
            }
        }
    }
}
