//! Data on the SD card, /mnt/sd/flashcards (same tree as ~/vault/flashcards on the PC):
//!   decks/<deck>.json   written by the PC (`scripts/sync.py`), read here
//!   logs/<device>.jsonl one append-only review log per device; we write only logs/j2.jsonl
//!   fonts/              CJK fonts subset by the PC to the decks' characters
//!   language            the deck last shown (device-local)
//! Card state isn't stored: it's rebuilt at startup by replaying all logs.

use crate::deck::{self, Deck};
use crate::fsrs::{self, CardState};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
#[cfg(test)]
use std::path::Path;

pub type States = HashMap<String, CardState>;

/// Our log is logs/<DEVICE>.jsonl.
pub const DEVICE: &str = "j2";

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Event {
    pub t: i64,
    pub ev: String,
    pub card: String,
    /// 1..4 like Anki (Again, Hard, Good, Easy); we write 1 and 3.
    #[serde(default)]
    pub r: u8,
}

impl Event {
    pub fn review(t: i64, card: &str, good: bool) -> Event {
        Event { t, ev: "review".into(), card: card.into(), r: if good { 3 } else { 1 } }
    }
}

pub struct Store {
    dir: PathBuf,
    sd: bool,
    pub ok: bool,
    /// Our log doesn't end in a newline (power lost mid-append): start the next line on a new one.
    need_nl: bool,
}

impl Store {
    pub fn open() -> Store {
        let mut st = Store { dir: PathBuf::from("/mnt/sd/flashcards"), sd: true, ok: false, need_nl: false };
        st.ensure();
        st
    }

    /// A store in a plain directory (host tests and previews): nothing is mounted.
    #[cfg(test)]
    pub fn open_at(dir: &Path) -> Store {
        let mut st = Store { dir: dir.to_owned(), sd: false, ok: false, need_nl: false };
        st.ensure();
        st
    }

    /// Mount the SD card if needed and check that we can write to it.
    pub fn ensure(&mut self) -> bool {
        if self.sd {
            let mounted = fs::read_to_string("/proc/mounts")
                .map_or(false, |m| m.lines().any(|l| l.split(' ').nth(1) == Some("/mnt/sd")));
            if !mounted {
                if let Err(e) = crate::mount("/dev/mmcblk1p1", "/mnt/sd", "vfat", None) {
                    crate::log(&format!("mount sd: {e}"));
                    self.ok = false;
                    return false;
                }
            }
        }
        self.ok = fs::create_dir_all(self.dir.join("logs")).is_ok() && fs::write(self.dir.join(".probe"), b"ok").is_ok();
        self.ok
    }

    pub fn decks(&self) -> Vec<Deck> {
        deck::load(&self.dir.join("decks"))
    }

    pub fn fonts_dir(&self) -> PathBuf {
        self.dir.join("fonts")
    }

    fn own_log(&self) -> PathBuf {
        self.dir.join("logs").join(format!("{DEVICE}.jsonl"))
    }

    /// Card states from all logs. The logs are merged by time, but one file's
    /// order is never changed: a device's own order is the truth even when its
    /// clock was wrong for a while.
    pub fn replay(&mut self) -> States {
        let mut files: Vec<PathBuf> = fs::read_dir(self.dir.join("logs"))
            .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect())
            .unwrap_or_default();
        files.sort();
        let logs: Vec<Vec<Event>> = files.iter().map(|p| {
            let s = fs::read_to_string(p).unwrap_or_default();
            if *p == self.own_log() {
                self.need_nl = !s.is_empty() && !s.ends_with('\n');
            }
            let evs: Vec<Event> = s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
            let bad = s.lines().filter(|l| !l.trim().is_empty()).count() - evs.len();
            if bad > 0 {
                crate::log(&format!("{}: skipped {bad} unreadable lines", p.display()));
            }
            evs
        }).collect();
        replay(&logs)
    }

    pub fn append(&mut self, ev: &Event) {
        if !self.ok {
            return;
        }
        let mut line = serde_json::to_string(ev).expect("event json");
        line.push('\n');
        if self.need_nl {
            line.insert(0, '\n');
        }
        let r = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.own_log())
            .and_then(|mut f| f.write_all(line.as_bytes()));
        match r {
            Ok(()) => self.need_nl = false,
            Err(e) => {
                crate::log(&format!("append: {e}"));
                self.ok = false;
            }
        }
    }

    pub fn selected_language(&self) -> Option<String> {
        fs::read_to_string(self.dir.join("language")).ok().map(|s| s.trim().to_owned())
    }

    pub fn save_language(&mut self, key: &str) {
        self.write_atomic("language", key.as_bytes());
    }

    fn write_atomic(&mut self, name: &str, data: &[u8]) {
        if !self.ok && !self.ensure() {
            return;
        }
        let tmp = self.dir.join(format!("{name}.tmp"));
        let dst = self.dir.join(name);
        let r = (|| -> io::Result<()> {
            let mut f = File::create(&tmp)?;
            f.write_all(data)?;
            f.sync_all()?;
            fs::rename(&tmp, &dst)?;
            File::open(&self.dir)?.sync_all()
        })();
        if let Err(e) = r {
            crate::log(&format!("save {name}: {e}"));
            self.ok = false;
        }
    }
}

