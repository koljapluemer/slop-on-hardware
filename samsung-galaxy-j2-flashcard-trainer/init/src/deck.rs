//! Built-in decks (TSV: target, transcription, english).

use crate::gfx::Rgb;

pub struct Card {
    pub target: &'static str,
    pub trans: &'static str,
    pub english: &'static str,
}

pub struct Deck {
    pub key: &'static str,
    pub name: &'static str,
    pub native: &'static str,
    pub accent: Rgb,
    pub cards: Vec<Card>,
}

fn parse(s: &'static str) -> Vec<Card> {
    s.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let mut it = l.split('\t');
            Some(Card { target: it.next()?.trim(), trans: it.next()?.trim(), english: it.next()?.trim() })
        })
        .collect()
}

pub fn all() -> Vec<Deck> {
    vec![
        Deck { key: "mandarin", name: "Mandarin", native: "中文", accent: Rgb::hex(0xF5A524),
               cards: parse(include_str!("../decks/mandarin.tsv")) },
        Deck { key: "vietnamese", name: "Vietnamese", native: "Tiếng Việt", accent: Rgb::hex(0x12A594),
               cards: parse(include_str!("../decks/vietnamese.tsv")) },
        Deck { key: "italian", name: "Italian", native: "Italiano", accent: Rgb::hex(0x3E63DD),
               cards: parse(include_str!("../decks/italian.tsv")) },
        Deck { key: "russian", name: "Russian", native: "Русский", accent: Rgb::hex(0x8E4EC6),
               cards: parse(include_str!("../decks/russian.tsv")) },
        Deck { key: "levantine", name: "Levantine", native: "عربي شامي", accent: Rgb::hex(0xE54D2E),
               cards: parse(include_str!("../decks/levantine.tsv")) },
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn decks_parse() {
        for d in super::all() {
            assert!(d.cards.len() >= 240, "{} has {}", d.key, d.cards.len());
            let mut seen = std::collections::HashSet::new();
            for c in &d.cards {
                assert!(!c.target.is_empty() && !c.english.is_empty(), "{}: {}", d.key, c.target);
                // progress is keyed by target
                assert!(seen.insert(c.target), "{}: duplicate {}", d.key, c.target);
            }
        }
    }
}
