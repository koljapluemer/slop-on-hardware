//! The gallery's screens: slideshow, photo controls (delete), admin PIN pad, capture.
//!
//! Slideshow: shuffled, no repeats until every photo was shown, 15 s each. Tap a photo →
//! controls for 5 s (slideshow paused): "Delete" while the photo is less than 10 min old,
//! otherwise "Delete (admin)" → PIN pad (4321). Camera button or the home key → capture.
//! The back key always returns to the slideshow.

use crate::camera::{self, Draft};
use crate::caption;
use crate::gfx::{Canvas, Fonts, Rgb, Wt, H, W};
use crate::input::{Ev, Key};
use crate::photos::{Image, Loader};
use crate::store::{Photo, Store};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

const SLOW_SLIDE: Duration = Duration::from_secs(15);
const FAST_SLIDE: Duration = Duration::from_secs(4);
const CONTROLS: Duration = Duration::from_secs(5);
const INTERACTION_IDLE: Duration = Duration::from_secs(120);
const ADMIN_PIN: &str = "4321";

const BG: Rgb = Rgb(0, 0, 0);
const WHITE: Rgb = Rgb(245, 245, 245);
const DIM: Rgb = Rgb(160, 160, 168);
const PANEL: Rgb = Rgb(28, 30, 36);
const RED: Rgb = Rgb::hex(0xe5484d);
const ACCENT: Rgb = Rgb::hex(0x4cc9f0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Camera,
    RetryCamera,
    Shutter,
    Caption,
    Save,
    Discard,
    Next,
    SlideshowNext,
    SlideshowSpeed,
    Delete,
    AdminDelete,
    Close,
    Digit(u8),
    Backspace,
}

#[derive(Debug, PartialEq)]
pub enum Mode {
    Slideshow,
    Controls { until: Instant },
    Pin { digits: String, shake: Option<Instant> },
    Capture,
    Shooting,
    Review,
    Caption,
}

pub struct App {
    pub store: Store,
    pub photos: Vec<Photo>,
    queue: Vec<u32>,
    cur: Option<(u32, Image)>,
    next: Option<(u32, Image)>,
    pending: Option<u32>,
    broken: Vec<u32>,
    shown_at: Instant,
    last_interaction: Instant,
    pub mode: Mode,
    shot: Option<Receiver<Result<Draft, String>>>,
    cancelling_shot: bool,
    preview: Option<Image>,
    preview_inode: Option<u64>,
    preview_changed: bool,
    draft: Option<Draft>,
    caption: String,
    slide_duration: Duration,
    skip_pending: bool,
    notice: Option<&'static str>,
    buttons: Vec<(i32, i32, i32, i32, Act)>,
    fonts: Fonts,
    pub cv: Canvas,
    loader: Loader,
    rng: u64,
    pub dirty: bool,
}

impl App {
    pub fn power_message(&mut self, message: &str) {
        self.cv.clear(BG);
        self.fonts.draw_c(&mut self.cv, W as f32 / 2.0, H as f32 / 2.0,
            message, Wt::SemiBold, 41.0, WHITE);
    }

    pub fn new(store: Store, seed: u64) -> App {
        let photos = store.scan();
        crate::log(&format!("{} photos", photos.len()));
        let mut app = App {
            store,
            photos,
            queue: Vec::new(),
            cur: None,
            next: None,
            pending: None,
            broken: Vec::new(),
            shown_at: Instant::now(),
            last_interaction: Instant::now(),
            mode: Mode::Slideshow,
            shot: None,
            cancelling_shot: false,
            preview: None,
            preview_inode: None,
            preview_changed: false,
            draft: None,
            caption: String::new(),
            slide_duration: SLOW_SLIDE,
            skip_pending: false,
            notice: None,
            buttons: Vec::new(),
            fonts: Fonts::load(),
            cv: Canvas::new(),
            loader: Loader::spawn(),
            rng: seed | 1,
            dirty: true,
        };
        app.prefetch();
        app
    }

