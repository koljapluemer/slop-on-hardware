//! Minimal Arabic shaping for fontdue, which has none: picks contextual forms
//! from the Presentation Forms-B block, forms lam-alef ligatures, attaches
//! harakat to their base letter and reverses into visual (left-to-right) order.
//! Enough for the built-in deck: whole strings are treated as one RTL run.

pub fn is_arabic(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Harakat, tanween, shadda, sukun, superscript alef: drawn on the previous letter.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x064B..=0x065F | 0x0670)
}

/// Marks that go under the letter (kasra, kasratan, hamza below).
pub fn is_below(c: char) -> bool {
    matches!(c as u32, 0x064D | 0x0650 | 0x0655 | 0x0656)
}

/// First presentation form (isolated) and number of forms: 1 = non-joining,
/// 2 = joins on the right only (iso, fin), 4 = dual-joining (iso, fin, ini, med).
fn forms(c: char) -> Option<(u32, u32)> {
    let u = c as u32;
    Some(match u {
        0x0621 => (0xFE80, 1),
        0x0622 => (0xFE81, 2),
        0x0623 => (0xFE83, 2),
        0x0624 => (0xFE85, 2),
        0x0625 => (0xFE87, 2),
        0x0626 => (0xFE89, 4),
        0x0627 => (0xFE8D, 2),
        0x0628 => (0xFE8F, 4),
        0x0629 => (0xFE93, 2),
        0x062A..=0x062E => (0xFE95 + 4 * (u - 0x062A), 4),
        0x062F..=0x0632 => (0xFEA9 + 2 * (u - 0x062F), 2),
        0x0633..=0x063A => (0xFEB1 + 4 * (u - 0x0633), 4),
        0x0641..=0x0647 => (0xFED1 + 4 * (u - 0x0641), 4),
        0x0648 => (0xFEED, 2),
        0x0649 => (0xFEEF, 2),
        0x064A => (0xFEF1, 4),
        _ => return None,
    })
}

/// Index of the lam-alef ligature for the alef variant after a lam.
fn lam_alef(c: char) -> Option<u32> {
    match c {
        'آ' => Some(0),
        'أ' => Some(1),
        'إ' => Some(2),
        'ا' => Some(3),
        _ => None,
    }
}

/// Visual-order glyph clusters (base char, marks on it), or None if `s` has no Arabic.
pub fn shape(s: &str) -> Option<Vec<(char, Vec<char>)>> {
    if !s.chars().any(is_arabic) {
        return None;
    }
    // logical clusters
    let mut cl: Vec<(char, Vec<char>)> = Vec::new();
    for c in s.chars() {
        match cl.last_mut() {
            Some(last) if is_mark(c) => last.1.push(c),
            _ => cl.push((c, Vec::new())),
        }
    }
    let joins_right = |c: char| forms(c).is_some_and(|f| f.1 >= 2);
    let mut out = Vec::with_capacity(cl.len());
    let mut prev_dual = false; // previous glyph connects to its left (to us)
    let mut i = 0;
    while i < cl.len() {
        let (c, mut marks) = cl[i].clone();
        let right = prev_dual && joins_right(c);
        if c == 'ل' {
            if let Some(k) = cl.get(i + 1).and_then(|n| lam_alef(n.0)) {
                marks.extend_from_slice(&cl[i + 1].1);
                let g = 0xFEF5 + 2 * k + u32::from(right);
                out.push((char::from_u32(g).unwrap(), marks));
                prev_dual = false;
                i += 2;
                continue;
            }
        }
        let g = match forms(c) {
            Some((iso, 4)) => {
                let left = cl.get(i + 1).is_some_and(|n| joins_right(n.0));
                prev_dual = left;
                iso + match (right, left) {
                    (false, false) => 0,
                    (true, false) => 1,
                    (false, true) => 2,
                    (true, true) => 3,
                }
            }
            Some((iso, n)) => {
                prev_dual = false;
                iso + u32::from(right && n == 2)
            }
            None => {
                prev_dual = false;
                c as u32
            }
        };
        out.push((char::from_u32(g).unwrap(), marks));
        i += 1;
    }
    out.reverse();
    // canonical stacking: shadda sits directly on the letter, vowels on top
    for (_, m) in &mut out {
        m.sort_by_key(|&c| c != '\u{0651}');
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bases(s: &str) -> String {
        shape(s).unwrap().into_iter().map(|c| c.0).collect()
    }

    #[test]
    fn forms_and_ligatures() {
        // مرحبا: meem ini, reh fin, hah ini, beh med, alef fin -> reversed
        assert_eq!(bases("مرحبا"), "\u{FE8E}\u{FE92}\u{FEA3}\u{FEAE}\u{FEE3}");
        // لا alone and joined (بلا)
        assert_eq!(bases("لا"), "\u{FEFB}");
        assert_eq!(bases("بلا"), "\u{FEFC}\u{FE91}");
        // marks ride on their base and don't break joining; shadda first
        let v = shape("كَتِّر").unwrap();
        assert_eq!(v.len(), 3);
        assert_eq!(v[2], ('\u{FEDB}', vec!['\u{064E}']));
        assert_eq!(v[1], ('\u{FE98}', vec!['\u{0651}', '\u{0650}']));
        assert_eq!(v[0], ('\u{FEAE}', vec![]));
        assert!(shape("hello").is_none());
    }
}
