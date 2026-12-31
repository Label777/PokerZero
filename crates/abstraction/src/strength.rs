//! Exact showdown strength of every pair of hole cards on a river board.
//!
//! All 1081 pairs are ranked and sorted once. While walking up the order we
//! keep, in total and per card, how many opponent pairs are already beaten.
//! For a hand `ab` the beaten pairs that do not share a card with it are
//! `total - with[a] - with[b]`: a pair with both cards is the hand itself.
//! This is O(n log n) per board instead of 1081 * 990 comparisons.

use crate::boards::canonical_boards;
use crate::index::{card_bit, indexer};
use crate::util::mix;
use crate::{kmeans, par};
use pz_engine::{evaluate, Card, CardSet};
use std::sync::OnceLock;

/// Pairs of cards; pair `(a, b)`, `a < b`, has number `b (b - 1) / 2 + a`.
pub const PAIRS: usize = 1326;
/// Opponent pairs left once a hand and a full board are known.
pub const OPPONENTS: u32 = 990;
/// Largest value of the doubled win count.
pub const MAX2: usize = 2 * OPPONENTS as usize;
pub const LANES: usize = 8;
/// For each pair, its weight (0 or 1) in each of eight opponent ranges.
pub type Ranges = Vec<[u16; LANES]>;

#[derive(Clone, Copy)]
pub struct Pair {
    pub a: u8,
    pub b: u8,
    pub mask: u64,
    pub set: CardSet,
    /// Preflop class, 0..169.
    pub class: u8,
}

pub fn pairs() -> &'static [Pair] {
    static P: OnceLock<Vec<Pair>> = OnceLock::new();
    P.get_or_init(|| {
        let mut v = Vec::with_capacity(PAIRS);
        for b in 0..52u8 {
            for a in 0..b {
                let c = [Card::from_index(a), Card::from_index(b)];
                let mask = card_bit(c[0]) | card_bit(c[1]);
                let class = indexer().index_masks(mask, 0) as u8;
                v.push(Pair {
                    a,
                    b,
                    mask,
                    set: c.into_iter().collect(),
                    class,
                });
            }
        }
        v
    })
}

fn board_set(mask: u64) -> CardSet {
    crate::index::cards_of(mask).into_iter().collect()
}

/// Work buffers, reused between boards.
#[derive(Default)]
pub struct Scratch {
    order: Vec<u64>,
}

impl Scratch {
    /// Fills `order` with `rank << 16 | pair`, ascending.
    fn sort(&mut self, board: u64) {
        let set = board_set(board);
        self.order.clear();
        self.order.extend(
            pairs()
                .iter()
                .enumerate()
                .filter(|(_, p)| p.mask & board == 0)
                .map(|(i, p)| (evaluate(set.union(p.set)).0 as u64) << 16 | i as u64),
        );
        self.order.sort_unstable();
    }

    /// Calls `f(pair, 2 * wins + ties)` for every pair, against one uniformly
    /// random opponent; the maximum is [`MAX2`].
    #[inline]
    pub fn uniform(&mut self, board: u64, mut f: impl FnMut(usize, u16)) {
        self.sort(board);
        let all = pairs();
        let (mut total, mut with) = (0i32, [0i32; 52]);
        for group in self.order.chunk_by(|x, y| x >> 16 == y >> 16) {
            // After the first loop the counters hold `2 * below + tied`.
            for &o in group {
                let p = &all[o as usize & 0xFFFF];
                with[p.a as usize] += 1;
                with[p.b as usize] += 1;
            }
            total += group.len() as i32;
            for &o in group {
                let i = o as usize & 0xFFFF;
                let p = &all[i];
                // The hand itself was counted once in total and twice in with.
                f(
                    i,
                    (total - with[p.a as usize] - with[p.b as usize] + 1) as u16,
                );
            }
            for &o in group {
                let p = &all[o as usize & 0xFFFF];
                with[p.a as usize] += 1;
                with[p.b as usize] += 1;
            }
            total += group.len() as i32;
        }
    }

