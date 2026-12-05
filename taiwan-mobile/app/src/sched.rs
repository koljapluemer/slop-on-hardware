//! What to ask next: theadoc's `pickStep` (src/views/brain-atlas/scheduler.mjs) without the
//! introduction cards. A new region (next in curriculum order) is asked as a plain question; its
//! first answer is its first review. Distractor: any one other region, not the target's own
//! members or composites.
use crate::fsrs::{retrievability, CardState, DAY};
use std::collections::HashMap;

/// A new region may come only while at most this many are due...
pub const MAX_DUE_FOR_NEW: usize = 3;
/// ...and then with this chance (always while nothing has been learned).
pub const NEW_CHANCE: f32 = 0.4;
/// The last regions asked are not asked again while others are available.
pub const RECENT: usize = 2;

/// `order`: region indices in curriculum order. `cards`: state per region index.
pub fn pick(order: &[usize], cards: &HashMap<usize, CardState>, recent: &[usize], now: i64, rnd: f32) -> usize {
    let mut due: Vec<(i64, usize)> = cards.iter().filter(|(_, c)| c.due <= now).map(|(&r, c)| (c.due, r)).collect();
    due.sort();
    let next_new = order.iter().copied().find(|r| !cards.contains_key(r));
    if let Some(r) = next_new {
        if due.len() <= MAX_DUE_FOR_NEW && (cards.is_empty() || rnd < NEW_CHANCE) {
            return r;
        }
    }
    if let Some(&(_, r)) = due.iter().find(|(_, r)| !recent.contains(r)) {
        return r;
    }
    let weakest = cards
        .iter()
        .filter(|(r, _)| !recent.contains(r))
        .map(|(&r, c)| (retrievability((now - c.last).max(0) as f32 / DAY as f32, c.s), r))
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    weakest.map(|(_, r)| r).or(due.first().map(|&(_, r)| r)).or(next_new).unwrap_or(order[0])
}

/// One random other region that is not `related` to the target.
pub fn distractor(n: usize, target: usize, related: impl Fn(usize, usize) -> bool, rnd: u64) -> usize {
    let pool: Vec<usize> = (0..n).filter(|&j| !related(target, j)).collect();
    pool[(rnd % pool.len() as u64) as usize]
}

/// xorshift64*, seeded from the clock.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    pub fn f32(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsrs::review;

    #[test]
    fn first_question_is_first_in_curriculum() {
        assert_eq!(pick(&[5, 3, 9], &HashMap::new(), &[], 0, 0.99), 5);
    }

    #[test]
    fn failed_card_comes_back_when_due_and_not_recent() {
        let mut cards = HashMap::new();
        cards.insert(5, review(None, false, 0)); // due at 60 s
        cards.insert(3, review(None, true, 0)); // due in days
        // too early: new region 9? no: 0.99 > NEW_CHANCE, nothing due -> weakest not recent
        assert_eq!(pick(&[5, 3, 9], &cards, &[5], 10, 0.99), 3);
        // due and not recent -> asked
        assert_eq!(pick(&[5, 3, 9], &cards, &[3], 61, 0.99), 5);
        // with luck a new one comes instead (at most 3 due)
        assert_eq!(pick(&[5, 3, 9], &cards, &[3], 61, 0.1), 9);
    }

    #[test]
    fn many_due_blocks_new() {
        let mut cards = HashMap::new();
        for r in 0..4 {
            cards.insert(r, review(None, false, 0));
        }
        let order: Vec<usize> = (0..10).collect();
        let r = pick(&order, &cards, &[], 100, 0.0);
        assert!(r < 4, "{r}");
    }

    #[test]
    fn distractor_never_related() {
        let related = |a: usize, b: usize| a == b || (a == 0 && b == 1);
        for s in 0..100 {
            let d = distractor(5, 0, related, s);
            assert!(d != 0 && d != 1);
        }
    }
}
