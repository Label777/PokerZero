//! Builds the bucket tables.
//!
//! * Flop and turn: the exact distribution of river strength over all runouts,
//!   as a vector of sorted equal-mass quantiles; k-means with the squared
//!   2-Wasserstein (earth mover's) distance.
//! * River: strength on this board together with equity against eight preflop
//!   groups of the opponent (OCHS), see [`river_feature`]; k-means, L2.
//!
//! Centroids are fitted on a sample of hands from the training boards only and
//! then every class is assigned to its nearest centroid.

use crate::boards::{canonical_boards, Board, Split};
use crate::index::{indexer, SIZES};
use crate::kmeans::{self, KMeans};
use crate::par;
use crate::strength::{
    opponent_groups, pairs, preflop, Futures, Ranges, Scratch, LANES, MAX2, PAIRS,
};
use crate::table::{Table, TableMeta, FEATURES};
use crate::util::mix;
use pz_engine::{Rng, Street};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct Params {
    pub buckets: usize,
    pub seed: u64,
    /// Approximate number of training hands per street.
    pub points: usize,
    pub max_iter: usize,
    pub threads: usize,
}

impl Default for Params {
    fn default() -> Params {
        Params {
            buckets: 200,
            seed: 1,
            points: 500_000,
            max_iter: 100,
            threads: 1,
        }
    }
}

const NONE: u8 = 255;

/// Dimension of the feature vector. Flop and turn vectors have 47 and 46 real
/// coordinates and zero padding.
fn dim(street: Street) -> usize {
    if street == Street::River {
        RIVER_DIM
    } else {
        48
    }
}

/// Sorted future strengths averaged in equal slices: 46 rivers after the turn,
/// 1081 = 47 * 23 runouts after the flop.
pub fn quantile_feature(values: &mut [u16]) -> [f32; 48] {
    values.sort_unstable();
    let slice = if values.len() == 1081 { 23 } else { 1 };
    let mut out = [0f32; 48];
    for (o, c) in out.iter_mut().zip(values.chunks_exact(slice)) {
        let sum: u32 = c.iter().map(|&v| v as u32).sum();
        *o = sum as f32 / (slice * MAX2) as f32;
    }
    out
}

pub const RIVER_DIM: usize = 16;
/// Weights of squared differences in the river feature, chosen on validation
/// boards (see README); a coordinate of an opponent group weighs 1.
const EQUITY_WEIGHT: f32 = 16.0;
const TOP_WEIGHT: f32 = 32.0;
/// "Strongest `q` of all hands on this board".
const TOP: [f32; 4] = [0.6, 0.35, 0.2, 0.1];

/// River feature of a hand from its equity `e` against a random hand and `eq`
/// against the opponent groups.
///
/// The groups are fixed before the flop, but the hands an opponent really has
/// on the river were filtered by the board. So the feature also has `e` itself
/// and the equity against the strongest 60, 35, 20 and 10% of hands on this
/// board. The latter is taken as `max(0, 1 - (1 - e) / q)`, exact up to ties and
/// cards the two hands share.
pub fn river_feature(e: f32, eq: &[f32; LANES]) -> [f32; RIVER_DIM] {
    let mut out = [0f32; RIVER_DIM];
    out[..LANES].copy_from_slice(eq);
    // Four equal coordinates instead of one keep the search bound in
    // `KMeans::nearest` tight.
    out[LANES..LANES + 4].fill(e * (EQUITY_WEIGHT / 4.0).sqrt());
    for (o, q) in out[LANES + 4..].iter_mut().zip(TOP) {
        *o = (1.0 - (1.0 - e) / q).max(0.0) * (TOP_WEIGHT / 4.0).sqrt();
    }
    out
}