    fn rand(&mut self) -> u64 {
        // xorshift64
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    fn photo(&self, id: u32) -> Option<&Photo> {
        self.photos.iter().find(|p| p.id == id)
    }

    /// Next photo to show: from the shuffled round, refilled when empty. A new round never
    /// starts with the photo on screen.
    fn pop_queue(&mut self) -> Option<u32> {
        let cur = self.cur.as_ref().map(|c| c.0);
        let usable: Vec<u32> = self.photos.iter().map(|p| p.id).filter(|id| !self.broken.contains(id)).collect();
        if usable.is_empty() || (usable.len() == 1 && cur == Some(usable[0])) {
            return None;
        }
        loop {
            if self.queue.is_empty() {
                self.queue = usable.clone();
                for i in (1..self.queue.len()).rev() {
                    let j = (self.rand() % (i as u64 + 1)) as usize;
                    self.queue.swap(i, j);
                }
                // popped from the end: keep the current photo away from the start of the round
                let n = self.queue.len();
                if n > 1 && self.queue[n - 1] == cur.unwrap_or(0) {
                    self.queue.swap(0, n - 1);
                }
            }
            let id = self.queue.pop()?;
            if usable.contains(&id) {
                return Some(id);
            }
        }
    }

    fn prefetch(&mut self) {
        if self.next.is_some() || self.pending.is_some() {
            return;
        }
        if let Some(id) = self.pop_queue() {
            let rot = self.photo(id).map_or(0, |p| p.meta.rot);
            self.loader.request(id, self.store.image_path(id), rot);
            self.pending = Some(id);
        }
    }

    fn take_decoded(&mut self, id: u32, r: Result<Image, String>, now: Instant) {
        if self.pending == Some(id) {
            self.pending = None;
        }
        match r {
            Ok(img) if self.photo(id).is_some() => {
                if self.cur.is_none() {
                    self.cur = Some((id, img));
                    self.shown_at = now;
                    self.dirty = true;
                } else {
                    self.next = Some((id, img));
                }
            }
            Ok(_) => {} // deleted meanwhile
            Err(e) => {
                crate::log(&format!("photo {id:06}: {e}"));
                self.broken.push(id);
            }
        }
        self.prefetch();
    }

    fn advance(&mut self, now: Instant) {
        if let Some(n) = self.next.take() {
            self.cur = Some(n);
            self.skip_pending = false;
            self.shown_at = now;
            self.dirty = true;
            self.prefetch();
        }
    }

    /// Timers and finished decodes; call often.
    pub fn tick(&mut self, now: Instant) {
        let captured = self.shot.as_ref().and_then(|shot| match shot.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Disconnected) => Some(Err("camera worker stopped".into())),
            Err(TryRecvError::Empty) => None,
        });
        if let Some(result) = captured {
            self.shot = None;
            let cancelled = std::mem::take(&mut self.cancelling_shot);
            if !cancelled && matches!(self.mode, Mode::Shooting | Mode::Capture) {
                self.preview = None;
                match result {
                    Ok(draft) => {
                        self.draft = Some(draft);
                        self.caption.clear();
                        self.mode = Mode::Review;
                        self.last_interaction = now;
                    }
                    Err(e) => {
                        crate::log(&format!("capture: {e}"));
                        self.notice = Some("Camera failed");
                        self.mode = Mode::Capture;
                    }
                }
                self.dirty = true;
            }
        }
        while let Some((id, r)) = self.loader.poll() {
            self.take_decoded(id, r, now);
        }
        match &self.mode {
            Mode::Slideshow if self.skip_pending || now.duration_since(self.shown_at) >= self.slide_duration => self.advance(now),
            Mode::Controls { until } if now >= *until => self.close(now),
            Mode::Capture | Mode::Review | Mode::Caption | Mode::Pin { .. }
                if now.duration_since(self.last_interaction) >= INTERACTION_IDLE => self.close(now),
            Mode::Caption => self.dirty = true, // LVGL drives the caret and touch animations.
            Mode::Pin { shake: Some(t), .. } => {
                if now.duration_since(*t) > Duration::from_millis(450) {
                    if let Mode::Pin { shake, .. } = &mut self.mode {
                        *shake = None;
                    }
                }
                self.dirty = true; // animate
            }
            _ => {}
        }
        if self.mode == Mode::Capture && self.notice.is_none() && !self.cancelling_shot {
            if self.shot.is_none() {
                self.preview_inode = None;
                match camera::start() {
                    Ok(shot) => self.shot = Some(shot),
                    Err(e) => {
                        crate::log(&format!("start camera: {e}"));
                        self.notice = Some("Camera unavailable");
                        self.dirty = true;
                    }
                }
            }
            if let Some(frame) = camera::preview(&mut self.preview_inode) {
                self.dirty |= self.preview.is_none();
                self.preview = Some(frame);
                self.preview_changed = true;
            }
        }
    }

    pub fn viewfinder(&self) -> Option<&Image> {
        self.preview.as_ref().filter(|_| matches!(self.mode, Mode::Capture | Mode::Shooting))
    }

    pub fn input_timeout_ms(&self) -> i32 {
        if self.mode == Mode::Capture && self.shot.is_some() { 12 } else { 100 }
    }

    pub fn preview_changed(&mut self) -> bool {
        std::mem::take(&mut self.preview_changed)
    }

    fn close(&mut self, now: Instant) {
        if self.shot.is_some() {
            self.cancelling_shot = true;
            camera::cancel();
        }
        self.preview = None;
        self.draft = None;
        self.notice = None;
        self.mode = Mode::Slideshow;
        self.skip_pending = false;
        self.shown_at = now; // the photo gets a full slot after the pause
        self.dirty = true;
    }

    fn hit(&self, x: i32, y: i32) -> Option<Act> {
        self.buttons.iter().find(|b| x >= b.0 && x < b.0 + b.2 && y >= b.1 && y < b.1 + b.3).map(|b| b.4)
    }

    pub fn event(&mut self, ev: Ev, now: Instant, unix: i64) {
        match ev {
            Ev::Key(Key::Back) => match self.mode {
                Mode::Caption => self.act(Act::Caption, now, unix),
                _ => self.close(now),
            },
            Ev::Key(Key::Home) => self.act(Act::Camera, now, unix),
            Ev::Down(x, y) | Ev::Move(x, y) | Ev::Up(x, y) if self.mode == Mode::Caption => {
                self.last_interaction = now;
                self.dirty = true;
                if caption::touch(x, y, !matches!(ev, Ev::Up(..))) {
                    self.act(Act::Caption, now, unix);
                }
            }
            Ev::Up(x, y) => match self.hit(x, y) {
                Some(a) => self.act(a, now, unix),
                None => match self.mode {
                    Mode::Slideshow if self.cur.is_some() => {
                        self.mode = Mode::Controls { until: now + CONTROLS };
                        self.dirty = true;
                    }
                    Mode::Controls { .. } => self.close(now),
                    _ => {}
                },
            },
            _ => {}
        }
    }

    pub fn act(&mut self, a: Act, now: Instant, unix: i64) {
        self.last_interaction = now;
        self.dirty = true;
        match a {
            Act::Camera if matches!(self.mode, Mode::Slideshow | Mode::Controls { .. } | Mode::Pin { .. }) => {
                self.notice = None;
                self.mode = Mode::Capture;
            }
            Act::Camera => {}
            Act::RetryCamera => self.notice = None,
            Act::Shutter => {
                if let Err(e) = camera::shutter() {
                    crate::log(&format!("shutter: {e}"));
                    self.notice = Some("Shutter unavailable");
                    self.preview = None;
                } else {
                    self.mode = Mode::Shooting;
                }
            }
            Act::Caption => {
                if self.mode == Mode::Caption {
                    self.caption = caption::text();
                    self.mode = Mode::Review;
                } else {
                    caption::open(&self.caption);
                    self.mode = Mode::Caption;
                }
            }
            Act::SlideshowNext => {
                self.skip_pending = self.photos.len() > 1;
                self.advance(now);
            }
            Act::SlideshowSpeed => {
                self.slide_duration = if self.slide_duration == SLOW_SLIDE { FAST_SLIDE } else { SLOW_SLIDE };
                self.shown_at = now;
            }
            Act::Save => self.save_draft(now),
            Act::Discard => {
                self.draft = None;
                self.notice = None;
                self.mode = Mode::Capture;
            }
            Act::Next => {
                self.notice = None;
                self.advance(now);
                self.mode = Mode::Controls { until: now + CONTROLS };
            }
            Act::Close => self.close(now),
            Act::Delete => {
                let ok = self.cur.as_ref().and_then(|c| self.photo(c.0)).is_some_and(|p| p.freely_deletable(unix));
                if ok {
                    self.delete_current(now);
                } else {
                    // the 10 minutes ran out while the controls were open
                    self.mode = Mode::Pin { digits: String::new(), shake: None };
                }
            }
            Act::AdminDelete => self.mode = Mode::Pin { digits: String::new(), shake: None },
            Act::Digit(d) => {
                if let Mode::Pin { digits, shake } = &mut self.mode {
                    if digits.len() < ADMIN_PIN.len() {
                        digits.push((b'0' + d) as char);
                    }
                    if digits.len() == ADMIN_PIN.len() {
                        if digits == ADMIN_PIN {
                            self.delete_current(now);
                        } else {
                            digits.clear();
                            *shake = Some(now);
                        }
                    }
                }
            }
            Act::Backspace => {
                if let Mode::Pin { digits, .. } = &mut self.mode {
                    digits.pop();
                }
            }
        }
    }

    fn delete_current(&mut self, now: Instant) {
        let Some(id) = self.cur.as_ref().map(|(id, _)| *id) else { return };
        match self.store.delete(id) {
            Ok(()) => crate::log(&format!("deleted {id:06}")),
            Err(e) => {
                crate::log(&format!("delete {id:06}: {e}"));
                self.mode = Mode::Controls { until: now + CONTROLS };
                self.notice = Some("Could not delete photo");
                return;
            }
        }
        self.cur = None;
        self.photos.retain(|p| p.id != id);
        if self.next.as_ref().is_some_and(|n| n.0 == id) {
            self.next = None;
        }
        self.close(now);
        self.advance(now);
        self.prefetch();
    }

    fn save_draft(&mut self, now: Instant) {
        let Some(draft) = &self.draft else { return };
        let p = match self.store.save(&draft.jpeg, draft.taken_at, &self.caption, draft.rotation) {
            Ok(p) => p,
            Err(e) => {
                crate::log(&format!("save photo: {e}"));
                self.notice = Some("Could not save photo. Try again.");
                return;
            }
        };
        let draft = self.draft.take().unwrap();
        let id = p.id;
        self.photos.push(p);
        self.cur = Some((id, draft.image));
        self.close(now);
        self.prefetch();
    }

    // ---- drawing ------------------------------------------------------------
    pub fn render(&mut self, unix: i64, now: Instant) {
        self.buttons.clear();
        if self.mode == Mode::Caption {
            caption::draw(&mut self.cv);
            self.dirty = false;
            return;
        }
        self.cv.clear(BG);
        if matches!(self.mode, Mode::Slideshow | Mode::Controls { .. } | Mode::Pin { .. }) {
            self.draw_photo();
        }
        match &self.mode {
            Mode::Slideshow => self.draw_slideshow_tools(),
            Mode::Controls { .. } => self.draw_controls(unix),
            Mode::Pin { digits, shake } => {
                let (n, dx) = (digits.len(), shake.map_or(0.0, |t| {
                    let e = now.duration_since(t).as_secs_f32();
                    (e * 60.0).sin() * 18.0 * (1.0 - e / 0.45).max(0.0)
                }));
                self.draw_pin(n, dx as i32);
            }
            Mode::Capture | Mode::Shooting => self.draw_capture(),
            Mode::Review => self.draw_review(),
            Mode::Caption => {}
        }
        self.dirty = false;
    }

    fn draw_photo(&mut self) {
        let Some((id, img)) = &self.cur else {
            if self.photos.is_empty() {
                self.fonts.draw_c(&mut self.cv, W as f32 / 2.0, H as f32 / 2.0 - 20.0, "No photos yet", Wt::Bold, 52.0, WHITE);
                self.fonts.draw_c(&mut self.cv, W as f32 / 2.0, H as f32 / 2.0 + 40.0,
                    "Tap the camera to add your project", Wt::Regular, 30.0, DIM);
            }
            return;
        };
        draw_image(&mut self.cv, img);
        let Some(meta) = self.photos.iter().find(|p| p.id == *id).map(|p| p.meta.clone()) else { return };
        // bottom gradient for caption and timestamp
        let g0 = H - 300;
        for y in g0..H {
            let a = ((y - g0) as f32 / 300.0).powf(1.4) * 0.85;
            for x in 0..W {
                self.cv.put(x, y, BG, a);
            }
        }
        let max_w = (W - 60 - 130) as f32;
        let lines = self.fonts.wrap(&meta.caption, Wt::SemiBold, 36.0, max_w);
        let mut base = H as f32 - 70.0 - (lines.len().saturating_sub(1)) as f32 * 46.0;
        for l in &lines {
            self.fonts.draw(&mut self.cv, 30.0, base, l, Wt::SemiBold, 36.0, WHITE);
            base += 46.0;
        }
        if let Some(ts) = format_time(meta.t) {
            self.fonts.draw_a(&mut self.cv, 30.0, H as f32 - 28.0, &ts, Wt::Regular, 18.0, WHITE, 0.6);
        }
    }

    fn draw_slideshow_tools(&mut self) {
        let cy = 72;
        let fast = self.slide_duration == FAST_SLIDE;
        let (speed, next, camera) = (453, 545, 637);
        for (x, fill, act) in [
            (speed, if fast { Rgb(20, 98, 126) } else { PANEL }, Act::SlideshowSpeed),
            (next, PANEL, Act::SlideshowNext),
            (camera, PANEL, Act::Camera),
        ] {
            self.cv.rrect(x - 43, cy - 43, 86, 86, 26.0, fill);
            self.buttons.push((x - 43, cy - 43, 86, 86, act));
        }

        // A clock with motion strokes indicates the active fast interval.
        let clock = if fast { speed + 7 } else { speed };
        let face = if fast { Rgb(20, 98, 126) } else { PANEL };
        self.cv.circle(clock as f32, cy as f32, 22.0, WHITE);
        self.cv.circle(clock as f32, cy as f32, 17.0, face);
        self.cv.rrect(clock - 2, cy - 12, 4, 14, 2.0, WHITE);
        self.cv.rrect(clock - 1, cy - 2, 10, 4, 2.0, WHITE);
        if fast {
            self.cv.rrect(speed - 30, cy - 10, 12, 4, 2.0, WHITE);
            self.cv.rrect(speed - 34, cy + 2, 16, 4, 2.0, WHITE);
        }

        // Skip-forward is a play triangle followed by a stop bar.
        for dx in 0..28 {
            let half = 17 * (28 - dx) / 28;
            self.cv.rect(next - 20 + dx, cy - half, 1, 2 * half + 1, WHITE);
        }
        self.cv.rrect(next + 13, cy - 17, 7, 34, 3.0, WHITE);

        self.cv.rrect(camera - 22, cy - 14, 44, 32, 6.0, WHITE);
        self.cv.rrect(camera - 8, cy - 21, 16, 9, 3.0, WHITE);
        self.cv.circle(camera as f32, (cy + 2) as f32, 10.0, PANEL);
        self.cv.circle(camera as f32, (cy + 2) as f32, 6.0, WHITE);
    }

    fn button(&mut self, x: i32, y: i32, w: i32, h: i32, label: &str, fill: Rgb, act: Act) {
        self.cv.rrect(x, y, w, h, 22.0, fill);
        self.fonts.draw_c(&mut self.cv, (x + w / 2) as f32, (y + h / 2 + 12) as f32, label, Wt::SemiBold, 34.0, WHITE);
        self.buttons.push((x, y, w, h, act));
    }

    fn draw_controls(&mut self, unix: i64) {
        let Some(p) = self.cur.as_ref().and_then(|c| self.photo(c.0)).cloned() else { return };
        let (y, h) = (H - 330, 300);
        self.cv.rrect(20, y, W - 40, h, 28.0, PANEL);
        let info = match format_time(p.meta.t) {
            Some(t) => format!("Photo {} · {t}", p.id),
            None => format!("Photo {}", p.id),
        };
        self.fonts.draw(&mut self.cv, 50.0, (y + 60) as f32, self.notice.unwrap_or(&info), Wt::Regular, 28.0, DIM);
        let bw = 200;
        if p.freely_deletable(unix) {
            self.button(50, y + 110, bw, 120, "Delete", RED, Act::Delete);
        } else {
            self.button(50, y + 110, bw, 120, "Delete…", Rgb(70, 40, 44), Act::AdminDelete);
        }
        if self.photos.len() > 1 {
            self.button(260, y + 110, bw, 120, "Next", Rgb(60, 62, 70), Act::Next);
        }
        self.button(470, y + 110, bw, 120, "Close", Rgb(60, 62, 70), Act::Close);
    }

    fn draw_pin(&mut self, entered: usize, dx: i32) {
        for px in self.cv.px.iter_mut() {
            *px = px.mix(BG, 0.8);
        }
        self.fonts.draw_c(&mut self.cv, W as f32 / 2.0, 230.0, "Admin PIN", Wt::Bold, 48.0, WHITE);
        self.fonts.draw_c(&mut self.cv, W as f32 / 2.0, 285.0, "to delete this photo", Wt::Regular, 30.0, DIM);
        for i in 0..4 {
            let cx = (W / 2 - 105 + i * 70 + dx) as f32;
            self.cv.circle(cx, 370.0, 18.0, if (i as usize) < entered { ACCENT } else { Rgb(70, 72, 80) });
        }
        let (kw, kh, gap) = (180, 140, 24);
        let x0 = (W - 3 * kw - 2 * gap) / 2;
        let y0 = 470;
        let keys: [(&str, Act); 12] = [
            ("1", Act::Digit(1)), ("2", Act::Digit(2)), ("3", Act::Digit(3)),
            ("4", Act::Digit(4)), ("5", Act::Digit(5)), ("6", Act::Digit(6)),
            ("7", Act::Digit(7)), ("8", Act::Digit(8)), ("9", Act::Digit(9)),
            ("Cancel", Act::Close), ("0", Act::Digit(0)), ("Del", Act::Backspace),
        ];
        for (i, (label, act)) in keys.iter().enumerate() {
            let (c, r) = (i as i32 % 3, i as i32 / 3);
            let (x, y) = (x0 + c * (kw + gap), y0 + r * (kh + gap));
            let fill = if matches!(act, Act::Digit(_)) { Rgb(50, 52, 60) } else { PANEL };
            self.cv.rrect(x, y, kw, kh, 26.0, fill);
            let px = if label.len() == 1 { 56.0 } else { 34.0 };
            self.fonts.draw_c(&mut self.cv, (x + kw / 2) as f32, (y + kh / 2) as f32 + px * 0.36, label, Wt::SemiBold, px, WHITE);
            self.buttons.push((x, y, kw, kh, *act));
        }
    }

    fn draw_capture(&mut self) {
        if self.mode == Mode::Shooting {
            self.fonts.draw_c(&mut self.cv, 360.0, 1128.0, "Hold still…", Wt::Bold, 44.0, WHITE);
            return;
        }
        if let Some(notice) = self.notice {
            self.fonts.draw_c(&mut self.cv, 360.0, 570.0, notice, Wt::SemiBold, 42.0, WHITE);
            self.button(360, 1050, 320, 130, "Retry", Rgb(20, 98, 126), Act::RetryCamera);
        } else if self.preview.is_some() {
            self.button(360, 1050, 320, 130, "Take photo", Rgb(20, 98, 126), Act::Shutter);
        } else {
            self.fonts.draw_c(&mut self.cv, 360.0, 570.0, "Starting camera…", Wt::SemiBold, 42.0, WHITE);
        }
        self.button(40, 1050, 290, 130, "Back", PANEL, Act::Close);
    }

    fn draw_review(&mut self) {
        if let Some(draft) = &self.draft {
            draw_image(&mut self.cv, &draft.image);
        }
        self.cv.rrect(20, 945, W - 40, 315, 25.0, PANEL);
        let lines = self.fonts.wrap(self.caption.trim(), Wt::SemiBold, 28.0, 600.0);
        for (i, line) in lines.iter().enumerate() {
            self.fonts.draw(&mut self.cv, 48.0, 994.0 + i as f32 * 33.0, line, Wt::SemiBold, 28.0, WHITE);
        }
        if let Some(note) = self.notice {
            self.fonts.draw(&mut self.cv, 48.0, 1115.0, note, Wt::Regular, 26.0, WHITE);
        }
        self.button(40, 1140, 172, 92, "Discard", Rgb(116, 49, 53), Act::Discard);
        self.button(224, 1140, 234, 92, "Caption", Rgb(60, 62, 70), Act::Caption);
        self.button(470, 1140, 210, 92, "Save", Rgb(20, 98, 126), Act::Save);
    }

}

