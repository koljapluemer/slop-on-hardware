//! The host: PIN prompt, demo mode, the settings page, and the views with their rail.

use super::*;
use super::view::{Rail, View};
use super::wasm::WasmView;
use argon2::Argon2;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

const PIN_FILE: &str = ".notes-pin";
const VERSION: &[u8] = b"notes-pin-v1\n";
const RETRY_DELAY: Duration = Duration::from_secs(10);

struct Verifier {
    salt: [u8; 16],
    hash: [u8; 32],
}

impl Verifier {
    fn load(path: &Path) -> io::Result<Option<Self>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let body = bytes
            .strip_prefix(VERSION)
            .filter(|body| body.len() == 48)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid PIN file"))?;
        Ok(Some(Self {
            salt: body[..16].try_into().unwrap(),
            hash: body[16..].try_into().unwrap(),
        }))
    }

    fn hash(pin: &[u8], salt: &[u8; 16]) -> io::Result<[u8; 32]> {
        // Keep v1's parameters stable across Argon2 library upgrades.
        let params = argon2::Params::new(19 * 1024, 2, 1, Some(32)).unwrap();
        let kdf = Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut hash = [0; 32];
        kdf.hash_password_into(pin, salt, &mut hash)
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok(hash)
    }

    fn create(path: &Path, pin: &[u8]) -> io::Result<Self> {
        let mut salt = [0; 16];
        getrandom::fill(&mut salt).map_err(|e| io::Error::other(e.to_string()))?;
        let hash = Self::hash(pin, &salt)?;
        let mut bytes = VERSION.to_vec();
        bytes.extend_from_slice(&salt);
        bytes.extend_from_slice(&hash);
        write_atomic(path, &bytes)?;
        Ok(Self { salt, hash })
    }

    fn matches(&self, pin: &[u8]) -> io::Result<bool> {
        Ok(bool::from(Self::hash(pin, &self.salt)?.ct_eq(&self.hash)))
    }
}

enum Prompt {
    Set,
    Confirm([u8; 4]),
    Unlock,
    Error,
}

pub(super) struct Session {
    pub(super) cv: Canvas,
    pub(super) ed: Ed, // the first view: demo mode and the PIN act on its notebook
    others: Vec<Box<dyn View>>, // built-in views
    views_dir: Option<PathBuf>, // where vibe-coded views arrive (Syncthing folder "views")
    wasm: Vec<WasmView>,        // those views, in rail order
    vino: libc::c_int,          // inotify on views_dir and each view's folder
    current: usize,
    rail: Rail,
    owner: Option<PathBuf>,
    demo: Option<tempfile::TempDir>,
    verifier: Option<Verifier>,
    prompt: Option<Prompt>,
    digits: [u8; 4],
    len: usize,
    message: &'static str,
    failures: u8,
    retry_at: Option<Instant>,
    ino: libc::c_int,
    settings: Option<wifi::Wifi>,
}

impl Session {
    pub(super) fn new(w: i32, h: i32, owner: Option<PathBuf>, views_dir: Option<PathBuf>) -> Self {
        let cv = Canvas::new(w, h);
        let vino = views_dir.as_deref().map_or(-1, watch);
        let mut session = Self {
            ed: Ed::new(&cv),
            cv,
            others: Vec::new(),
            views_dir,
            wasm: Vec::new(),
            vino,
            current: 0,
            rail: Rail::default(),
            owner,
            demo: None,
            verifier: None,
            prompt: None,
            digits: [0; 4],
            len: 0,
            message: "",
            failures: 0,
            retry_at: None,
            ino: -1,
            settings: None,
        };
        if let Some(dir) = &session.owner {
            session.prompt = Some(match Verifier::load(&dir.join(PIN_FILE)) {
                Ok(Some(verifier)) => {
                    session.verifier = Some(verifier);
                    Prompt::Unlock
                }
                Ok(None) => Prompt::Set,
                Err(_) => Prompt::Error,
            });
        } else {
            session.ed.notice = Some("No storage found. Notes here are temporary.".into());
        }
        session
    }

    fn switch(&mut self, dir: PathBuf) {
        self.close_watch();
        self.ino = watch(&dir);
        // Keep the framebuffer and font caches when replacing the editor state.
        self.ed.reset_notebook(dir);
        self.current = 0;
        if let Some(vault) = self.vault() {
            self.watch_vault();
            for v in &mut self.wasm {
                v.set_vault(&vault);
            }
            self.on_views_change();
        }
    }

