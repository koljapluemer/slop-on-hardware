use super::*;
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
    pub(super) fn new(owner: Option<PathBuf>, ed: &mut Ed) -> Self {
        let mut session = Self {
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
            ed.notice = Some("No storage found. Notes here are temporary.".into());
        }
        session
    }

    fn switch(&mut self, ed: &mut Ed, dir: PathBuf) {
        self.close_watch();
        self.ino = watch(&dir);
        // Keep the framebuffer and font caches when replacing the editor state.
        ed.reset_notebook(dir);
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

    pub(super) fn timeout(&self, ed: &Ed, idle: Duration) -> i32 {
        if let Some(until) = self.retry_at.filter(|_| self.prompt.is_some()) {
            let remaining = until.saturating_duration_since(Instant::now());
            return remaining.as_micros().div_ceil(1000).min(1000) as i32;
        }
        if let Some(settings) = self.settings.as_ref().filter(|_| self.prompt.is_none()) {
            return settings.timeout();
        }
        if self.prompt.is_none() && ed.dirty && ed.path.is_some() {
            Duration::from_secs(1).saturating_sub(idle).as_millis() as i32
        } else {
            -1
        }
    }

    pub(super) fn on_timeout(&mut self, ed: &mut Ed) {
        if self.prompt.is_some() {
            if !self.waiting() {
                self.retry_at = None;
                self.message = "";
            }
        } else if let Some(settings) = &mut self.settings {
            settings.refresh();
        } else {
            ed.save();
            if ed.in_list && !ed.dirty {
                ed.rescan(None);
            }
        }
    }

    pub(super) fn demo_active(&self) -> bool {
        self.demo.is_some()
    }

    pub(super) fn render(&mut self, ed: &mut Ed, ctrl_held: bool) {
        let show_shortcuts = ctrl_held || self.demo_active();
        let Some(prompt) = &self.prompt else {
            if let Some(settings) = &mut self.settings {
                settings.render(ed, show_shortcuts);
                return;
            }
            ed.render(show_shortcuts);
            if self.demo.is_some() {
                ed.cv
                    .label("DEMO MODE   CTRL+G TO EXIT", ed.left, ed.top / 2, ed.colw);
            } else if show_shortcuts && self.verifier.is_some() {
                ed.cv.label("CTRL+G DEMO   CTRL+O SETTINGS", ed.left, ed.top / 2, ed.colw);
            }
            return;
        };
        ed.cv.back.fill(BG);
        let title = match prompt {
            Prompt::Set => "Set a four-digit PIN",
            Prompt::Confirm(_) => "Confirm your PIN",
            Prompt::Unlock if self.demo.is_some() => "Enter PIN to exit demo mode",
            Prompt::Unlock => "Enter PIN to open notes",
            Prompt::Error => "Could not read the PIN file",
        };
        ed.cv
            .draw_clipped(title.as_bytes(), ed.left, ed.top + 30, FG, ed.colw);
        if !matches!(prompt, Prompt::Error) {
            ed.cv
                .draw_clipped(&b"****"[..self.len], ed.left, ed.top + 70, FG, ed.colw);
            ed.cv
                .draw_clipped(self.message.as_bytes(), ed.left, ed.top + 110, FG, ed.colw);
            let help = if self.demo.is_some() {
                "ENTER SUBMIT   ESC BACK TO DEMO   CTRL+Q POWER OFF"
            } else {
                "ENTER SUBMIT   CTRL+Q POWER OFF"
            };
            if show_shortcuts {
                ed.cv.label(help, ed.left, ed.cv.h - ed.top / 3, ed.colw);
            }
        } else if show_shortcuts {
            ed.cv
                .label("CTRL+Q POWER OFF", ed.left, ed.cv.h - ed.top / 3, ed.colw);
        }
    }

    fn clear_digits(&mut self) {
        self.digits.fill(0);
        self.len = 0;
    }

    fn unlock(&mut self, ed: &mut Ed) {
        self.prompt = None;
        self.message = "";
        self.failures = 0;
        self.retry_at = None;
        self.switch(ed, self.owner.as_ref().unwrap().clone());
        self.demo = None;
    }

    fn submit(&mut self, ed: &mut Ed) {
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
                        self.unlock(ed);
                    }
                    Err(_) => {
                        self.message = "Could not save PIN. Press Enter after re-entering it."
                    }
                }
            }
            Prompt::Unlock => match self.verifier.as_ref().unwrap().matches(&digits) {
                Ok(true) => self.unlock(ed),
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

    fn toggle_demo(&mut self, ed: &mut Ed) {
        if self.demo.is_some() {
            self.prompt = Some(Prompt::Unlock);
            self.message = if self.waiting() {
                "Too many attempts. Wait 10 seconds."
            } else {
                ""
            };
        } else if self.verifier.is_some() && ed.flush_note() {
            match demo_notes() {
                Ok(demo) => {
                    self.switch(ed, demo.path().to_owned());
                    self.demo = Some(demo);
                }
                Err(_) => ed.notice = Some("Could not start demo mode.".into()),
            }
        }
    }

    pub(super) fn handle(&mut self, ed: &mut Ed, bytes: &[u8]) -> bool {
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
                        self.submit(ed);
                        break;
                    }
                    _ => {}
                }
            } else if let Some(settings) = &mut self.settings {
                if let wifi::Done::Close = settings.key(key) {
                    self.settings = None;
                }
            } else if key == Key::Settings {
                // private notes only; pending typing is saved first, like before demo mode
                if self.demo.is_none() && self.verifier.is_some() && ed.flush_note() {
                    self.settings = Some(wifi::Wifi::open(Path::new(wifi::CTRL)));
                }
                break;
            } else if key == Key::Demo {
                self.toggle_demo(ed);
                break;
            } else {
                ed.handle_key(key);
            }
        }
        false
    }

    pub(super) fn on_disk_change(&self, ed: &mut Ed) -> bool {
        self.prompt.is_none() && ed.on_disk_change()
    }

    pub(super) fn shutdown(&self, ed: &mut Ed) {
        if self.demo.is_none() && ed.dirty {
            ed.save();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close_watch();
    }
}

