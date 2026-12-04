//! FSRS-5 scheduler (default parameters, desired retention 0.9).
//! Two ratings only: Wrong = Again (1), Correct = Good (3).

const W: [f32; 19] = [
    0.40255, 1.18385, 3.173, 15.69105, 7.1949, 0.5345, 1.4604, 0.0046, 1.54575, 0.1192,
    1.01925, 1.9395, 0.11, 0.29605, 2.2698, 0.2315, 2.9898, 0.51655, 0.6621,
];
const DECAY: f32 = -0.5;
const FACTOR: f32 = 19.0 / 81.0; // 0.9^(1/DECAY) - 1
pub const DAY: i64 = 86_400;
/// A failed card comes back after this many seconds.
pub const RELEARN_SECS: i64 = 60;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardState {
    pub s: f32,    // stability (days)
    pub d: f32,    // difficulty 1..10
    pub due: i64,  // unix seconds
    pub last: i64, // unix seconds of last review
    pub reps: u32,
    pub lapses: u32,
}

fn d0(g: f32) -> f32 {
    (W[4] - (W[5] * (g - 1.0)).exp() + 1.0).clamp(1.0, 10.0)
}

pub fn retrievability(elapsed_days: f32, s: f32) -> f32 {
    (1.0 + FACTOR * elapsed_days / s).powf(DECAY)
}

fn next_d(d: f32, g: f32) -> f32 {
    let damped = d + (-W[6] * (g - 3.0)) * (10.0 - d) / 9.0; // linear damping
    (W[7] * d0(4.0) + (1.0 - W[7]) * damped).clamp(1.0, 10.0) // mean reversion
}

/// With retention 0.9 the optimal interval equals the stability.
pub fn interval_days(s: f32) -> i64 {
    (s.round() as i64).clamp(1, 36_500)
}

pub fn review(prev: Option<&CardState>, good: bool, now: i64) -> CardState {
    let g = if good { 3.0 } else { 1.0 };
    let (s, d, reps, lapses) = match prev {
        None => (W[g as usize - 1], d0(g), 0, 0),
        Some(p) => {
            let t = (now - p.last).max(0) as f32 / DAY as f32;
            let s = if t < 1.0 {
                // same-day review (short-term stability update)
                p.s * (W[17] * (g - 3.0 + W[18])).exp()
            } else {
                let r = retrievability(t, p.s);
                if good {
                    p.s * (1.0
                        + W[8].exp() * (11.0 - p.d) * p.s.powf(-W[9]) * ((W[10] * (1.0 - r)).exp() - 1.0))
                } else {
                    (W[11] * p.d.powf(-W[12]) * ((p.s + 1.0).powf(W[13]) - 1.0) * (W[14] * (1.0 - r)).exp())
                        .min(p.s)
                }
            };
            (s, next_d(p.d, g), p.reps, p.lapses + u32::from(!good && p.reps > 0))
        }
    };
    let s = s.clamp(0.01, 36_500.0);
    let due = if good { now + interval_days(s) * DAY } else { now + RELEARN_SECS };
    CardState { s, d, due, last: now, reps: reps + 1, lapses }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_card_good_then_good_grows() {
        let a = review(None, true, 0);
        assert_eq!(interval_days(a.s), 3);
        let b = review(Some(&a), true, a.due);
        assert!(b.s > a.s * 2.0, "{b:?}");
        let c = review(Some(&b), false, b.due);
        assert!(c.s < b.s && c.due == b.due + RELEARN_SECS && c.lapses == 1);
    }
}