fn draw_image(cv: &mut Canvas, img: &Image) {
    let (ox, oy) = ((W - img.w) / 2, (H - img.h) / 2);
    for (y, row) in img.px.chunks_exact(img.w as usize).enumerate() {
        let start = (oy as usize + y) * W as usize + ox as usize;
        cv.px[start..start + row.len()].copy_from_slice(row);
    }
}

// ---- local time (Europe/Berlin: CET/CEST, EU DST rule), from the J2's app.rs ----------
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Unix time of the last Sunday of `month`, 01:00 UTC.
fn last_sunday_0100(year: i64, month: i64) -> i64 {
    let last = days_from_civil(year, month + 1, 1) - 1;
    let weekday = (last + 4).rem_euclid(7); // 0 = Sunday
    (last - weekday) * 86_400 + 3_600
}

fn utc_offset(t: i64) -> i64 {
    let (y, _, _) = civil_from_days(t.div_euclid(86_400));
    if t >= last_sunday_0100(y, 3) && t < last_sunday_0100(y, 10) { 7_200 } else { 3_600 }
}

/// "9.12.2026 14:32" in Berlin time; None if the clock was obviously unset (before 2025).
pub fn format_time(t: i64) -> Option<String> {
    let l = t + utc_offset(t);
    let (y, m, d) = civil_from_days(l.div_euclid(86_400));
    if y < 2025 {
        return None;
    }
    let s = l.rem_euclid(86_400);
    Some(format!("{d}.{m}.{y} {:02}:{:02}", s / 3600, s % 3600 / 60))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::photos::fit;
    use crate::store::temp_dir;

    const NOW: i64 = 1_796_842_800; // 2026-12-09 19:00 UTC

    #[test]
    fn time_format() {
        assert_eq!(format_time(NOW).as_deref(), Some("9.12.2026 20:00"));
        assert_eq!(format_time(1_782_918_000).as_deref(), Some("1.7.2026 17:00")); // CEST
        assert_eq!(format_time(1_294_193_351), None); // the RTC's 2011 default
    }

    fn app_with(n: usize, name: &str) -> App {
        let st = Store::open(temp_dir(name));
        for i in 0..n {
            st.save(b"not a jpeg", NOW - 86_400 * i as i64, "", 0).unwrap();
        }
        App::new(st, 42)
    }

    #[test]
    fn shuffle_shows_every_photo_once_per_round() {
        let mut app = app_with(5, "shuffle");
        app.queue.clear(); // App::new already took one for the first prefetch
        let mut seen = Vec::new();
        for _ in 0..5 {
            seen.push(app.pop_queue().unwrap());
        }
        seen.sort();
        assert_eq!(seen, vec![1, 2, 3, 4, 5]);
        let _ = std::fs::remove_dir_all(&app.store.dir);
    }

    #[test]
    fn pin_flow() {
        let mut app = app_with(1, "pin");
        let t = Instant::now();
        app.cur = Some((1, fit(&[0, 0, 0], 1, 1, 3, 0)));
        app.mode = Mode::Pin { digits: String::new(), shake: None };
        for d in [1, 2, 3, 4] {
            app.act(Act::Digit(d), t, NOW);
        }
        assert!(matches!(app.mode, Mode::Pin { ref digits, shake: Some(_) } if digits.is_empty()));
        assert_eq!(app.photos.len(), 1);
        for d in [4, 3, 2, 1] {
            app.act(Act::Digit(d), t, NOW);
        }
        assert_eq!(app.mode, Mode::Slideshow);
        assert!(app.photos.is_empty());
        assert!(app.store.dir.join("deleted/000001.jpg").exists());
        let _ = std::fs::remove_dir_all(&app.store.dir);
    }

    #[test]
    fn recent_delete_needs_no_pin() {
        let mut app = app_with(0, "recent");
        let p = app.store.save(b"x", NOW - 60, "fresh", 0).unwrap();
        app.photos.push(p);
        let t = Instant::now();
        app.cur = Some((1, fit(&[0, 0, 0], 1, 1, 3, 0)));
        app.act(Act::Delete, t, NOW);
        assert!(app.photos.is_empty());
        // too late: the same button asks for the PIN instead
        let p = app.store.save(b"x", NOW - 700, "old", 0).unwrap();
        app.photos.push(p.clone());
        app.cur = Some((p.id, fit(&[0, 0, 0], 1, 1, 3, 0)));
        app.act(Act::Delete, t, NOW);
        assert!(matches!(app.mode, Mode::Pin { .. }));
        let _ = std::fs::remove_dir_all(&app.store.dir);
    }

    #[test]
    fn captioned_capture_is_shown_immediately_and_keeps_shutter_time() {
        let mut app = app_with(0, "capture");
        let now = Instant::now();
        app.event(Ev::Key(Key::Home), now, NOW);
        assert_eq!(app.mode, Mode::Capture);
        let (ready, shot) = std::sync::mpsc::channel();
        app.mode = Mode::Shooting;
        app.shot = Some(shot);
        ready.send(Ok(Draft {
            jpeg: b"test jpeg".to_vec(),
            image: fit(&[0, 0, 0], 1, 1, 3, 0),
            rotation: 270,
            taken_at: NOW - 25,
        })).ok().unwrap();
        app.tick(now);
        assert_eq!(app.mode, Mode::Review);
        app.act(Act::Caption, now, NOW);
        app.render(NOW, now);
        let tap = |app: &mut App, x, y| {
            app.event(Ev::Down(x, y), now, NOW);
            app.event(Ev::Up(x, y), now, NOW);
        };
        for _ in 0..=crate::store::MAX_CAPTION {
            tap(&mut app, 681, 900);
        }
        assert_eq!(caption::text(), "ä".repeat(crate::store::MAX_CAPTION));
        tap(&mut app, 158, 1180); // Left
        tap(&mut app, 656, 1040); // Backspace
        tap(&mut app, 355, 770); // Z
        app.event(Ev::Key(Key::Back), now, NOW);
        assert_eq!(app.mode, Mode::Review);
        app.act(Act::Save, now, NOW);
        assert_eq!(app.mode, Mode::Slideshow);
        let saved = app.store.scan().pop().unwrap();
        assert_eq!(app.cur.as_ref().map(|(id, _)| *id), Some(saved.id));
        assert_eq!(saved.meta.caption, format!("{}zä", "ä".repeat(crate::store::MAX_CAPTION - 2)));
        assert_eq!(saved.meta.t, NOW - 25);
        assert_eq!(saved.meta.rot, 270);
        let _ = std::fs::remove_dir_all(&app.store.dir);
    }

    #[test]
    fn slideshow_toolbar_skips_and_changes_the_interval() {
        let mut app = app_with(3, "toolbar");
        let t = Instant::now();
        let image = || fit(&[0, 0, 0], 1, 1, 3, 0);
        app.cur = Some((1, image()));
        app.next = Some((2, image()));
        app.act(Act::SlideshowNext, t, NOW);
        assert_eq!(app.cur.as_ref().map(|(id, _)| *id), Some(2));
        assert_eq!(app.mode, Mode::Slideshow);

        app.next = Some((3, image()));
        app.act(Act::SlideshowSpeed, t, NOW);
        app.tick(t + Duration::from_secs(3));
        assert_eq!(app.cur.as_ref().map(|(id, _)| *id), Some(2));
        app.tick(t + Duration::from_secs(4));
        assert_eq!(app.cur.as_ref().map(|(id, _)| *id), Some(3));
        app.act(Act::SlideshowSpeed, t + Duration::from_secs(4), NOW);
        assert_eq!(app.slide_duration, SLOW_SLIDE);
        let _ = std::fs::remove_dir_all(&app.store.dir);
    }

    /// Renders every screen to /tmp/gallery-previews/*.ppm (host only, for a look before flashing).
    #[test]
    #[ignore]
    fn previews() {
        let out = std::path::Path::new("/tmp/gallery-previews");
        let _ = std::fs::create_dir_all(out);
        let dump = |app: &mut App, name: &str| {
            app.render(NOW, Instant::now());
            let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
            for p in &app.cv.px {
                ppm.extend_from_slice(&[p.0, p.1, p.2]);
            }
            std::fs::write(out.join(format!("{name}.ppm")), ppm).unwrap();
        };
        // a synthetic landscape "photo" 1600×1200 shown rotated to portrait
        let (sw, sh) = (1600usize, 1200usize);
        let mut src = Vec::with_capacity(sw * sh * 3);
        for y in 0..sh {
            for x in 0..sw {
                src.extend_from_slice(&[(x * 255 / sw) as u8, (y * 255 / sh) as u8, 140]);
            }
        }
        let mut app = app_with(0, "previews");
        dump(&mut app, "0-empty");
        let p = app.store.save(b"x", NOW - 120, "Laser-cut lamp shade from birch plywood, v3 – finally no warping!", 90).unwrap();
        app.photos.push(p);
        app.cur = Some((1, fit(&src, sw, sh, 3, 90)));
        dump(&mut app, "1-slideshow");
        app.mode = Mode::Controls { until: Instant::now() + CONTROLS };
        dump(&mut app, "2-controls-recent");
        app.photos[0].meta.t = NOW - 86_400;
        dump(&mut app, "3-controls-old");
        app.mode = Mode::Pin { digits: "43".into(), shake: None };
        dump(&mut app, "4-pin");
        app.mode = Mode::Capture;
        app.preview = Some(fit(&src, sw, sh, 3, 90));
        dump(&mut app, "5-capture");
        app.draft = Some(Draft { jpeg: Vec::new(), image: fit(&src, sw, sh, 3, 90), taken_at: NOW, rotation: 90 });
        app.caption = "Laser-cut birch plywood lamp shade".into();
        app.mode = Mode::Review;
        dump(&mut app, "6-review");
        app.act(Act::Caption, Instant::now(), NOW);
        dump(&mut app, "7-caption");
        let _ = std::fs::remove_dir_all(&app.store.dir);
    }
}
