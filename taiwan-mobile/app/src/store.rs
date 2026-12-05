//! Learning state on the phone's FAT "internal SD" (intsd, mmcblk0p19), mounted at /mnt/data:
//! x5brain/state.tsv (region id + FSRS state, atomic rewrite after every answer) and an
//! append-only x5brain/reviews.log. Android's userdata is left alone.
use crate::fsrs::CardState;
use std::collections::HashMap;
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

const DEV: &str = "/dev/mmcblk0p19";
const MNT: &str = "/mnt/data";

pub struct Store {
    dir: PathBuf,
    pub ok: bool,
}

impl Store {
    /// `dir` overrides the location (host runs); on the phone intsd is mounted first.
    pub fn open(dir: Option<&str>) -> Store {
        let dir = match dir {
            Some(d) => PathBuf::from(d),
            None => {
                mount_intsd();
                PathBuf::from(MNT).join("x5brain")
            }
        };
        let ok = fs::create_dir_all(&dir).is_ok() && fs::write(dir.join(".probe"), b"ok").is_ok();
        if !ok {
            crate::log(&format!("store {}: not writable, progress will not be kept", dir.display()));
        }
        Store { dir, ok }
    }

    pub fn load(&self) -> HashMap<String, CardState> {
        let mut m = HashMap::new();
        let Ok(s) = fs::read_to_string(self.dir.join("state.tsv")) else { return m };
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

    pub fn save(&mut self, m: &HashMap<String, CardState>) {
        if !self.ok {
            return;
        }
        let mut ids: Vec<&String> = m.keys().collect();
        ids.sort();
        let mut out = String::new();
        for id in ids {
            let c = &m[id];
            out.push_str(&format!("{id}\t{}\t{}\t{}\t{}\t{}\t{}\n", c.s, c.d, c.due, c.last, c.reps, c.lapses));
        }
        let (tmp, dst) = (self.dir.join("state.tsv.tmp"), self.dir.join("state.tsv"));
        let r = (|| -> io::Result<()> {
            let mut f = File::create(&tmp)?;
            f.write_all(out.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, &dst)
        })();
        if let Err(e) = r {
            crate::log(&format!("save: {e}"));
        }
    }

    /// One line per graded answer: unix time, region, 1/0, the option picked.
    pub fn log(&mut self, line: &str) {
        if !self.ok {
            return;
        }
        let r = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("reviews.log"))
            .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()).and_then(|_| f.sync_data()));
        if let Err(e) = r {
            crate::log(&format!("reviews.log: {e}"));
        }
    }
}

fn mount_intsd() {
    let mounted = fs::read_to_string("/proc/mounts").map_or(false, |m| m.lines().any(|l| l.split(' ').nth(1) == Some(MNT)));
    if mounted {
        return;
    }
    let _ = fs::create_dir_all(MNT);
    let (src, dst, ty) = (CString::new(DEV).unwrap(), CString::new(MNT).unwrap(), CString::new("vfat").unwrap());
    let r = unsafe { libc::mount(src.as_ptr(), dst.as_ptr(), ty.as_ptr(), libc::MS_NOATIME, std::ptr::null()) };
    if r != 0 {
        crate::log(&format!("mount {DEV}: {}", io::Error::last_os_error()));
    }
}
