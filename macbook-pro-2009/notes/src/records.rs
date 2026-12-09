//! Records of a type: `VAULT/TYPE/ID.json`, one record per file, checked against
//! `VAULT/TYPE/schema.json` on every write. Same rules as notes: new ids are UTC zettelkasten
//! ids, temp files are dotfiles, and a record changed on disk since the view last listed it is
//! kept as a `.sync-conflict-` copy before ours is written.
//!
//! The editor's notes are a type too, `notes`: theadoc-core notes, `notes/UUID.json` with
//! `{"kind": "note", "id": "UUID", "text": "...", ...}` (see note.rs), checked against a built-in
//! schema (NOTES_SCHEMA) that lets theadoc's other note fields through. The host sets `kind` and
//! `id` from the file name, and a new note gets a UUID instead of a zettelkasten id. Views get
//! the same access as the editor: they can read, write and delete any note. That is deliberate:
//! a view is code the user put on the Mac to work on their vault, and the safeguards that
//! protect the editor (stamps, conflict copies, delete only what was seen) protect views' writes
//! the same way.

use super::*;
use serde_json::{json, Value};

/// the schema of the first structured type; the installer and demo mode put it in place
pub(super) const TODOS_SCHEMA: &str = include_str!("../assets/todos.schema.json");

/// the editor's own notes, as records
const NOTES: &str = "notes";
const NOTES_SCHEMA: &str = r#"{"type": "object", "properties": {"kind": {"enum": ["note"]},
    "id": {"type": "string"}, "text": {"type": "string"}, "title": {"type": "string"}}}"#;

/// every record is a JSON file
fn ext(_ty: &str) -> &'static str {
    "json"
}

/// what a write or delete says back to the view (the numbers are part of the host API)
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Status {
    Refused = 1, // not JSON, doesn't fit the schema, or the folder has no usable schema
    Io = 2,
    BadName = 3, // type or id the host doesn't allow
    Changed = 4, // delete: the record changed since it was listed; list again
}

pub(super) struct Records {
    vault: PathBuf,
    seen: HashMap<PathBuf, Option<Stamp>>, // each record as the view last listed or wrote it
}