/// Calls `f(pair, feature)` for the pairs of a board accepted by `want`.
fn features(
    street: Street,
    board: u64,
    ranges: &Ranges,
    mut want: impl FnMut(usize) -> bool,
    mut f: impl FnMut(usize, &[f32]),
) {
    let mut s = Scratch::default();
    if street == Street::River {
        let mut e = [0f32; PAIRS];
        s.uniform(board, |i, v| e[i] = v as f32 / MAX2 as f32);
        s.ranges(board, ranges, |i, eq| {
            if want(i) {
                f(i, &river_feature(e[i], &eq))
            }
        });
    } else {
        let mut fut = Futures::new(board, &mut s);
        for i in 0..PAIRS {
            if pairs()[i].mask & board == 0 && want(i) {
                f(i, &quantile_feature(fut.of(i)));
            }
        }
    }
}

fn training_boards(boards: &[Board]) -> Vec<Board> {
    boards
        .iter()
        .copied()
        .filter(|b| b.split() == Split::Train)
        .collect()
}

fn train(street: Street, boards: &[Board], ranges: &Ranges, p: &Params) -> (KMeans, usize) {
    let boards = training_boards(boards);
    let per_board = p.points.div_ceil(boards.len()).min(1000);
    let parts = par::map_progress(boards.len(), p.threads, Some("training hands"), |t| {
        let b = boards[t];
        // Distinct random hands; the board's weight makes the sample follow
        // the real frequency of deals.
        let mut rng = Rng::new(mix(p.seed ^ mix(b.mask)));
        let mut chosen = vec![false; PAIRS];
        let mut left = per_board;
        while left > 0 {
            let i = rng.below(PAIRS as u32) as usize;
            if !chosen[i] && pairs()[i].mask & b.mask == 0 {
                chosen[i] = true;
                left -= 1;
            }
        }
        let mut data = Vec::with_capacity(per_board * dim(street));
        features(
            street,
            b.mask,
            ranges,
            |i| chosen[i],
            |_, x| data.extend_from_slice(x),
        );
        data
    });
    let weight: Vec<f32> = boards
        .iter()
        .flat_map(|b| std::iter::repeat_n(b.weight as f32, per_board))
        .collect();
    let data = parts.concat();
    let seed = mix(p.seed ^ (street as u64) << 32);
    let km = kmeans::fit(
        &data,
        &weight,
        dim(street),
        p.buckets,
        p.max_iter,
        seed,
        p.threads,
    );
    (km, weight.len())
}

/// Builds the table of one postflop street. `ranges` are the opponent groups.
pub fn build_street(street: Street, ranges: &Ranges, p: &Params) -> Table {
    assert!((1..=254).contains(&p.buckets), "between 1 and 254 buckets");
    let start = Instant::now();
    let boards = canonical_boards(street.board_len() as u32);
    let (km, points) = train(street, &boards, ranges, p);
    eprintln!(
        "  {street:?}: k-means on {points} hands, {} iterations, objective {:.6} -> {:.6}, reseeded {}, {:.1} s",
        km.history.len(),
        km.history[0],
        km.history.last().unwrap(),
        km.reseeded,
        start.elapsed().as_secs_f64()
    );
    let data = assign(street, &boards, ranges, &km, p.threads);
    // `Table::new` also fails if a class was never reached.
    Table::new(
        TableMeta {
            street,
            buckets: p.buckets as u32,
            seed: p.seed,
            feature: feature_kind(street),
            dim: dim(street) as u32,
            points: points as u64,
            max_iter: p.max_iter as u32,
            iterations: km.history.len() as u32,
            objective: *km.history.last().unwrap(),
        },
        data,
    )
}

/// Feature kind of the tables this version builds.
pub fn feature_kind(street: Street) -> u32 {
    *FEATURES[street as usize].last().unwrap()
}