    /// the folder of all types, the notes folder's parent; only with views to read it
    fn vault(&self) -> Option<PathBuf> {
        self.views_dir.as_ref()?;
        Some(self.ed.dir.as_ref()?.parent()?.to_owned())
    }

    /// the views hear about every type folder in the vault, also ones that appear later
    fn watch_vault(&mut self) {
        let Some(vault) = self.vault() else { return };
        add_watch(self.ino, &vault);
        for e in fs::read_dir(&vault).into_iter().flatten().flatten() {
            if !e.file_name().to_string_lossy().starts_with('.') && e.file_type().is_ok_and(|t| t.is_dir()) {
                add_watch(self.ino, &e.path());
            }
        }
    }

    /// load new and changed views from views_dir, drop removed ones, keep the rail in order
    pub(super) fn on_views_change(&mut self) {
        let (Some(dir), Some(vault)) = (self.views_dir.clone(), self.vault()) else { return };
        let first = 1 + self.others.len();
        let shown = self.current.checked_sub(first).map(|k| self.wasm[k].dir.clone());
        let mut old: Vec<WasmView> = std::mem::take(&mut self.wasm);
        let mut dirs: Vec<PathBuf> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.') && e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for d in dirs {
            add_watch(self.vino, &d);
            match old.iter().position(|v| v.dir == d) {
                Some(k) if !old[k].stale() => self.wasm.push(old.swap_remove(k)),
                _ => self.wasm.extend(WasmView::load(&d, &vault)),
            }
        }
        self.wasm.sort_by(|a, b| (a.order.is_none(), a.order, &a.name).cmp(&(b.order.is_none(), b.order, &b.name)));
        if let Some(shown) = shown {
            self.current = self.wasm.iter().position(|v| v.dir == shown).map_or(0, |k| first + k);
        }
    }

    pub(super) fn views_fd(&self) -> libc::c_int {
        self.vino
    }

    fn count(&self) -> usize {
        1 + self.others.len() + self.wasm.len()
    }

    fn view(&mut self, i: usize) -> &mut dyn View {
        self.parts(i).1
    }

    fn view_ref(&self, i: usize) -> &dyn View {
        let n = self.others.len();
        if i == 0 {
            &self.ed
        } else if i <= n {
            self.others[i - 1].as_ref()
        } else {
            &self.wasm[i - 1 - n]
        }
    }

    /// the canvas and view i, borrowed together
    fn parts(&mut self, i: usize) -> (&mut Canvas, &mut dyn View) {
        let n = self.others.len();
        let view: &mut dyn View = if i == 0 {
            &mut self.ed
        } else if i <= n {
            self.others[i - 1].as_mut()
        } else {
            &mut self.wasm[i - 1 - n]
        };
        (&mut self.cv, view)
    }

    /// a view that stopped sends us back to the editor, which says why; true if one did
    fn check_failures(&mut self) -> bool {
        let mut any = false;
        for i in 1..self.count() {
            if let Some(why) = self.view(i).take_failure() {
                if i == self.current {
                    self.current = 0;
                }
                self.ed.notice = Some(why);
                any = true;
            }
        }
        any
    }

    /// show view i, if there is one; the current view saves first and stays if it can't
    fn switch_to(&mut self, i: usize) {
        if i < self.count() && i != self.current && self.view(self.current).flush() {
            self.current = i;
        }
    }

    fn close_watch(&mut self) {
        if self.ino >= 0 {
            unsafe { libc::close(self.ino) };
            self.ino = -1;
        }
    }

    pub(super) fn watch_fd(&self) -> libc::c_int {
        self.ino
    }

    pub(super) fn waiting(&self) -> bool {
        self.retry_at.is_some_and(|until| Instant::now() < until)
    }

    pub(super) fn timeout(&self, idle: Duration) -> i32 {
        if let Some(until) = self.retry_at.filter(|_| self.prompt.is_some()) {
            let remaining = until.saturating_duration_since(Instant::now());
            return remaining.as_micros().div_ceil(1000).min(1000) as i32;
        }
        if let Some(settings) = self.settings.as_ref().filter(|_| self.prompt.is_none()) {
            return settings.timeout();
        }
        if self.prompt.is_some() {
            return -1;
        }
        self.view_ref(self.current).timeout(idle)
    }

    pub(super) fn on_timeout(&mut self) {
        if self.prompt.is_some() {
            if !self.waiting() {
                self.retry_at = None;
                self.message = "";
            }
        } else if let Some(settings) = &mut self.settings {
            settings.refresh();
        } else {
            self.view(self.current).on_timeout();
        }
    }

    pub(super) fn demo_active(&self) -> bool {
        self.demo.is_some()
    }

    pub(super) fn render(&mut self, ctrl_held: bool) {
        let show_shortcuts = ctrl_held || self.demo_active();
        let Some(prompt) = &self.prompt else {
            if let Some(settings) = &mut self.settings {
                settings.render(&mut self.cv, show_shortcuts);
            } else {
                let (cv, view) = self.parts(self.current);
                view.render(cv, show_shortcuts);
                if self.check_failures() {
                    let (cv, view) = self.parts(self.current);
                    view.render(cv, show_shortcuts);
                }
                let cv = &mut self.cv;
                if self.demo.is_some() {
                    cv.label("DEMO MODE   CTRL+G TO EXIT", cv.left, cv.top / 2, cv.colw);
                } else if show_shortcuts && self.verifier.is_some() {
                    cv.label("CTRL+G DEMO   CTRL+O SETTINGS", cv.left, cv.top / 2, cv.colw);
                }
            }
            let mut icons = vec![self.ed.icon()];
            icons.extend(self.others.iter().map(|v| v.icon()));
            icons.extend(self.wasm.iter().map(|v| v.icon()));
            self.rail.draw(&mut self.cv, &icons, self.current, show_shortcuts);
            return;
        };
        let cv = &mut self.cv;
        cv.back.fill(BG);
        let title = match prompt {
            Prompt::Set => "Set a four-digit PIN",
            Prompt::Confirm(_) => "Confirm your PIN",
            Prompt::Unlock if self.demo.is_some() => "Enter PIN to exit demo mode",
            Prompt::Unlock => "Enter PIN to open notes",
            Prompt::Error => "Could not read the PIN file",
        };
        cv.draw_clipped(title.as_bytes(), cv.left, cv.top + 30, FG, cv.colw);
        if !matches!(prompt, Prompt::Error) {
            cv.draw_clipped(&b"****"[..self.len], cv.left, cv.top + 70, FG, cv.colw);
            cv.draw_clipped(self.message.as_bytes(), cv.left, cv.top + 110, FG, cv.colw);
            let help = if self.demo.is_some() {
                "ENTER SUBMIT   ESC BACK TO DEMO   CTRL+Q POWER OFF"
            } else {
                "ENTER SUBMIT   CTRL+Q POWER OFF"
            };
            if show_shortcuts {
                cv.label(help, cv.left, cv.h - cv.top / 3, cv.colw);
            }
        } else if show_shortcuts {
            cv.label("CTRL+Q POWER OFF", cv.left, cv.h - cv.top / 3, cv.colw);
        }
    }

    fn clear_digits(&mut self) {
        self.digits.fill(0);
        self.len = 0;
    }

    fn unlock(&mut self) {
        self.prompt = None;
        self.message = "";
        self.failures = 0;
        self.retry_at = None;
        self.switch(self.owner.as_ref().unwrap().clone());
        self.demo = None;
    }

    fn submit(&mut self) {
        if self.len != 4 {
            self.message = "Enter four digits.";
            return;
        }
        let digits = self.digits;
        self.clear_digits();
        self.message = "";
        self.retry_at = None;
        match self.prompt.as_ref().unwrap() {
            Prompt::Set => self.prompt = Some(Prompt::Confirm(digits)),
            Prompt::Confirm(expected) if *expected != digits => {
                self.prompt = Some(Prompt::Set);
                self.message = "PINs differ. Set your PIN again.";
            }
            Prompt::Confirm(_) => {
                let path = self.owner.as_ref().unwrap().join(PIN_FILE);
                match Verifier::create(&path, &digits) {
                    Ok(verifier) => {
                        self.verifier = Some(verifier);
                        self.unlock();
                    }
                    Err(_) => {
                        self.message = "Could not save PIN. Press Enter after re-entering it."
                    }
                }
            }
            Prompt::Unlock => match self.verifier.as_ref().unwrap().matches(&digits) {
                Ok(true) => self.unlock(),
                Ok(false) => {
                    self.failures += 1;
                    self.message = "Incorrect PIN.";
                    if self.failures == 3 {
                        self.failures = 0;
                        self.retry_at = Some(Instant::now() + RETRY_DELAY);
                        self.message = "Too many attempts. Wait 10 seconds.";
                    }
                }
                Err(_) => self.message = "Could not verify the PIN.",
            },
            Prompt::Error => {}
        }
    }

    fn toggle_demo(&mut self) {
        if self.demo.is_some() {
            self.prompt = Some(Prompt::Unlock);
            self.message = if self.waiting() {
                "Too many attempts. Wait 10 seconds."
            } else {
                ""
            };
        } else if self.verifier.is_some() && self.view(self.current).flush() && self.ed.flush_note() {
            match demo_notes() {
                Ok(demo) => {
                    self.switch(demo.path().join("notes"));
                    self.demo = Some(demo);
                }
                Err(_) => self.ed.notice = Some("Could not start demo mode.".into()),
            }
        }
    }

    pub(super) fn handle(&mut self, bytes: &[u8]) -> bool {
        for key in keys(bytes) {
            if key == Key::Quit {
                return true;
            }
            if self.prompt.is_some() {
                match key {
                    Key::Esc if self.demo.is_some() => {
                        self.prompt = None;
                        self.clear_digits();
                        break;
                    }
                    _ if self.waiting() || matches!(self.prompt, Some(Prompt::Error)) => {}
                    Key::Byte(digit) if digit.is_ascii_digit() && self.len < 4 => {
                        self.digits[self.len] = digit;
                        self.len += 1;
                    }
                    Key::Bksp if self.len > 0 => {
                        self.len -= 1;
                        self.digits[self.len] = 0;
                    }
                    Key::Enter => {
                        self.submit();
                        break;
                    }
                    _ => {}
                }
            } else if let Some(i) = match key {
                Key::ViewAt(i) => Some(i),
                Key::PrevView => Some((self.current + self.count() - 1) % self.count()),
                Key::NextView => Some((self.current + 1) % self.count()),
                _ => None,
            } {
                self.settings = None; // the views are reachable from the settings page too
                self.switch_to(i);
            } else if let Some(settings) = &mut self.settings {
                if let wifi::Done::Close = settings.key(key) {
                    self.settings = None;
                }
            } else if key == Key::Settings {
                // private notes only; pending typing is saved first, like before demo mode
                if self.demo.is_none() && self.verifier.is_some() && self.view(self.current).flush() {
                    self.settings = Some(wifi::Wifi::open(Path::new(wifi::CTRL)));
                }
                break;
            } else if key == Key::Demo {
                self.toggle_demo();
                break;
            } else {
                let (cv, view) = self.parts(self.current);
                view.key(cv, key);
                if self.check_failures() {
                    break;
                }
            }
        }
        false
    }

    /// every view hears about it (the editor keeps its list fresh); redraw if the shown one changed
    pub(super) fn on_disk_change(&mut self) -> bool {
        if self.prompt.is_some() {
            return false;
        }
        self.watch_vault();
        let mut redraw = false;
        for i in 0..self.count() {
            redraw |= self.view(i).on_disk_change() && i == self.current;
        }
        self.check_failures() || redraw
    }

    /// power off: everything pending is saved, except a guest's demo edits
    pub(super) fn shutdown(&mut self) {
        if self.demo.is_none() {
            for i in 0..self.count() {
                self.view(i).flush();
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close_watch();
        if self.vino >= 0 {
            unsafe { libc::close(self.vino) };
        }
    }
}

/// a demo vault: notes in notes/, the views' types beside it
fn demo_notes() -> io::Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new().prefix("notes-demo-").tempdir()?;
    let (notes, todos) = (dir.path().join("notes"), dir.path().join("todos"));
    fs::create_dir(&notes)?;
    fs::create_dir(&todos)?;
    let now = SystemTime::now();
    for (age, body) in [
        (0, "Welcome to Notes\n\nEdit this page or press Ctrl+P to find another note.\n"),
        (1, "Weekend plans\n\nPick up coffee and take the long way home.\n"),
        (2, "Ideas\n\nStart a note with Ctrl+N. To delete a note, select it in search and press Ctrl+D.\n"),
    ] {
        let id = note::new_id();
        let path = notes.join(format!("{id}.json"));
        fs::write(&path, note::encode(&note::fresh(&id), body.as_bytes()))?;
        // newest first in the list: the welcome note on top
        File::options().write(true).open(&path)?.set_modified(now - std::time::Duration::from_secs(age))?;
    }
    fs::write(todos.join("schema.json"), records::TODOS_SCHEMA)?;
    for (name, body) in [
        ("01-coffee.json", r#"{"title": "Buy coffee beans", "done": false, "due": "2026-12-12"}"#),
        ("02-letter.json", r#"{"title": "Answer the letter from the bank", "done": true}"#),
    ] {
        fs::write(todos.join(name), body)?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("private.json"), r#"{"kind":"note","id":"p","text":"private"}"#).unwrap();
        let session = Session::new(1280, 800, Some(dir.path().to_owned()), None);
        (dir, session)
    }

    #[test]
    fn setup_and_restart_require_the_pin() {
        let (dir, mut session) = setup();
        assert!(session.ed.path.is_none());
        session.handle(b"0007\r");
        session.handle(b"0008\r");
        assert!(matches!(session.prompt, Some(Prompt::Set)));
        session.handle(b"0007\r");
        session.handle(b"0007\rtrailing");
        assert_eq!(session.ed.t, b"private");

        let mut session = Session::new(1280, 800, Some(dir.path().to_owned()), None);
        for _ in 0..3 {
            session.handle(b"1111\r");
        }
        assert!(session.waiting());
        session.handle(b"0007\r");
        assert!(session.ed.path.is_none());
        session.retry_at = Some(Instant::now());
        session.on_timeout();
        session.handle(b"0007\r");
        assert_eq!(session.ed.t, b"private");
    }

    #[test]
    fn invalid_or_unwritable_pin_keeps_notes_locked() {
        let (dir, mut session) = setup();
        fs::create_dir(dir.path().join("..notes-pin.tmp")).unwrap();
        session.handle(b"0007\r");
        session.handle(b"0007\r");
        assert!(session.ed.path.is_none());
        assert!(session.verifier.is_none());

        fs::write(dir.path().join(PIN_FILE), b"invalid").unwrap();
        let mut session = Session::new(1280, 800, Some(dir.path().to_owned()), None);
        assert!(matches!(session.prompt, Some(Prompt::Error)));
        session.handle(b"0007\r");
        assert!(session.ed.path.is_none());
    }

    #[test]
    fn demo_saves_owner_first_and_discards_only_guest_changes() {
        let (dir, mut session) = setup();
        session.handle(b"0007\r");
        session.handle(b"0007\r");
        let private = dir.path().join("private.json");
        let obstruction = dir.path().join(".private.json.tmp");
        let text = |p: &Path| note::read(p).unwrap().0;
        fs::create_dir(&obstruction).unwrap();
        session.handle(b"pending \x07");
        assert!(session.demo.is_none());
        assert!(session.ed.dirty);
        fs::remove_dir(obstruction).unwrap();
        session.handle(b"\x07");
        let demo = session.demo.as_ref().unwrap().path().join("notes");
        assert_eq!(session.ed.list.len(), 3);
        assert_eq!(text(&private), OWNER_TEXT);
        let sample = session.ed.path.clone().unwrap();
        session.handle(b"guest \x13");
        let edited = text(&sample);
        assert!(edited.ends_with(b"guest "));
        session.handle(b"\x07");
        session.handle(b"\x1b");
        assert_eq!(session.ed.t, edited);
        session.handle(b"\x0eguest draft\x13");
        assert_eq!(fs::read_dir(&demo).unwrap().count(), 4);
        session.handle(b"\x10\x04\r");
        assert_eq!(fs::read_dir(&demo).unwrap().count(), 3);
        session.handle(b"\x07");
        session.handle(b"0007\r");
        assert_eq!(session.ed.t, OWNER_TEXT);
        assert!(!demo.exists());
        session.handle(b"\x07");
        assert_eq!(session.ed.list.len(), 3);
        assert!(session.ed.list.iter().all(|entry| !entry
            .data
            .as_ref()
            .unwrap()
            .windows(5)
            .any(|word| word == b"guest")));
        assert_eq!(text(&private), OWNER_TEXT);
    }

    const OWNER_TEXT: &[u8] = b"privatepending ";

    /// a view that counts the keys it gets; its flush fails while `stuck`
    struct Probe {
        keys: std::rc::Rc<std::cell::Cell<usize>>,
        stuck: std::rc::Rc<std::cell::Cell<bool>>,
    }

    impl View for Probe {
        fn icon(&self) -> &view::Icon {
            SEARCH_ICON
        }
        fn render(&mut self, cv: &mut Canvas, _: bool) {
            cv.back.fill(BG);
        }
        fn key(&mut self, _: &mut Canvas, _: Key) {
            self.keys.set(self.keys.get() + 1);
        }
        fn flush(&mut self) -> bool {
            !self.stuck.get()
        }
    }

    /// unlocked, with `n` probe views after the editor
    fn with_probes(n: usize) -> (tempfile::TempDir, Session, Vec<Probe>) {
        let (dir, mut session) = setup();
        session.handle(b"0007\r");
        session.handle(b"0007\r");
        let mut handles = Vec::new();
        for _ in 0..n {
            let probe = Probe { keys: Default::default(), stuck: Default::default() };
            handles.push(Probe { keys: probe.keys.clone(), stuck: probe.stuck.clone() });
            session.others.push(Box::new(probe));
        }
        (dir, session, handles)
    }

    const CTRL_UP: &[u8] = b"\x1b[51~";
    const CTRL_DOWN: &[u8] = b"\x1b[52~";

    #[test]
    fn views_switch_by_digit_and_wrap_around() {
        let (_dir, mut session, probes) = with_probes(11);
        session.handle(CTRL_UP);
        assert_eq!(session.current, 11, "up from the first wraps to the last");
        session.handle(CTRL_DOWN);
        assert_eq!(session.current, 0);
        session.handle(b"\x1b[42~x"); // Ctrl+2, then a key for that view
        assert_eq!(session.current, 1);
        assert_eq!(probes[0].keys.get(), 1);
        assert_eq!(session.ed.t, b"private", "the editor didn't get it");
        session.handle(b"\x1b[50~"); // Ctrl+0: the tenth view
        assert_eq!(session.current, 9);
        session.render(true);
    }

    #[test]
    fn digits_past_the_last_view_do_nothing() {
        let (_dir, mut session, _) = with_probes(1);
        session.handle(b"\x1b[45~");
        assert_eq!(session.current, 0);
        session.handle(b"\x1b[41~x");
        assert_eq!(session.ed.t, b"privatex");
    }

    #[test]
    fn a_view_that_cannot_save_is_not_left() {
        let (_dir, mut session, probes) = with_probes(2);
        session.handle(CTRL_DOWN);
        probes[0].stuck.set(true);
        session.handle(CTRL_DOWN);
        assert_eq!(session.current, 1);
        probes[0].stuck.set(false);
        session.handle(CTRL_DOWN);
        assert_eq!(session.current, 2);
    }

    /// unlocked, with VAULT/notes and an empty views folder
    fn with_views() -> (tempfile::TempDir, Session) {
        let root = tempfile::tempdir().unwrap();
        let notes = root.path().join("vault/notes");
        fs::create_dir_all(&notes).unwrap();
        fs::create_dir(root.path().join("views")).unwrap();
        let mut session = Session::new(1280, 800, Some(notes), Some(root.path().join("views")));
        session.handle(b"0007\r");
        session.handle(b"0007\r");
        (root, session)
    }

    #[test]
    fn views_arrive_in_order_and_reload_when_replaced() {
        use super::wasm::tests::{view_dir, HELLO, RUNAWAY};
        let (root, mut session) = with_views();
        let views = root.path().join("views");
        assert_eq!(session.count(), 1);
        view_dir(&views, "zeta", 1, HELLO);
        let first = view_dir(&views, "alpha", 1, HELLO);
        let ordered = view_dir(&views, "omega", 1, HELLO);
        fs::write(ordered.join("manifest.json"), r#"{"name": "omega", "icon": "close", "order": 1, "api": 1}"#).unwrap();
        session.on_views_change();
        let names: Vec<&str> = session.wasm.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["omega", "alpha", "zeta"], "order first, then by name");

        session.handle(b"\x1b[43~"); // Ctrl+3: alpha
        assert_eq!(session.current, 2);
        fs::write(first.join("view.wasm"), wat::parse_str(RUNAWAY).unwrap()).unwrap();
        session.on_views_change();
        assert_eq!(session.current, 2, "still on the reloaded alpha");
        session.render(false);
        assert_eq!(session.current, 0, "the runaway sends us back to the editor");
        assert!(session.ed.notice.as_deref().unwrap().contains("alpha stopped"));

        fs::remove_dir_all(&ordered).unwrap();
        session.on_views_change();
        assert_eq!(session.count(), 3);
    }

    #[test]
    fn views_read_the_demo_vault_in_guest_mode() {
        use super::wasm::tests::{view_dir, HELLO};
        let (root, mut session) = with_views();
        view_dir(&root.path().join("views"), "v", 1, HELLO);
        session.on_views_change();
        session.handle(b"\x07");
        let demo = session.demo.as_ref().unwrap().path().to_owned();
        assert_eq!(session.vault().unwrap(), demo);
        assert!(demo.join("todos/schema.json").exists());
        assert_eq!(session.count(), 2);
    }

    /// the real todos view, typed at: TODOS=<views out>/todos cargo test todos_by_keys -- --ignored
    #[test]
    #[ignore]
    fn todos_by_keys() {
        let (root, mut session) = with_views();
        let todos = root.path().join("vault/todos");
        fs::create_dir(&todos).unwrap();
        fs::write(todos.join("schema.json"), records::TODOS_SCHEMA).unwrap();
        let src = PathBuf::from(std::env::var("TODOS").unwrap());
        let dst = root.path().join("views/todos");
        fs::create_dir(&dst).unwrap();
        for f in ["manifest.json", "view.wasm"] {
            fs::copy(src.join(f), dst.join(f)).unwrap();
        }
        session.on_views_change();
        let records = || -> Vec<serde_json::Value> {
            fs::read_dir(&todos)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.file_name().unwrap() != "schema.json")
                .map(|p| serde_json::from_slice(&fs::read(p).unwrap()).unwrap())
                .collect()
        };
        session.handle(b"\x1b[42~"); // Ctrl+2
        session.handle("\x0eMilch kaufen\x7f\x7f\x7f\x7f\x7f\x7fkaufen\r".as_bytes()); // Ctrl+N, typing, Enter
        session.render(false);
        assert_eq!(records(), vec![serde_json::json!({"title": "Milch kaufen", "done": false})]);
        session.handle(b" "); // tick off
        assert_eq!(records()[0]["done"], true);
        session.handle(b"\r\x1b[F!\r"); // edit: End, "!", Enter
        assert_eq!(records()[0]["title"], "Milch kaufen!");
        session.handle(b"\x04x"); // Ctrl+D, then not Enter: kept
        assert_eq!(records().len(), 1);
        session.handle(b"\x04\r");
        assert!(records().is_empty());
        session.render(true);
        assert_eq!(session.current, 1, "never stopped");
        if let Ok(out) = std::env::var("SHOT") {
            write_ppm(&out, &session.cv).unwrap();
        }
    }

    /// the real inbox view, typed at: INBOX=<views out>/inbox cargo test inbox_by_keys -- --ignored
    #[test]
    #[ignore]
    fn inbox_by_keys() {
        let (root, mut session) = with_views();
        let (inbox, notes) = (root.path().join("vault/inbox"), root.path().join("vault/notes"));
        fs::create_dir(&inbox).unwrap();
        fs::write(inbox.join("schema.json"), r#"{"type":"object","properties":{"content":{"type":"string"}},"required":["content"],"additionalProperties":false}"#).unwrap();
        fs::write(inbox.join("a.json"), r#"{"content":"older"}"#).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(inbox.join("b.json"), r#"{"content":"newer"}"#).unwrap();
        let src = PathBuf::from(std::env::var("INBOX").unwrap());
        let dst = root.path().join("views/inbox");
        fs::create_dir(&dst).unwrap();
        for f in ["manifest.json", "view.wasm"] {
            fs::copy(src.join(f), dst.join(f)).unwrap();
        }
        session.on_views_change();
        let texts = |dir: &Path, ext: &str| -> Vec<String> {
            let mut v: Vec<String> = fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|e| e == ext) && p.file_name().unwrap() != "schema.json")
                .map(|p| {
                    let raw = fs::read_to_string(&p).unwrap();
                    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
                    value["text"].as_str().map(String::from).unwrap_or(raw)
                })
                .collect();
            v.sort();
            v
        };
        let inbox_left = || texts(&inbox, "json").len();
        session.handle(b"\x1b[42~"); // Ctrl+2
        session.render(false);
        session.handle("fir\x7f\x7f\x7fone".as_bytes()); // saved as it's typed
        assert_eq!(texts(&notes, "json"), vec!["one"]);
        session.handle(b"\x0etwo\rlines"); // Ctrl+N: another note from the same item
        assert_eq!(texts(&notes, "json"), vec!["one", "two\nlines"]);
        if let Ok(out) = std::env::var("SHOT") {
            session.handle(b" and a long line that has to wrap at least once or twice in this narrow pane\x1b[A\x1b[A");
            session.render(true);
            write_ppm(&out, &session.cv).unwrap();
            return;
        }
        session.handle(b"\x10"); // Ctrl+P: postpone "older", "newer" comes
        session.handle(b"x\x7f"); // a note, emptied again: gone again
        assert_eq!(texts(&notes, "json").len(), 2);
        session.handle(b"\x13"); // Ctrl+S: done with "newer"
        assert_eq!(texts(&inbox, "json"), vec![r#"{"content":"older"}"#]);
        session.handle(b"\x04x"); // Ctrl+D, not Enter: kept
        assert_eq!(inbox_left(), 1);
        session.handle(b"\x04\r");
        assert_eq!(inbox_left(), 0);
        assert_eq!(texts(&notes, "json"), vec!["one", "two\nlines"]);
        session.render(true);
        assert_eq!(session.current, 1, "never stopped");
    }

    /// the real calendar view, typed at: CALENDAR=<views out>/calendar cargo test calendar_by_keys -- --ignored
    #[test]
    #[ignore]
    fn calendar_by_keys() {
        let (root, mut session) = with_views();
        let cal = root.path().join("vault/calendar");
        fs::create_dir(&cal).unwrap();
        fs::write(cal.join("schema.json"), r#"{"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false}"#).unwrap();
        let src = PathBuf::from(std::env::var("CALENDAR").unwrap());
        let dst = root.path().join("views/calendar");
        fs::create_dir(&dst).unwrap();
        for f in ["manifest.json", "view.wasm"] {
            fs::copy(src.join(f), dst.join(f)).unwrap();
        }
        session.on_views_change();
        let text = || -> String {
            let v: serde_json::Value = serde_json::from_slice(&fs::read(cal.join("appointments.json")).unwrap()).unwrap();
            v["text"].as_str().unwrap().to_owned()
        };
        session.handle(b"\x1b[42~"); // Ctrl+2
        session.handle("2026-12-08 Mittagessen\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7fbig family lunch\r".as_bytes());
        assert_eq!(text(), "2026-12-08 big family lunch\n");
        session.handle("2026-12-09 Zahnärztn\x7fin\x1b[A\x1b[H\x1b[3~".as_bytes()); // Up, Home, fn+Backspace
        session.handle(b"\x13"); // Ctrl+S
        assert_eq!(text(), "026-12-08 big family lunch\n2026-12-09 Zahnärztin");
        session.handle(b"\x1b[B\x1b[F\r\x0ex"); // Down, End, Enter, Ctrl+N, "x"
        session.render(true);
        assert!(text().ends_with("Zahnärztin\n"));
        assert_eq!(session.current, 1, "never stopped");
        if let Ok(out) = std::env::var("SHOT") {
            write_ppm(&out, &session.cv).unwrap();
        }
    }

    #[test]
    #[ignore] // writes $SHOT: cargo test rail_shot -- --ignored
    fn rail_shot() {
        let (_dir, mut session, _) = with_probes(19);
        session.handle(b"\x1b[51~\x1b[51~\x1b[51~"); // three up from the editor: the 17th
        session.render(true);
        write_ppm(&std::env::var("SHOT").unwrap(), &session.cv).unwrap();
    }
}
