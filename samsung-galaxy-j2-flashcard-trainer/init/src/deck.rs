//! Decks from the SD card: `flashcards/decks/<deck-id>.json`, written by the PC
//! (`scripts/sync.py`; the format is described in ~/vault/flashcards/README.md).

use crate::gfx::Rgb;
use serde::Deserialize;
use std::fs;
use std::path::Path;

pub struct Card {
    pub id: String,
    /// Card text, see `md.rs`.
    pub front: String,
    pub back: String,
}

pub struct Deck {
    pub key: String,
    pub name: String,
    pub native: String,
    pub accent: Rgb,
    pub cards: Vec<Card>,
}

#[derive(Deserialize)]
struct DeckFile {
    name: String,
    #[serde(default)]
    native: String,
    accent: Option<String>,
    cards: Vec<CardFile>,
}

#[derive(Deserialize)]
struct CardFile {
    id: Option<String>,
    front: String,
    back: String,
    #[serde(default)]
    suspended: bool,
}

/// Used for decks without an `accent`.
const PALETTE: [u32; 6] = [0xF5A524, 0x12A594, 0x3E63DD, 0x8E4EC6, 0xE54D2E, 0x46A758];

fn parse_hex(s: &str) -> Option<Rgb> {
    let h = s.strip_prefix('#')?;
    (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten().map(Rgb::hex)
}

/// All decks in `dir`, sorted by file name. Unreadable files are skipped (and
/// logged); so are suspended cards and cards the PC hasn't given an ID yet.
pub fn load(dir: &Path) -> Vec<Deck> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect())
        .unwrap_or_default();
    files.sort();
    let mut decks = Vec::new();
    for p in files {
        let key = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let parsed = fs::read(&p).map_err(|e| e.to_string())
            .and_then(|b| serde_json::from_slice::<DeckFile>(&b).map_err(|e| e.to_string()));
        let f = match parsed {
            Ok(f) => f,
            Err(e) => {
                crate::log(&format!("deck {key}: {e}"));
                continue;
            }
        };
        let accent = f.accent.as_deref().and_then(parse_hex)
            .unwrap_or(Rgb::hex(PALETTE[decks.len() % PALETTE.len()]));
        let cards = f.cards.into_iter()
            .filter(|c| !c.suspended)
            .filter_map(|c| Some(Card { id: c.id?, front: c.front, back: c.back }))
            .collect();
        decks.push(Deck { key, name: f.name, native: f.native, accent, cards });
    }
    decks
}

#[cfg(test)]
mod tests {
    #[test]
    fn fixture_decks() {
        let decks = super::load(&crate::store::fixture().join("decks"));
        assert!(decks.len() >= 3);
        let mut ids = std::collections::HashSet::new();
        for d in &decks {
            assert!(!d.cards.is_empty(), "{}", d.key);
            for c in &d.cards {
                assert!(ids.insert(c.id.clone()), "duplicate id {}", c.id);
            }
        }
        // suspended and ID-less cards are skipped, unknown fields ignored
        let t = decks.iter().find(|d| d.key == "test").expect("test deck");
        assert_eq!(t.cards.len(), 2);
        assert_eq!(t.accent, crate::gfx::Rgb::hex(super::PALETTE[decks.iter().position(|d| d.key == "test").unwrap() % 6]));
    }

    #[test]
    fn missing_dir() {
        assert!(super::load(std::path::Path::new("/nonexistent/decks")).is_empty());
    }
}
