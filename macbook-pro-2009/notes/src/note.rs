//! A note file is a theadoc-core note, `notes/UUID.json`:
//! `{"kind": "note", "id": "UUID", "text": "Markdown", ...}`. The editor edits `text` only and
//! writes every other field (title, tags, related records, fields it doesn't know) back as it
//! found it, so notes stay intact when theadoc-desktop mirrors them to and from Olymp.

use serde_json::{Map, Value};
use std::fs;
use std::io;
use std::path::Path;

pub(crate) type Fields = Map<String, Value>;

/// notes are visible *.json files; dotfiles are temp files (ours and Syncthing's)
pub(crate) fn is_note(name: &str) -> bool {
    !name.starts_with('.') && name.ends_with(".json")
}

/// a new lowercase UUIDv4
pub(crate) fn new_id() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        // no entropy (never seen on Linux): fall back to the clock, still unique enough here
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        b[..16].copy_from_slice(&t.as_nanos().to_le_bytes());
    }
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// the fields of a new note
pub(crate) fn fresh(id: &str) -> Fields {
    let mut f = Fields::new();
    f.insert("kind".into(), "note".into());
    f.insert("id".into(), id.into());
    f
}

/// (text, fields) of a note file's bytes; None if it isn't a note object
pub(crate) fn parse(bytes: &[u8]) -> Option<(Vec<u8>, Fields)> {
    let Value::Object(fields) = serde_json::from_slice::<Value>(bytes).ok()? else { return None };
    if fields.get("kind").is_some_and(|k| k != "note") {
        return None;
    }
    let text = match fields.get("text") {
        Some(Value::String(t)) => t.as_bytes().to_vec(),
        None => Vec::new(),
        Some(_) => return None,
    };
    Some((text, fields))
}

pub(crate) fn read(path: &Path) -> io::Result<(Vec<u8>, Fields)> {
    parse(&fs::read(path)?).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a note"))
}

/// what the list shows and searches: the title (if any) above the text
pub(crate) fn display(text: &[u8], fields: &Fields) -> Vec<u8> {
    match fields.get("title").and_then(Value::as_str).map(str::trim) {
        Some(title) if !title.is_empty() => [title.as_bytes(), b"\n", text].concat(),
        _ => text.to_vec(),
    }
}

/// the file's bytes for these fields with this text
pub(crate) fn encode(fields: &Fields, text: &[u8]) -> Vec<u8> {
    let mut f = fields.clone();
    f.insert("text".into(), String::from_utf8_lossy(text).into_owned().into());
    let mut out = serde_json::to_vec_pretty(&Value::Object(f)).unwrap();
    out.push(b'\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_uuid_v4() {
        let id = new_id();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert!("89ab".contains(&id[19..20]));
        assert_ne!(new_id(), id);
    }

    #[test]
    fn edits_keep_unknown_fields() {
        let (text, fields) = parse(br#"{"kind":"note","id":"x","text":"old","tags":["a"],"future":{"k":1}}"#).unwrap();
        assert_eq!(text, b"old");
        let v: Value = serde_json::from_slice(&encode(&fields, b"new")).unwrap();
        assert_eq!(v["text"], "new");
        assert_eq!(v["tags"][0], "a");
        assert_eq!(v["future"]["k"], 1);
    }

    #[test]
    fn non_notes_are_refused() {
        assert!(parse(b"plain text").is_none());
        assert!(parse(br#"{"kind":"card","id":"x"}"#).is_none());
        assert!(parse(br#"{"kind":"note","text":3}"#).is_none());
        assert_eq!(parse(br#"{"kind":"note","id":"x"}"#).unwrap().0, b"");
    }

    #[test]
    fn titles_show_above_the_text() {
        let (text, fields) = parse(br#"{"kind":"note","id":"x","title":" T ","text":"body"}"#).unwrap();
        assert_eq!(display(&text, &fields), b"T\nbody");
    }
}