/// Buckets of all classes; [`NONE`] for those that `boards` do not reach.
fn assign(
    street: Street,
    boards: &[Board],
    ranges: &Ranges,
    km: &KMeans,
    threads: usize,
) -> Vec<u8> {
    let n = SIZES[street as usize] as usize;
    let table: Vec<AtomicU8> = std::iter::repeat_with(|| AtomicU8::new(NONE))
        .take(n)
        .collect();
    par::map_progress(boards.len(), threads, Some("all hands"), |t| {
        let b = boards[t].mask;
        // Hands of different canonical boards never share a class, so only
        // repeats within this board have to be skipped.
        let index: Vec<u32> = pairs()
            .iter()
            .map(|p| {
                if p.mask & b == 0 {
                    indexer().index_masks(p.mask, b)
                } else {
                    0
                }
            })
            .collect();
        let slot = |i: usize| &table[index[i] as usize];
        features(
            street,
            b,
            ranges,
            |i| slot(i).load(Ordering::Relaxed) == NONE,
            |i, x| slot(i).store(km.nearest(x).0 as u8, Ordering::Relaxed),
        );
    });
    table.into_iter().map(|x| x.into_inner()).collect()
}

/// The opponent groups used by the river features for this seed.
pub fn river_groups(p: &Params) -> ([u8; 169], Ranges) {
    opponent_groups(&preflop(p.threads), mix(p.seed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::cards_of;

    /// The slow reference: every step of the feature written out plainly.
    fn slow_feature(street: Street, hole: u64, board: u64, ranges: &Ranges) -> Vec<f32> {
        use pz_engine::{evaluate, CardSet};
        let set = |m: u64| -> CardSet { cards_of(m).into_iter().collect() };
        // Doubled wins against opponents of non-zero weight, and their number.
        let play = |b: u64, w: &dyn Fn(usize) -> u32| {
            let me = evaluate(set(b | hole));
            let (mut won, mut n) = (0, 0);
            for (i, p) in pairs().iter().enumerate() {
                if p.mask & (b | hole) == 0 && w(i) > 0 {
                    let he = evaluate(set(b | p.mask));
                    won += 2 * (me > he) as u32 + (me == he) as u32;
                    n += 2;
                }
            }
            (won, n)
        };
        if street == Street::River {
            let e = play(board, &|_| 1).0 as f32 / MAX2 as f32;
            let eq = std::array::from_fn(|l| {
                let (won, n) = play(board, &|i| ranges[i][l] as u32);
                if n == 0 {
                    e
                } else {
                    won as f32 / n as f32
                }
            });
            return river_feature(e, &eq).to_vec();
        }
        let mut v: Vec<u32> = crate::strength::runouts(board)
            .into_iter()
            .filter(|r| r & hole == 0)
            .map(|r| play(board | r, &|_| 1).0)
            .collect();
        v.sort_unstable();
        let mut out: Vec<f32> = v
            .chunks(if street == Street::Flop { 23 } else { 1 })
            .map(|c| c.iter().sum::<u32>() as f32 / (c.len() * MAX2) as f32)
            .collect();
        out.resize(48, 0.0);
        out
    }

    /// From cards to the byte in the table: the bucket is the number of the
    /// centroid nearest to the slowly computed feature.
    #[test]
    fn table_holds_the_nearest_centroid() {
        let p = Params {
            buckets: 20,
            points: 1,
            max_iter: 5,
            seed: 1,
            threads: 2,
        };
        let ranges: Ranges = (0..PAIRS)
            .map(|i| std::array::from_fn(|l| (i % LANES == l) as u16))
            .collect();
        for street in [Street::Flop, Street::Turn, Street::River] {
            let boards = canonical_boards(street.board_len() as u32);
            let step = boards.len() / 3;
            let few: Vec<Board> = boards.into_iter().skip(step / 2).step_by(step).collect();
            let mut data = Vec::new();
            for b in &few {
                features(
                    street,
                    b.mask,
                    &ranges,
                    |i| i % 7 == 0,
                    |_, x| data.extend_from_slice(x),
                );
            }
            let n = data.len() / dim(street);
            let km = kmeans::fit(&data, &vec![1.0; n], dim(street), 20, 5, 1, 1);
            let table = assign(street, &few, &ranges, &km, p.threads);
            let mut seen = std::collections::BTreeSet::new();
            for b in &few {
                for q in pairs().iter().step_by(61).filter(|q| q.mask & b.mask == 0) {
                    let x = slow_feature(street, q.mask, b.mask, &ranges);
                    let got = table[indexer().index_masks(q.mask, b.mask) as usize] as usize;
                    // The reference may round differently, so allow a tie.
                    let d: Vec<f32> = (0..20)
                        .map(|c| {
                            km.center(c)
                                .iter()
                                .zip(&x)
                                .map(|(a, b)| (a - b).powi(2))
                                .sum()
                        })
                        .collect();
                    let best = d.iter().copied().fold(f32::INFINITY, f32::min);
                    assert!(d[got] <= best + 1e-5, "{street:?}: {got}, {d:?}");
                    seen.insert(got);
                }
            }
            assert!(seen.len() > 8, "{seen:?}");
        }
    }

    /// The same through [`build_street`], for a whole street.
    #[test]
    fn built_street_holds_the_nearest_centroid() {
        let p = Params {
            buckets: 20,
            points: 1,
            max_iter: 5,
            seed: 1,
            threads: 2,
        };
        let ranges = vec![[1; LANES]; PAIRS];
        let boards = canonical_boards(4);
        let table = build_street(Street::Turn, &ranges, &p);
        let (km, points) = train(Street::Turn, &boards, &ranges, &p);
        assert_eq!(table.meta().points, points as u64);
        for (b, q) in boards.iter().step_by(400).zip(pairs().iter().step_by(17)) {
            if q.mask & b.mask != 0 {
                continue;
            }
            let x = slow_feature(Street::Turn, q.mask, b.mask, &ranges);
            let got = table.get(indexer().index_masks(q.mask, b.mask));
            assert_eq!(got as usize, km.nearest_full(&x).0);
        }
    }

    #[test]
    fn quantiles_do_not_depend_on_order() {
        let mut up: Vec<u16> = (0..46).map(|i| i * 40).collect();
        let mut mixed: Vec<u16> = (0..46).map(|i| i * 17 % 46 * 40).collect();
        assert_ne!(up, mixed);
        let q = quantile_feature(&mut mixed);
        assert_eq!(q, quantile_feature(&mut up));
        assert_eq!((q[1], q[45], q[46]), (40.0 / 1980.0, 1800.0 / 1980.0, 0.0));
        let mut down: Vec<u16> = (0..1081).rev().collect();
        // The weakest 23 values are 0..=22 with mean 11.
        assert_eq!(quantile_feature(&mut down)[0], 11.0 / 1980.0);
    }

    /// Centroids must come from training boards only.
    #[test]
    fn fits_on_training_boards_only() {
        for street in [Street::Flop, Street::Turn, Street::River] {
            let all = canonical_boards(street.board_len() as u32);
            let train = training_boards(&all);
            // Counted here from the definition of the split, not through it.
            let is_train = |b: &&Board| mix(b.mask ^ 0x5EED_5B17) % 10 < 7;
            assert!(train.iter().eq(all.iter().filter(is_train)));
        }
        let p = Params {
            buckets: 5,
            points: 3000,
            max_iter: 2,
            ..Params::default()
        };
        let boards = &canonical_boards(3)[600..700];
        let ranges = vec![[1; LANES]; PAIRS];
        let (_, points) = train(Street::Flop, boards, &ranges, &p);
        let n = training_boards(boards).len();
        assert_eq!(points, n * 3000usize.div_ceil(n));
    }

    #[test]
    fn river_feature_by_hand() {
        let x = river_feature(0.9, &[0.25; LANES]);
        assert_eq!(x[..8], [0.25; 8]);
        assert_eq!(x[8..12], [1.8; 4]);
        // Against the top 60%, 35%, 20%, 10%: 5/6, 5/7, 1/2, 0, times sqrt(8).
        for (a, b) in x[12..].iter().zip([5.0 / 6.0, 5.0 / 7.0, 0.5, 0.0]) {
            assert!((a - b * 8f32.sqrt()).abs() < 1e-5, "{x:?}");
        }
    }
}