    /// Calls `f(pair, equity)` with the equity against each range. If a range
    /// has no pair left because of visible cards, the equity against all pairs
    /// stands in for it.
    #[inline]
    pub fn ranges(&mut self, board: u64, w: &Ranges, mut f: impl FnMut(usize, [f32; LANES])) {
        let mut plain = [0u16; PAIRS];
        self.uniform(board, |i, v| plain[i] = v);
        let all = pairs();
        let add = |x: &mut [i16; LANES], y: &[u16; LANES]| {
            for l in 0..LANES {
                x[l] += y[l] as i16;
            }
        };
        let (mut size, mut size_with) = ([0i16; LANES], [[0i16; LANES]; 52]);
        for &o in &self.order {
            let i = o as usize & 0xFFFF;
            add(&mut size, &w[i]);
            add(&mut size_with[all[i].a as usize], &w[i]);
            add(&mut size_with[all[i].b as usize], &w[i]);
        }
        let (mut total, mut with) = ([0i16; LANES], [[0i16; LANES]; 52]);
        for group in self.order.chunk_by(|x, y| x >> 16 == y >> 16) {
            for pass in 0..2 {
                for &o in group {
                    let i = o as usize & 0xFFFF;
                    add(&mut total, &w[i]);
                    add(&mut with[all[i].a as usize], &w[i]);
                    add(&mut with[all[i].b as usize], &w[i]);
                }
                if pass == 1 {
                    break;
                }
                for &o in group {
                    let i = o as usize & 0xFFFF;
                    let (a, b) = (all[i].a as usize, all[i].b as usize);
                    let mut eq = [0f32; LANES];
                    for l in 0..LANES {
                        let me = w[i][l] as i16;
                        let win2 = total[l] - with[a][l] - with[b][l] + me;
                        let n2 = 2 * (size[l] - size_with[a][l] - size_with[b][l] + me);
                        eq[l] = if n2 == 0 {
                            plain[i] as f32 / MAX2 as f32
                        } else {
                            win2 as f32 / n2 as f32
                        };
                    }
                    f(i, eq);
                }
            }
        }
    }
}

/// The runouts that complete a flop or turn board (just the empty one for a
/// river board).
pub fn runouts(board: u64) -> Vec<u64> {
    let free: Vec<u64> = Card::deck()
        .iter()
        .map(|&c| card_bit(c))
        .filter(|b| b & board == 0)
        .collect();
    match board.count_ones() {
        5 => vec![0],
        4 => free,
        3 => (1..free.len())
            .flat_map(|i| (0..i).map(move |j| (i, j)))
            .map(|(i, j)| free[i] | free[j])
            .collect(),
        n => panic!("a board of {n} cards"),
    }
}

/// Doubled river win counts of every hand over all runouts of a flop or turn.
pub struct Futures {
    data: Vec<u16>,
    len: Vec<u16>,
    per_hand: usize,
}

impl Futures {
    pub fn new(board: u64, scratch: &mut Scratch) -> Futures {
        let per_hand = [1, 46, 1081][5 - board.count_ones() as usize];
        let mut f = Futures {
            data: vec![0; PAIRS * per_hand],
            len: vec![0; PAIRS],
            per_hand,
        };
        for r in runouts(board) {
            scratch.uniform(board | r, |i, v| {
                f.data[i * per_hand + f.len[i] as usize] = v;
                f.len[i] += 1;
            });
        }
        f
    }

    /// Values of one pair, unsorted. Empty if the pair touches the board.
    pub fn of(&mut self, pair: usize) -> &mut [u16] {
        let at = pair * self.per_hand;
        &mut self.data[at..at + self.len[pair] as usize]
    }
}

/// Distribution of river strength for the 169 preflop classes, exact.
pub struct Preflop {
    pub equity: [f64; 169],
    /// Mean strength in each of 48 equal slices of the sorted distribution.
    pub quantiles: Vec<[f32; 48]>,
}

pub fn preflop(threads: usize) -> Preflop {
    let boards = canonical_boards(5);
    let chunk = boards.len().div_ceil(64);
    let parts = par::map(64, threads, |t| {
        let mut h = vec![0u64; 169 * (MAX2 + 1)];
        let mut s = Scratch::default();
        let end = ((t + 1) * chunk).min(boards.len());
        for b in &boards[(t * chunk).min(end)..end] {
            s.uniform(b.mask, |i, v| {
                h[pairs()[i].class as usize * (MAX2 + 1) + v as usize] += b.weight as u64
            });
        }
        h
    });
    let mut hist = vec![0u64; 169 * (MAX2 + 1)];
    for p in parts {
        hist.iter_mut().zip(p).for_each(|(a, b)| *a += b);
    }
    let mut equity = [0.0; 169];
    let mut quantiles = Vec::new();
    for (c, h) in hist.chunks(MAX2 + 1).enumerate() {
        let n: u64 = h.iter().sum();
        let sum: u64 = h.iter().enumerate().map(|(v, k)| v as u64 * k).sum();
        equity[c] = sum as f64 / n as f64 / MAX2 as f64;
        // Slices of mass n in units of 1/48 of a hand.
        let mut q = [0f32; 48];
        let (mut slice, mut room, mut acc) = (0, n, 0u64);
        for (v, &k) in h.iter().enumerate() {
            let mut left = k * 48;
            while left > 0 {
                let take = left.min(room);
                acc += take * v as u64;
                left -= take;
                room -= take;
                if room == 0 {
                    q[slice] = (acc as f64 / n as f64 / MAX2 as f64) as f32;
                    slice += 1;
                    room = n;
                    acc = 0;
                }
            }
        }
        quantiles.push(q);
    }
    Preflop { equity, quantiles }
}

