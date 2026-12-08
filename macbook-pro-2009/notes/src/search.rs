use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

use crate::dec;

pub struct Word {
    text: String,
    pub start: usize,
    pub end: usize,
}

pub fn words(bytes: &[u8]) -> Vec<Word> {
    let mut result = Vec::new();
    let mut word = None::<Word>;
    let mut offset = 0;
    while offset < bytes.len() {
        let (c, size) = dec(bytes, offset);
        if c.is_alphanumeric() {
            let item = word.get_or_insert_with(|| Word {
                text: String::new(),
                start: offset,
                end: offset,
            });
            item.text
                .extend(c.to_lowercase().nfd().filter(|c| !is_combining_mark(*c)));
            item.end = offset + size;
        } else if is_combining_mark(c) {
            if let Some(item) = &mut word {
                item.end = offset + size;
            }
        } else if let Some(item) = word.take() {
            result.push(item);
        }
        offset += size;
    }
    result.extend(word);
    result
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rank(u8, usize);

fn word_rank(query: &str, word: &str) -> Option<u8> {
    if word == query {
        return Some(0);
    }
    if word.starts_with(query) {
        return Some(1);
    }
    let mut letters = word.chars();
    if query.chars().count() >= 2 && query.chars().all(|c| letters.any(|w| w == c)) {
        return Some(2);
    }
    None
}

pub struct Hit {
    pub rank: Rank,
    pub start: usize,
    pub end: usize,
}

pub fn best(query: &[Word], body: &[Word]) -> Option<Hit> {
    let first = query.first()?;
    let mut best: Option<Hit> = None;
    for (i, start) in body.iter().enumerate() {
        let Some(initial) = word_rank(&first.text, &start.text) else {
            continue;
        };
        // Try each tier separately so a loose early match cannot hide a stronger passage.
        for tier in initial..=2 {
            let mut j = i + 1;
            let limit = body.len().min(i + query.len() + 8);
            for part in &query[1..] {
                if tier == 0 {
                    if j >= limit || body[j].text != part.text {
                        j = 0;
                        break;
                    }
                    j += 1;
                } else {
                    let Some(next) = (j..limit).find(|&k| {
                        body[k].end - start.start <= 320
                            && word_rank(&part.text, &body[k].text).is_some_and(|rank| rank <= tier)
                    }) else {
                        j = 0;
                        break;
                    };
                    j = next + 1;
                }
            }
            if j == 0 {
                continue;
            }
            let end = body[j - 1].end;
            if query.len() > 1 && end - start.start > 320 {
                continue;
            }
            let rank = Rank(tier, j - i);
            if best.as_ref().is_none_or(|hit| rank < hit.rank) {
                best = Some(Hit {
                    rank,
                    start: start.start,
                    end,
                });
            }
            break;
        }
    }
    best
}
