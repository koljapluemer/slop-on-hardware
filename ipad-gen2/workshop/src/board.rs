//! The cabinet wall: units (cabinets and other things on the wall, by column)
//! and drawers, parsed from the embedded board.tsv (see tools/export.py),
//! and the search over it.

pub struct Unit {
    pub column: usize,
    pub id: String,
    pub cabinet: bool,
    pub rows: i32,
    pub cols: i32,
    pub note: String,
    /// Drawer grid on the wall photo (x, y, w, h in its pixels), if placed.
    pub at: Option<[f32; 4]>,
}

pub struct Drawer {
    pub unit: usize,
    pub row: i32, // 1-based
    pub col: i32,
    pub rs: i32,
    pub cs: i32,
    pub color: Sticker,
    pub label: String,
    pub en: String,
    pub syn: Vec<String>,
    hay_label: String,
    hay_rest: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sticker {
    None,
    White,
    Yellow,
    Blue,
    Green,
    Red,
    Other,
}

pub struct Board {
    pub columns: Vec<String>,
    pub units: Vec<Unit>,
    pub drawers: Vec<Drawer>,
    /// Size of the wall photo the `Unit::at` refer to.
    pub photo: Option<(i32, i32)>,
}

/// The wall photo (raw RGB, see tools/export.py), empty without one.
pub static WALL_RGB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/wall.rgb"));

/// Fold for matching: lower case, umlauts to their base letter, ß → ss,
/// Ω → ohm, µ → u, decimal comma → point, "4k7" → "4.7k", no spaces or
/// punctuation other than '.', so "4,7 kΩ" and "4k7" both become "4.7kohm"/"4.7k".
pub fn fold(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' | 'á' | 'à' | 'â' => out.push('a'),
            'ö' | 'ó' | 'ò' | 'ô' => out.push('o'),
            'ü' | 'ú' | 'ù' | 'û' => out.push('u'),
            'é' | 'è' | 'ê' => out.push('e'),
            'ß' => out.push_str("ss"),
            'ω' | 'Ω' => out.push_str("ohm"),
            'µ' | 'μ' => out.push('u'),
            ',' | '.' => out.push('.'),
            c if c.is_alphanumeric() => out.push(c),
            _ => {}
        }
    }
    // 4k7 / 4r7 / 2m2 → 4.7k / 4.7r / 2.2m (resistor shorthand)
    let b: Vec<char> = out.chars().collect();
    let mut res = String::new();
    let mut i = 0;
    while i < b.len() {
        if i + 2 < b.len()
            && b[i].is_ascii_digit()
            && matches!(b[i + 1], 'k' | 'r' | 'm')
            && b[i + 2].is_ascii_digit()
        {
            res.push(b[i]);
            res.push('.');
            res.push(b[i + 2]);
            if b[i + 1] != 'r' {
                res.push(b[i + 1]);
            }
            i += 3;
            continue;
        }
        res.push(b[i]);
        i += 1;
    }
    res
}

fn sticker(s: &str) -> Sticker {
    match s {
        "white" => Sticker::White,
        "yellow" => Sticker::Yellow,
        "blue" => Sticker::Blue,
        "green" => Sticker::Green,
        "red" => Sticker::Red,
        "other" => Sticker::Other,
        _ => Sticker::None,
    }
}

