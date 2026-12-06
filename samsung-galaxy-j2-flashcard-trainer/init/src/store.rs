//! Learning state on the SD card: /mnt/sd/flashcards/<deck>.tsv (atomic
//! rewrite after every answer) plus an append-only reviews.log.

use crate::fsrs::CardState;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

pub struct Store {
    dir: PathBuf,
    pub ok: bool,
}

impl Store {
    pub fn open() -> Store {
        let mut st = Store { dir: PathBuf::from("/mnt/sd/flashcards"), ok: false };
        st.ensure();
        st
    }

    /// Mount the SD card if needed and check that we can write to it.
    pub fn ensure(&mut self) -> bool {
        let mounted = fs::read_to_string("/proc/mounts")
            .map_or(false, |m| m.lines().any(|l| l.split(' ').nth(1) == Some("/mnt/sd")));
        if !mounted {
            if let Err(e) = crate::mount("/dev/mmcblk1p1", "/mnt/sd", "vfat", None) {
                crate::log(&format!("mount sd: {e}"));
                self.ok = false;
                return false;
            }
        }
        self.ok = fs::create_dir_all(&self.dir).is_ok() && fs::write(self.dir.join(".probe"), b"ok").is_ok();
        self.ok
    }

    pub fn load(&self, key: &str) -> HashMap<String, CardState> {
        let mut m = HashMap::new();
        let Ok(s) = fs::read_to_string(self.dir.join(format!("{key}.tsv"))) else { return m };
        for l in s.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() != 7 {
                continue;
            }
            let p = || -> Option<CardState> {
                Some(CardState {
                    s: f[1].parse().ok()?,
                    d: f[2].parse().ok()?,
                    due: f[3].parse().ok()?,
                    last: f[4].parse().ok()?,
                    reps: f[5].parse().ok()?,
                    lapses: f[6].parse().ok()?,
                })
            };
            if let Some(c) = p() {
                m.insert(f[0].to_string(), c);
            }
        }
        m
    }

    pub fn save(&mut self, key: &str, m: &HashMap<String, CardState>) {
        let mut out = String::new();
        for (id, c) in m {
            out.push_str(&format!("{id}\t{}\t{}\t{}\t{}\t{}\t{}\n", c.s, c.d, c.due, c.last, c.reps, c.lapses));
        }
        self.write_atomic(&format!("{key}.tsv"), out.as_bytes());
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

    pub fn log(&mut self, line: &str) {
        if !self.ok {
            return;
        }
        let r = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("reviews.log"))
            .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()));
        if r.is_err() {
            self.ok = false;
        }
    }
}
