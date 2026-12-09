//! Photos on userdata: `/mnt/userdata/gallery/NNNNNN.jpg` + `NNNNNN.json` (time, caption,
//! rotation). Deleting moves both files to `gallery/deleted/` (recoverable over adb).
//! A JPEG without a sidecar (pushed over adb to seed past projects) gets one on the next
//! scan: its time is the file's mtime, no caption, no rotation.

use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Captions are limited to this many characters (not bytes).
pub const MAX_CAPTION: usize = 80;
/// A photo can be deleted without the admin PIN this long after it was taken.
pub const FREE_DELETE_SECS: i64 = 600;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Meta {
    /// Unix time the photo was taken.
    pub t: i64,
    #[serde(default)]
    pub caption: String,
    /// Clockwise rotation (0/90/180/270) needed to show it upright.
    #[serde(default)]
    pub rot: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Photo {
    pub id: u32,
    pub meta: Meta,
}

impl Photo {
    /// No PIN needed: taken less than 10 minutes ago. A clock that went backwards
    /// (photo "in the future") does not count as recent.
    pub fn freely_deletable(&self, now: i64) -> bool {
        now.checked_sub(self.meta.t).is_some_and(|age| (0..FREE_DELETE_SECS).contains(&age))
    }
}

pub fn clip_caption(s: &str) -> String {
    s.trim().chars().take(MAX_CAPTION).collect()
}

pub struct Store {
    pub dir: PathBuf,
}

fn id_of(p: &Path, ext: &str) -> Option<u32> {
    let name = p.file_name()?.to_str()?;
    name.strip_suffix(ext)?.parse().ok()
}

/// Write via a temp file + fsync + rename, so a power cut leaves the old file or the new one.
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_file_name(format!("{}.tmp", path.file_name().unwrap().to_string_lossy()));
    let mut f = File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    if let Some(d) = path.parent() {
        File::open(d)?.sync_all()?;
    }
    Ok(())
}

impl Store {
    pub fn open(dir: impl Into<PathBuf>) -> Store {
        let dir = dir.into();
        if let Err(e) = fs::create_dir_all(dir.join("deleted")) {
            crate::log(&format!("store {}: {e}", dir.display()));
        }
        Store { dir }
    }

    fn jpg(&self, id: u32) -> PathBuf {
        self.dir.join(format!("{id:06}.jpg"))
    }

    fn json(&self, id: u32) -> PathBuf {
        self.dir.join(format!("{id:06}.json"))
    }

    pub fn image_path(&self, id: u32) -> PathBuf {
        self.jpg(id)
    }

    /// All photos, oldest id first. Adopts JPEGs that have no sidecar yet.
    pub fn scan(&self) -> Vec<Photo> {
        let Ok(rd) = fs::read_dir(&self.dir) else { return Vec::new() };
        let mut out = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()).map(str::to_lowercase).as_deref() != Some("jpg") {
                continue;
            }
            let Some(id) = id_of(&p, ".jpg").filter(|&id| self.jpg(id) == p) else {
                // a pushed file with any other name: give it the next id
                if let Some(ph) = self.adopt(&p) {
                    out.push(ph);
                }
                continue;
            };
            let meta = fs::read(self.json(id)).ok().and_then(|b| serde_json::from_slice::<Meta>(&b).ok());
            let meta = match meta {
                Some(m) => m,
                None => {
                    let m = Meta { t: mtime(&p), caption: String::new(), rot: 0 };
                    let _ = write_atomic(&self.json(id), &serde_json::to_vec(&m).unwrap());
                    m
                }
            };
            out.push(Photo { id, meta });
        }
        out.sort_by_key(|p| p.id);
        out.dedup_by_key(|p| p.id); // an adopted file can show up again under its new name
        out
    }

    fn adopt(&self, p: &Path) -> Option<Photo> {
        let id = self.next_id();
        let meta = Meta { t: mtime(p), caption: String::new(), rot: 0 };
        fs::rename(p, self.jpg(id)).ok()?;
        write_atomic(&self.json(id), &serde_json::to_vec(&meta).unwrap()).ok()?;
        crate::log(&format!("adopted {} as {id:06}", p.display()));
        Some(Photo { id, meta })
    }

    /// One past the highest id ever used, deleted photos included (ids are never reused).
    pub fn next_id(&self) -> u32 {
        let max = |d: &Path| {
            fs::read_dir(d).into_iter().flatten().flatten()
                .filter_map(|e| id_of(&e.path(), ".jpg").or_else(|| id_of(&e.path(), ".json")))
                .max()
        };
        max(&self.dir).max(max(&self.dir.join("deleted"))).map_or(1, |m| m + 1)
    }

    pub fn save(&self, jpeg: &[u8], t: i64, caption: &str, rot: u16) -> io::Result<Photo> {
        let id = self.next_id();
        let meta = Meta { t, caption: clip_caption(caption), rot };
        write_atomic(&self.json(id), &serde_json::to_vec(&meta).unwrap())?;
        write_atomic(&self.jpg(id), jpeg)?;
        Ok(Photo { id, meta })
    }

    /// Move the photo and its sidecar into `deleted/`.
    pub fn delete(&self, id: u32) -> io::Result<()> {
        let del = self.dir.join("deleted");
        fs::rename(self.jpg(id), del.join(format!("{id:06}.jpg")))?;
        let _ = fs::rename(self.json(id), del.join(format!("{id:06}.json")));
        let _ = File::open(&self.dir).and_then(|d| d.sync_all());
        Ok(())
    }
}

fn mtime(p: &Path) -> i64 {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(p).map_or(0, |m| m.mtime())
}

#[cfg(test)]
pub fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gallery-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_scan_delete() {
        let d = temp_dir("store");
        let st = Store::open(&d);
        let a = st.save(b"jpeg a", 1000, "  first  ", 90).unwrap();
        let b = st.save(b"jpeg b", 2000, "", 0).unwrap();
        assert_eq!((a.id, b.id), (1, 2));
        assert_eq!(a.meta.caption, "first");
        assert_eq!(st.scan(), vec![a.clone(), b.clone()]);
        st.delete(a.id).unwrap();
        assert_eq!(st.scan(), vec![b]);
        assert!(d.join("deleted/000001.jpg").exists() && d.join("deleted/000001.json").exists());
        // ids are not reused after a delete
        assert_eq!(st.save(b"c", 3000, "", 0).unwrap().id, 3);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn adopts_pushed_jpegs() {
        let d = temp_dir("adopt");
        let st = Store::open(&d);
        fs::write(d.join("IMG_1234.JPG"), b"x").unwrap();
        fs::write(d.join("000007.jpg"), b"y").unwrap();
        let ids: Vec<u32> = st.scan().iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&7) && d.join("000007.json").exists());
        assert!(!d.join("IMG_1234.JPG").exists());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn caption_limit_counts_chars() {
        let s = "ä".repeat(100);
        assert_eq!(clip_caption(&s).chars().count(), MAX_CAPTION);
    }

    #[test]
    fn free_delete_window() {
        let p = Photo { id: 1, meta: Meta { t: 10_000, caption: String::new(), rot: 0 } };
        assert!(p.freely_deletable(10_000));
        assert!(p.freely_deletable(10_599));
        assert!(!p.freely_deletable(10_600));
        assert!(!p.freely_deletable(9_000)); // clock went backwards
    }
}
