//! Boards up to a permutation of suits, and the split into training,
//! validation and test boards.

use crate::util::mix;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Board {
    /// Card mask (see [`crate::index::card_bit`]) with suit masks in
    /// non-increasing order.
    pub mask: u64,
    /// Number of real boards in the class.
    pub weight: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    Train,
    Validation,
    Test,
}

impl Board {
    /// 70% training, 10% validation, 20% test, by a hash of the class. All
    /// hands of a board are on the same side, so test boards are never seen
    /// when centroids or baseline thresholds are fitted.
    pub fn split(&self) -> Split {
        match mix(self.mask ^ 0x5EED_5B17) % 10 {
            0..=6 => Split::Train,
            7 => Split::Validation,
            _ => Split::Test,
        }
    }
}

/// All classes of boards of `n` cards, in a fixed order.
pub fn canonical_boards(n: u32) -> Vec<Board> {
    fn rec(suit: u32, max: u16, left: u32, m: [u16; 4], out: &mut Vec<Board>) {
        if suit == 4 {
            if left == 0 {
                let mask = (0..4).fold(0, |a, s| a | (m[s] as u64) << (16 * s));
                // 4! over the factorials of runs of equal suits.
                let (mut weight, mut run) = (24, 1);
                for s in 1..4 {
                    run = if m[s] == m[s - 1] { run + 1 } else { 1 };
                    weight /= run;
                }
                out.push(Board { mask, weight });
            }
            return;
        }
        for x in 0..=max {
            if x.count_ones() <= left {
                let mut m = m;
                m[suit as usize] = x;
                rec(suit + 1, x, left - x.count_ones(), m, out);
            }
        }
    }
    let mut out = Vec::new();
    rec(0, 0x1FFF, n, [0; 4], &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_weights() {
        for (n, classes, all) in [
            (3, 1755, 22_100),
            (4, 16_432, 270_725),
            (5, 134_459, 2_598_960),
        ] {
            let b = canonical_boards(n);
            assert_eq!(b.len(), classes);
            assert_eq!(b.iter().map(|b| b.weight).sum::<u32>(), all);
        }
    }
}