impl Board {
    pub fn parse(tsv: &str) -> Board {
        let mut b = Board { columns: Vec::new(), units: Vec::new(), drawers: Vec::new(), photo: None };
        for line in tsv.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let get = |i: usize| f.get(i).copied().unwrap_or("");
            let num = |i: usize| get(i).parse::<i32>().unwrap_or(0);
            match get(0) {
                "U" => {
                    let column = match b.columns.iter().position(|c| c == get(1)) {
                        Some(i) => i,
                        None => {
                            b.columns.push(get(1).to_string());
                            b.columns.len() - 1
                        }
                    };
                    b.units.push(Unit {
                        column,
                        id: get(2).to_string(),
                        cabinet: get(3) == "cabinet" && num(4) > 0 && num(5) > 0,
                        rows: num(4),
                        cols: num(5),
                        note: get(6).to_string(),
                        at: None,
                    });
                }
                "C" => {
                    let Some(unit) = b.units.iter().position(|u| u.id == get(1)) else { continue };
                    let u = &b.units[unit];
                    let (row, col) = (num(2), num(3));
                    if !u.cabinet || row < 1 || col < 1 || row > u.rows || col > u.cols {
                        continue;
                    }
                    let label = get(7).to_string();
                    let en = get(8).to_string();
                    let syn: Vec<String> = get(9).split('|').filter(|s| !s.is_empty()).map(String::from).collect();
                    let hay_rest = fold(&format!("{en} {}", syn.join(" ")));
                    b.drawers.push(Drawer {
                        unit,
                        row,
                        col,
                        rs: num(4).max(1).min(u.rows - row + 1),
                        cs: num(5).max(1).min(u.cols - col + 1),
                        color: sticker(get(6)),
                        hay_label: fold(&label),
                        hay_rest,
                        label,
                        en,
                        syn,
                    });
                }
                "I" if num(1) > 0 && num(2) > 0 => b.photo = Some((num(1), num(2))),
                "P" => {
                    let v: Vec<f32> = (2..6).filter_map(|i| get(i).parse().ok()).collect();
                    if let (Some(u), &[x, y, w, h]) = (b.units.iter_mut().find(|u| u.id == get(1)), &v[..]) {
                        if w > 0.0 && h > 0.0 {
                            u.at = Some([x, y, w, h]);
                        }
                    }
                }
                _ => {}
            }
        }
        b
    }

    /// The wall is shown as the photo only when every cabinet is placed on it.
    pub fn photo_complete(&self) -> bool {
        self.photo.is_some() && self.units.iter().all(|u| !u.cabinet || u.at.is_some())
    }

    /// Drawers matching every word of the query, best first: matches in the
    /// label itself beat English/synonym matches, a label starting with the
    /// first word beats one containing it, shorter labels beat longer.
    pub fn search(&self, q: &str) -> Vec<usize> {
        let words: Vec<String> = q.split_whitespace().map(fold).filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(i32, usize)> = Vec::new();
        for (i, d) in self.drawers.iter().enumerate() {
            if d.label.trim().is_empty() {
                continue;
            }
            let mut score = 0;
            let mut all = true;
            for (k, w) in words.iter().enumerate() {
                if let Some(p) = d.hay_label.find(w.as_str()) {
                    score += if p == 0 && k == 0 { 30 } else { 20 };
                } else if d.hay_rest.contains(w.as_str()) {
                    score += 8;
                } else {
                    all = false;
                    break;
                }
            }
            if all {
                score -= (d.label.chars().count() as i32 / 12).min(6);
                hits.push((score, i));
            }
        }
        hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        hits.into_iter().map(|(_, i)| i).collect()
    }

    pub fn place(&self, d: &Drawer) -> String {
        format!("{} · Reihe {} · Fach {}", self.units[d.unit].id, d.row, d.col)
    }

    pub fn n_cabinets(&self) -> usize {
        self.units.iter().filter(|u| u.cabinet).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding() {
        assert_eq!(fold("4,7 kΩ 47 kΩ"), "4.7kohm47kohm");
        assert_eq!(fold("4k7"), "4.7k");
        assert_eq!(fold("Schrumpfschläuche"), "schrumpfschlauche");
        assert_eq!(fold("Größe"), "grosse");
        assert_eq!(fold("2R2"), "2.2");
        assert_eq!(fold("100 µF"), "100uf");
    }

    #[test]
    fn search_ranks_label_first() {
        let tsv = "U\tA\tA1\tcabinet\t2\t2\t\n\
                   C\tA1\t1\t1\t1\t1\twhite\tKabel\tCables\twire\n\
                   C\tA1\t1\t2\t1\t1\twhite\tLitze\tStranded wire\tKabel|wire\n\
                   C\tA1\t2\t1\t1\t1\twhite\t4,7 kΩ 47 kΩ 470 kΩ\tResistors\t\n";
        let b = Board::parse(tsv);
        assert_eq!(b.search("kabel"), vec![0, 1]);
        assert_eq!(b.search("wire"), vec![0, 1]);
        assert_eq!(b.search("4k7"), vec![2]);
        assert_eq!(b.search("470k"), vec![2]);
        assert_eq!(b.search("4,7 k"), vec![2]);
        assert!(b.search("nichts").is_empty());
    }
}