fn demo_notes() -> io::Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new().prefix("notes-demo-").tempdir()?;
    for (name, body) in [
        ("03-welcome.md", "Welcome to Notes\n\nEdit this page or press Ctrl+P to find another note.\n"),
        ("02-weekend.md", "Weekend plans\n\nPick up coffee and take the long way home.\n"),
        ("01-ideas.md", "Ideas\n\nStart a note with Ctrl+N. To delete a note, select it in search and press Ctrl+D.\n"),
    ] {
        fs::write(dir.path().join(name), body)?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Ed, Session) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("private.md"), "private").unwrap();
        let mut ed = Ed::new(1280, 800);
        let session = Session::new(Some(dir.path().to_owned()), &mut ed);
        (dir, ed, session)
    }

    #[test]
    fn setup_and_restart_require_the_pin() {
        let (dir, mut ed, mut session) = setup();
        assert!(ed.path.is_none());
        session.handle(&mut ed, b"0007\r");
        session.handle(&mut ed, b"0008\r");
        assert!(matches!(session.prompt, Some(Prompt::Set)));
        session.handle(&mut ed, b"0007\r");
        session.handle(&mut ed, b"0007\rtrailing");
        assert_eq!(ed.t, b"private");

        let mut ed = Ed::new(1280, 800);
        let mut session = Session::new(Some(dir.path().to_owned()), &mut ed);
        for _ in 0..3 {
            session.handle(&mut ed, b"1111\r");
        }
        assert!(session.waiting());
        session.handle(&mut ed, b"0007\r");
        assert!(ed.path.is_none());
        session.retry_at = Some(Instant::now());
        session.on_timeout(&mut ed);
        session.handle(&mut ed, b"0007\r");
        assert_eq!(ed.t, b"private");
    }

    #[test]
    fn invalid_or_unwritable_pin_keeps_notes_locked() {
        let (dir, mut ed, mut session) = setup();
        fs::create_dir(dir.path().join("..notes-pin.tmp")).unwrap();
        session.handle(&mut ed, b"0007\r");
        session.handle(&mut ed, b"0007\r");
        assert!(ed.path.is_none());
        assert!(session.verifier.is_none());

        fs::write(dir.path().join(PIN_FILE), b"invalid").unwrap();
        let mut session = Session::new(Some(dir.path().to_owned()), &mut ed);
        assert!(matches!(session.prompt, Some(Prompt::Error)));
        session.handle(&mut ed, b"0007\r");
        assert!(ed.path.is_none());
    }

    #[test]
    fn demo_saves_owner_first_and_discards_only_guest_changes() {
        let (dir, mut ed, mut session) = setup();
        session.handle(&mut ed, b"0007\r");
        session.handle(&mut ed, b"0007\r");
        let private = dir.path().join("private.md");
        let obstruction = dir.path().join(".private.md.tmp");
        fs::create_dir(&obstruction).unwrap();
        session.handle(&mut ed, b"pending \x07");
        assert!(session.demo.is_none());
        assert!(ed.dirty);
        fs::remove_dir(obstruction).unwrap();
        session.handle(&mut ed, b"\x07");
        let demo = session.demo.as_ref().unwrap().path().to_owned();
        assert_eq!(ed.list.len(), 3);
        assert_eq!(fs::read(&private).unwrap(), OWNER_TEXT);
        let sample = ed.path.clone().unwrap();
        session.handle(&mut ed, b"guest \x13");
        let edited = fs::read(&sample).unwrap();
        assert!(edited.ends_with(b"guest "));
        session.handle(&mut ed, b"\x07");
        session.handle(&mut ed, b"\x1b");
        assert_eq!(ed.t, edited);
        session.handle(&mut ed, b"\x0eguest draft\x13");
        assert_eq!(fs::read_dir(&demo).unwrap().count(), 4);
        session.handle(&mut ed, b"\x10\x04\r");
        assert_eq!(fs::read_dir(&demo).unwrap().count(), 3);
        session.handle(&mut ed, b"\x07");
        session.handle(&mut ed, b"0007\r");
        assert_eq!(ed.t, OWNER_TEXT);
        assert!(!demo.exists());
        session.handle(&mut ed, b"\x07");
        assert_eq!(ed.list.len(), 3);
        assert!(ed.list.iter().all(|entry| !entry
            .data
            .as_ref()
            .unwrap()
            .windows(5)
            .any(|word| word == b"guest")));
        assert_eq!(fs::read(private).unwrap(), OWNER_TEXT);
    }

    const OWNER_TEXT: &[u8] = b"privatepending ";
}