/// Splits the 169 classes into eight groups of similar strength distribution,
/// weakest first: the opponent groups of the river features.
pub fn opponent_groups(p: &Preflop, seed: u64) -> ([u8; 169], Ranges) {
    let mut weight = [0f32; 169];
    pairs().iter().for_each(|x| weight[x.class as usize] += 1.0);
    let data: Vec<f32> = p.quantiles.iter().flatten().copied().collect();
    // One k-means run may stop in a poor split, and the river buckets depend on
    // it a lot, so the best of 20 starts is taken.
    let km = (0..20)
        .map(|r| kmeans::fit(&data, &weight, 48, LANES, 100, mix(seed ^ r), 1))
        .min_by(|a, b| {
            a.history
                .last()
                .unwrap()
                .total_cmp(b.history.last().unwrap())
        })
        .unwrap();
    let group: [u8; 169] = std::array::from_fn(|c| km.nearest(&p.quantiles[c]).0 as u8);
    let ranges = pairs()
        .iter()
        .map(|x| std::array::from_fn(|l| (group[x.class as usize] as usize == l) as u16))
        .collect();
    (group, ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compares the sweep with the direct count over all opponents.
    #[test]
    fn matches_direct_enumeration() {
        let w: Ranges = (0..PAIRS)
            .map(|i| {
                std::array::from_fn(|l| mix((i * 8 + l) as u64).is_multiple_of(l as u64 + 1) as u16)
            })
            .collect();
        for board in ["2c7d9hJsKc", "AcKcQcJcTc", "AsAdAh2c2d", "5h6h7h8h2s"] {
            let mask = crate::index::mask_of(&Card::parse_many(board).unwrap());
            let set = board_set(mask);
            let rank: Vec<_> = pairs()
                .iter()
                .map(|p| {
                    if p.mask & mask == 0 {
                        evaluate(set.union(p.set)).0
                    } else {
                        0
                    }
                })
                .collect();
            let mut seen = 0;
            Scratch::default().ranges(mask, &w, |i, eq| {
                seen += 1;
                let (mut num, mut den) = ([0u32; LANES], [0u32; LANES]);
                for (j, p) in pairs().iter().enumerate() {
                    if p.mask & (mask | pairs()[i].mask) != 0 {
                        continue;
                    }
                    let s = if rank[i] > rank[j] {
                        2
                    } else {
                        (rank[i] == rank[j]) as u32
                    };
                    for l in 0..LANES {
                        num[l] += s * w[j][l] as u32;
                        den[l] += 2 * w[j][l] as u32;
                    }
                }
                assert_eq!(den[0] as usize, MAX2);
                for l in 0..LANES {
                    assert_eq!(eq[l], num[l] as f32 / den[l] as f32);
                }
            });
            assert_eq!(seen, 1081);
        }
    }

    /// Turn distribution against a direct count, and a well-known number.
    #[test]
    fn distributions() {
        let parse = |s: &str| crate::index::mask_of(&Card::parse_many(s).unwrap());
        for (hand, board) in [
            ("AhKh", "Qh7h2c9d"),
            ("2c2d", "AsKsQsJs"),
            ("Td9d", "8d7d6d5d"),
        ] {
            let (h, b) = (parse(hand), parse(board));
            let i = pairs().iter().position(|p| p.mask == h).unwrap();
            let mut got = Futures::new(b, &mut Scratch::default()).of(i).to_vec();
            got.sort_unstable();
            let mut want: Vec<u16> = runouts(b)
                .into_iter()
                .filter(|r| r & h == 0)
                .map(|r| {
                    let me = evaluate(board_set(b | r | h));
                    pairs()
                        .iter()
                        .filter(|p| p.mask & (b | r | h) == 0)
                        .map(|p| {
                            let he = evaluate(board_set(b | r | p.mask));
                            2 * (me > he) as u16 + (me == he) as u16
                        })
                        .sum()
                })
                .collect();
            want.sort_unstable();
            assert_eq!(got, want);
        }
        let p = preflop(2);
        let class = |s: &str| pairs().iter().find(|p| p.mask == parse(s)).unwrap().class as usize;
        // Published all-in equities against a random hand: AA 85.20%, 32o 32.30%.
        assert!((p.equity[class("AsAh")] - 0.8520).abs() < 1e-4);
        assert!((p.equity[class("3s2h")] - 0.3230).abs() < 1e-4);
        for (q, e) in p.quantiles.iter().zip(p.equity) {
            assert!((q.iter().map(|&x| x as f64).sum::<f64>() / 48.0 - e).abs() < 1e-6);
            assert!(q.is_sorted());
        }
    }

    #[test]
    fn futures_have_all_runouts() {
        for (b, n) in [("2c7d9h", 1081), ("2c7d9hJs", 46)] {
            let mask = crate::index::mask_of(&Card::parse_many(b).unwrap());
            let mut f = Futures::new(mask, &mut Scratch::default());
            for (i, p) in pairs().iter().enumerate() {
                assert_eq!(f.of(i).len(), if p.mask & mask == 0 { n } else { 0 });
            }
        }
    }
}