/// a type is a plain folder name in the vault: [a-z0-9_-]+
fn type_ok(ty: &str) -> bool {
    !ty.is_empty() && ty.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

/// an id is a file stem: no dotfiles, no paths
fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id != "schema"
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl Records {
    pub(super) fn new(vault: &Path) -> Records {
        Records { vault: vault.to_owned(), seen: HashMap::new() }
    }

    fn dir(&self, ty: &str) -> Result<PathBuf, Status> {
        type_ok(ty).then(|| self.vault.join(ty)).ok_or(Status::BadName)
    }

    fn path(&self, ty: &str, id: &str) -> Result<PathBuf, Status> {
        let dir = self.dir(ty)?;
        id_ok(id).then(|| dir.join(format!("{id}.{}", ext(ty)))).ok_or(Status::BadName)
    }

    /// the type's record files, newest first: (id, path)
    fn files(&self, ty: &str) -> Result<Vec<(String, PathBuf)>, Status> {
        let dir = self.dir(ty)?;
        let mut files: Vec<(SystemTime, String, PathBuf)> = Vec::new();
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(ext(ty)).and_then(|n| n.strip_suffix('.')) else { continue };
            if !id_ok(id) || !e.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let mtime = e.metadata().and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
            files.push((mtime, id.to_owned(), e.path()));
        }
        files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        Ok(files.into_iter().map(|(_, id, path)| (id, path)).collect())
    }

    /// one record file as the view sees it (null if unreadable); from now on it counts as seen
    fn record(&mut self, _ty: &str, path: &Path) -> Value {
        let version = stamp(path);
        let bytes = fs::read(path).ok();
        self.seen.insert(path.to_owned(), version);
        bytes.and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null)
    }

    /// `[{"id", "conflict", "record"}]`, newest first; a file that isn't JSON has record null
    pub(super) fn list(&mut self, ty: &str) -> Result<Vec<u8>, Status> {
        let mut out = Vec::new();
        for (id, path) in self.files(ty)? {
            let record = self.record(ty, &path);
            out.push(json!({"id": id, "conflict": id.contains(".sync-conflict-"), "record": record}));
        }
        Ok(serde_json::to_vec(&out).unwrap())
    }

    /// just the ids, newest first, one per line: for types too big to list whole
    pub(super) fn ids(&self, ty: &str) -> Result<Vec<u8>, Status> {
        let ids: Vec<String> = self.files(ty)?.into_iter().map(|(id, _)| id).collect();
        Ok(ids.join("\n").into_bytes())
    }

    /// one record as JSON (null if unreadable); Changed if it's gone
    pub(super) fn read(&mut self, ty: &str, id: &str) -> Result<Vec<u8>, Status> {
        let path = self.path(ty, id)?;
        if !path.is_file() {
            return Err(Status::Changed);
        }
        Ok(serde_json::to_vec(&self.record(ty, &path)).unwrap())
    }

    /// write a record; an empty id makes a new one. Returns the id.
    pub(super) fn write(&mut self, ty: &str, id: &str, json: &[u8]) -> Result<String, Status> {
        let dir = self.dir(ty)?;
        let path = match (id.is_empty(), ty == NOTES) {
            (true, true) => dir.join(format!("{}.json", note::new_id())),
            (true, false) => new_id_path(&dir, ext(ty)),
            (false, _) => self.path(ty, id)?,
        };
        let schema: Value = if ty == NOTES {
            serde_json::from_str(NOTES_SCHEMA).unwrap()
        } else {
            fs::read(dir.join("schema.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .ok_or(Status::Refused)?
        };
        schema::check_schema(&schema).map_err(|_| Status::Refused)?;
        let mut value: Value = serde_json::from_slice(json).map_err(|_| Status::Refused)?;
        if ty == NOTES {
            let Value::Object(fields) = &mut value else { return Err(Status::Refused) };
            let id = path.file_stem().unwrap().to_string_lossy().into_owned();
            fields.insert("kind".into(), "note".into());
            fields.insert("id".into(), id.into());
        }
        schema::validate(&schema, &value).map_err(|_| Status::Refused)?;
        let disk = stamp(&path);
        if disk.is_some() && self.seen.get(&path) != Some(&disk) {
            // someone else's version we never showed: keep it beside ours
            fs::rename(&path, conflict_path(&path)).map_err(|_| Status::Io)?;
        }
        let mut data = serde_json::to_vec_pretty(&value).unwrap();
        data.push(b'\n');
        write_atomic(&path, &data).map_err(|_| Status::Io)?;
        self.seen.insert(path.clone(), stamp(&path));
        Ok(path.file_stem().unwrap().to_string_lossy().into_owned())
    }

    /// delete a record, unless it changed since the view listed it
    pub(super) fn delete(&mut self, ty: &str, id: &str) -> Result<(), Status> {
        let path = self.path(ty, id)?;
        let disk = stamp(&path);
        if disk.is_none() {
            return Ok(());
        }
        if self.seen.get(&path) != Some(&disk) {
            return Err(Status::Changed);
        }
        fs::remove_file(&path).map_err(|_| Status::Io)?;
        self.seen.remove(&path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> (tempfile::TempDir, Records) {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("todos")).unwrap();
        fs::write(d.path().join("todos/schema.json"), TODOS_SCHEMA).unwrap();
        let r = Records::new(d.path());
        (d, r)
    }

    fn files(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d.join("todos"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn write_list_and_refuse() {
        let (d, mut r) = vault();
        let id = r.write("todos", "", br#"{"title":"milk","done":false}"#).unwrap();
        assert_eq!(id.len(), "YYYYMMDDHHMM".len());
        let list: Value = serde_json::from_slice(&r.list("todos").unwrap()).unwrap();
        assert_eq!(list[0]["id"], id.as_str());
        assert_eq!(list[0]["record"]["title"], "milk");
        assert_eq!(list.as_array().unwrap().len(), 1, "schema.json is not a record");
        assert_eq!(r.write("todos", &id, br#"{"done":false}"#), Err(Status::Refused));
        assert_eq!(r.write("todos", &id, b"not json"), Err(Status::Refused));
        assert_eq!(r.write("notes", "", b"[]"), Err(Status::Refused), "a note is an object");
        assert_eq!(r.write("../x", "", b"{}"), Err(Status::BadName));
        assert_eq!(r.write("todos", "../x", b"{}"), Err(Status::BadName));
        assert_eq!(r.write("todos", "schema", b"{}"), Err(Status::BadName));
        assert_eq!(r.write("other", "", b"{}"), Err(Status::Refused), "no schema, no writes");
        assert_eq!(files(d.path()), vec![format!("{id}.json"), "schema.json".into()]);
    }

    #[test]
    fn change_elsewhere_keeps_both() {
        let (d, mut r) = vault();
        let id = r.write("todos", "", br#"{"title":"a","done":false}"#).unwrap();
        let path = d.path().join(format!("todos/{id}.json"));
        fs::write(&path, br#"{"title":"theirs, longer","done":true}"#).unwrap();
        r.write("todos", &id, br#"{"title":"ours","done":false}"#).unwrap();
        let names = files(d.path());
        assert_eq!(names.len(), 3, "{names:?}");
        let theirs = names.iter().find(|n| n.contains(".sync-conflict-") && n.ends_with("-mac.json")).unwrap();
        assert!(fs::read_to_string(d.path().join("todos").join(theirs)).unwrap().contains("theirs"));
        let list: Value = serde_json::from_slice(&r.list("todos").unwrap()).unwrap();
        assert!(list.as_array().unwrap().iter().any(|e| e["conflict"] == true));
    }

    #[test]
    fn notes_are_core_notes() {
        let (d, mut r) = vault();
        fs::create_dir(d.path().join("notes")).unwrap();
        let old = "5c1e8a0e-3f4b-4d2a-9b7c-2e6f8a9d0b13";
        fs::write(d.path().join(format!("notes/{old}.json")),
            format!(r#"{{"kind":"note","id":"{old}","text":"hello\nworld","tags":["x"]}}"#)).unwrap();
        let id = r.write("notes", "", br#"{"text":"new note\n"}"#).unwrap();
        assert_eq!(id.len(), 36);
        let new: Value = serde_json::from_slice(&fs::read(d.path().join(format!("notes/{id}.json"))).unwrap()).unwrap();
        assert_eq!(new, json!({"kind": "note", "id": id, "text": "new note\n"}));
        let list: Value = serde_json::from_slice(&r.list("notes").unwrap()).unwrap();
        let listed = list.as_array().unwrap().iter().find(|e| e["id"] == old).unwrap();
        assert_eq!(listed["record"]["tags"], json!(["x"]));
        // a view's read-merge-write keeps fields it doesn't know; the host owns kind and id
        let mut record: Value = serde_json::from_slice(&r.read("notes", old).unwrap()).unwrap();
        record["text"] = "edited".into();
        record["id"] = "forged".into();
        r.write("notes", old, &serde_json::to_vec(&record).unwrap()).unwrap();
        let back: Value = serde_json::from_slice(&r.read("notes", old).unwrap()).unwrap();
        assert_eq!((back["id"].as_str(), back["text"].as_str(), &back["tags"]), (Some(old), Some("edited"), &json!(["x"])));
        assert_eq!(r.write("notes", &id, br#"{"text":3}"#), Err(Status::Refused));
        assert_eq!(r.write("notes", &id, br#"{"kind":"card","text":"x"}"#.as_slice()).map(|_| ()), Ok(()));
        assert!(!d.path().join("notes/schema.json").exists());
        assert_eq!(r.ids("notes").unwrap().split(|&b| b == b'\n').count(), 2);
        assert_eq!(r.read("notes", "gone"), Err(Status::Changed));
        r.delete("notes", old).unwrap();
        assert!(!d.path().join(format!("notes/{old}.json")).exists());
    }

    #[test]
    fn delete_only_what_was_seen() {
        let (d, mut r) = vault();
        let id = r.write("todos", "", br#"{"title":"a","done":false}"#).unwrap();
        fs::write(d.path().join(format!("todos/{id}.json")), br#"{"title":"b, changed","done":false}"#).unwrap();
        assert_eq!(r.delete("todos", &id), Err(Status::Changed));
        r.list("todos").unwrap();
        r.delete("todos", &id).unwrap();
        assert_eq!(files(d.path()), vec!["schema.json"]);
    }
}