/// Merge already-ordered logs by time (ties: earlier log first) and run the reviews through FSRS.
pub fn replay(logs: &[Vec<Event>]) -> States {
    let mut st = States::new();
    let mut pos = vec![0usize; logs.len()];
    loop {
        let next = (0..logs.len())
            .filter(|&k| pos[k] < logs[k].len())
            .min_by_key(|&k| logs[k][pos[k]].t);
        let Some(k) = next else { break };
        let e = &logs[k][pos[k]];
        pos[k] += 1;
        if e.ev == "review" && (1..=4).contains(&e.r) {
            let next = fsrs::review(st.get(&e.card), e.r >= 2, e.t);
            st.insert(e.card.clone(), next);
        }
    }
    st
}

/// A copy of init/testdata/flashcards in a fresh temp dir (tests may write to it).
#[cfg(test)]
pub fn fixture() -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/flashcards");
    let dst = std::env::temp_dir().join(format!("fcinit-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    fn copy(a: &Path, b: &Path) {
        fs::create_dir_all(b).unwrap();
        for e in fs::read_dir(a).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &b.join(e.file_name()));
            } else {
                fs::copy(e.path(), b.join(e.file_name())).unwrap();
            }
        }
    }
    let _ = fs::remove_dir_all(&dst);
    copy(&src, &dst);
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rv(t: i64, card: &str, r: u8) -> Event {
        Event { t, ev: "review".into(), card: card.into(), r }
    }

    #[test]
    fn json_line_format() {
        let e = Event::review(1796071595, "k3f9q2xm", true);
        let s = serde_json::to_string(&e).unwrap();
        assert_eq!(s, r#"{"t":1796071595,"ev":"review","card":"k3f9q2xm","r":3}"#);
        assert_eq!(serde_json::from_str::<Event>(&s).unwrap(), e);
        // unknown fields and events are fine
        let x: Event = serde_json::from_str(r#"{"t":1,"ev":"flag","card":"a","note":"typo"}"#).unwrap();
        assert_eq!(replay(&[vec![x]]).len(), 0);
    }

    #[test]
    fn merge_keeps_each_logs_order() {
        let day = fsrs::DAY;
        // phone: clock wrong for the second review (year 2012), then right again
        let phone = vec![rv(100 * day, "a", 3), rv(day, "a", 3), rv(103 * day, "a", 3)];
        let other = vec![rv(101 * day, "a", 1), rv(102 * day, "b", 3)];
        let st = replay(&[phone, other]);
        // order: phone 100, phone "1" (stays behind 100), other 101, other 102, phone 103
        let mut s = fsrs::review(None, true, 100 * day);
        s = fsrs::review(Some(&s), true, day);
        s = fsrs::review(Some(&s), false, 101 * day);
        s = fsrs::review(Some(&s), true, 103 * day);
        assert_eq!(st["a"], s);
        assert_eq!(st["b"].reps, 1);
    }

    #[test]
    fn append_after_torn_line() {
        let dir = fixture();
        let log = dir.join("logs/j2.jsonl");
        let mut s = fs::read_to_string(&log).unwrap();
        let n = s.lines().count();
        s.push_str(r#"{"t":17960"#); // power lost mid-write
        fs::write(&log, &s).unwrap();
        let mut st = Store::open_at(&dir);
        let before = st.replay().len();
        st.append(&Event::review(1796100000, "zzzzzzzz", true));
        let after = st.replay();
        assert_eq!(after.len(), before + 1);
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), n + 2);
        let _ = fs::remove_dir_all(dir);
    }
}
