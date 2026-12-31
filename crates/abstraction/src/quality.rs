//! Quality of the buckets on held-out boards.
//!
//! # Fixed before the first measurement
//! * **Hands.** All hole cards on held-out boards (see
//!   [`crate::boards::Board::split`]): neither the centroids nor the baseline
//!   thresholds were fitted on them. Hands are weighted by how often they are
//!   dealt.
//! * **Main metric, "decision error".** For a hand take its value in pots when
//!   it can call or fold on the river against a bet of `b` pots,
//!   `E[max(equity * (1 + 2b) - b, 0)]`, for `b` = 0 (showdown without a bet),
//!   0.5, 1 and 2 and for eight opponent ranges ([`test_ranges`]). A solver
//!   that sees only the bucket plays the bucket average, so the error of a hand
//!   is the mean over these 32 numbers of `|value - bucket average|`. It is
//!   neither the k-means objective (squared distance of strength quantiles or
//!   of equity against the eight training groups) nor uses its opponent groups.
//! * **Bucket averages** come from the other half of the held-out boards.
//! * **Baseline.** The same number of equal-frequency buckets by mean equity
//!   against a random hand, thresholds from training boards.
//! * **Interval.** Paired difference per hand, normal 95% interval with boards
//!   as clusters, because hands of one board are not independent.
//!
//! For information the main metric is also split by bet size. Also reported: the error in mean equity, where the baseline is strong by
//! construction, and the error in the features the buckets were built on
//! (earth mover's distance between strength distributions on flop and turn,
//! equity against the eight training groups on the river).

use crate::boards::{canonical_boards, Board, Split};
use crate::par;
use crate::strength::{pairs, runouts, Preflop, Ranges, Scratch, LANES, MAX2, PAIRS};
use crate::table::CardAbstraction;
use crate::util::mix;
use pz_engine::Street;

pub const BETS: [f32; 4] = [0.0, 0.5, 1.0, 2.0];
const VALUES: usize = LANES * BETS.len();
const BINS: usize = 50;

pub const RANGE_NAMES: [&str; LANES] = [
    "any two",
    "top 10%",
    "top 30%",
    "pocket pairs",
    "both ten or higher",
    "any ace",
    "suited, gap up to 2",
    "middle 30-70%",
];

/// For each preflop class, the share of all pairs with a higher equity against
/// a random hand.
pub fn share_above(p: &Preflop) -> [f64; 169] {
    let mut order: Vec<usize> = (0..169).collect();
    order.sort_by(|&a, &b| p.equity[b].total_cmp(&p.equity[a]));
    let mut combos = [0u32; 169];
    pairs().iter().for_each(|x| combos[x.class as usize] += 1);
    let mut above = [0f64; 169];
    let mut sum = 0;
    for c in order {
        above[c] = sum as f64 / PAIRS as f64;
        sum += combos[c];
    }
    above
}

/// Opponent ranges of the main metric. "Top" is by preflop equity against a
/// random hand.
pub fn test_ranges(p: &Preflop) -> Ranges {
    let above = share_above(p);
    pairs()
        .iter()
        .map(|x| {
            let (r, s) = ([x.a / 4, x.b / 4], [x.a % 4, x.b % 4]);
            let top = above[x.class as usize];
            [
                true,
                top < 0.1,
                top < 0.3,
                r[0] == r[1],
                r[0] >= 8 && r[1] >= 8,
                r[1] == 12,
                s[0] == s[1] && r[1] - r[0] <= 3,
                (0.3..0.7).contains(&top),
            ]
            .map(|b| b as u16)
        })
        .collect()
}

/// Up to `cap` boards of a split, chosen by hash.
pub fn pick(street: Street, split: Split, cap: usize) -> Vec<Board> {
    let mut b = canonical_boards(street.board_len() as u32);
    b.retain(|b| b.split() == split);
    b.sort_by_key(|b| mix(b.mask ^ 0xB0A2D));
    b.truncate(cap);
    b
}

/// Equal-frequency thresholds on mean equity; bucket = thresholds `<= x`.
pub fn baseline_thresholds(street: Street, buckets: usize, cap: usize, threads: usize) -> Vec<f64> {
    let boards = pick(street, Split::Train, cap);
    let parts = par::map(boards.len(), threads, |t| {
        let (mut sum, mut n) = (vec![0u64; PAIRS], vec![0u64; PAIRS]);
        let mut s = Scratch::default();
        for r in runouts(boards[t].mask) {
            s.uniform(boards[t].mask | r, |i, v| {
                sum[i] += v as u64;
                n[i] += 1;
            });
        }
        (0..PAIRS)
            .filter(|&i| n[i] > 0)
            .map(|i| {
                (
                    sum[i] as f64 / (n[i] * MAX2 as u64) as f64,
                    boards[t].weight as u64,
                )
            })
            .collect::<Vec<_>>()
    });
    let mut all = parts.concat();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: u64 = all.iter().map(|x| x.1).sum();
    let mut out = Vec::new();
    let mut acc = 0;
    for (x, w) in all {
        while out.len() + 1 < buckets && acc * buckets as u64 >= (out.len() as u64 + 1) * total {
            out.push(x);
        }
        acc += w;
    }
    out
}

/// Held-out hands with everything the metrics need, stored flat.
struct Sample {
    board: Vec<u32>,
    weight: Vec<f64>,
    ours: Vec<u8>,
    base: Vec<u8>,
    value: Vec<f32>,
    feature: Vec<f32>,
    equity: Vec<f32>,
    feature_dim: usize,
}

fn collect(
    street: Street,
    boards: &[Board],
    cards: &CardAbstraction,
    thresholds: &[f64],
    test: &Ranges,
    training: &Ranges,
    threads: usize,
) -> Sample {
    let river = street == Street::River;
    let feature_dim = if river { LANES } else { BINS };
    let parts = par::map_progress(boards.len(), threads, Some("held-out hands"), |t| {
        let board = boards[t].mask;
        let mut value = vec![[0f32; VALUES]; PAIRS];
        let mut feature = vec![0f32; PAIRS * feature_dim];
        let (mut equity, mut n) = (vec![0f64; PAIRS], vec![0u32; PAIRS]);
        let mut s = Scratch::default();
        for r in runouts(board) {
            s.ranges(board | r, test, |i, eq| {
                for (b, bet) in BETS.iter().enumerate() {
                    for l in 0..LANES {
                        value[i][b * LANES + l] += (eq[l] * (1.0 + 2.0 * bet) - bet).max(0.0);
                    }
                }
                // Lane 0 is the random opponent.
                equity[i] += eq[0] as f64;
                n[i] += 1;
                if !river {
                    let bin = ((eq[0] * BINS as f32) as usize).min(BINS - 1);
                    feature[i * BINS + bin] += 1.0;
                }
            });
        }
        if river {
            s.ranges(board, training, |i, eq| {
                feature[i * LANES..(i + 1) * LANES].copy_from_slice(&eq);
            });
        }
        let mut out = Sample {
            board: vec![],
            weight: vec![],
            ours: vec![],
            base: vec![],
            value: vec![],
            feature: vec![],
            equity: vec![],
            feature_dim,
        };
        for i in (0..PAIRS).filter(|&i| n[i] > 0) {
            let k = n[i] as f32;
            let e = equity[i] / k as f64;
            out.board.push(t as u32);
            out.weight.push(boards[t].weight as f64);
            out.ours
                .push(cards.bucket_masks(street, pairs()[i].mask, board) as u8);
            out.base.push(thresholds.partition_point(|&x| x <= e) as u8);
            out.value.extend(value[i].iter().map(|v| v / k));
            let f = &feature[i * feature_dim..(i + 1) * feature_dim];
            if river {
                out.feature.extend(f);
            } else {
                // Cumulative: the mean absolute difference of two such vectors
                // is the earth mover's distance between the histograms.
                let mut acc = 0.0;
                out.feature.extend(f.iter().map(|x| {
                    acc += x / k;
                    acc
                }));
            }
            out.equity.push(e as f32);
        }
        out
    });
    let mut all = Sample {
        board: vec![],
        weight: vec![],
        ours: vec![],
        base: vec![],
        value: vec![],
        feature: vec![],
        equity: vec![],
        feature_dim,
    };
    for p in parts {
        all.board.extend(p.board);
        all.weight.extend(p.weight);
        all.ours.extend(p.ours);
        all.base.extend(p.base);
        all.value.extend(p.value);
        all.feature.extend(p.feature);
        all.equity.extend(p.equity);
    }
    all
}

/// Mean absolute deviation of each hand from its bucket's average over the
/// other half of the boards. Also returns how many hands had an empty bucket
/// there and used the overall average.
fn deviations(s: &Sample, bucket: &[u8], x: &[f32], dim: usize) -> (Vec<f64>, usize) {
    const B: usize = 256;
    let mut sum = vec![0f64; 2 * B * dim];
    let mut mass = vec![0f64; 2 * B];
    for i in 0..bucket.len() {
        let c = (s.board[i] as usize & 1) * B + bucket[i] as usize;
        mass[c] += s.weight[i];
        for (a, v) in sum[c * dim..(c + 1) * dim].iter_mut().zip(&x[i * dim..]) {
            *a += s.weight[i] * *v as f64;
        }
    }
    let total: f64 = mass.iter().sum();
    let mean: Vec<f64> = (0..dim)
        .map(|d| (0..2 * B).map(|c| sum[c * dim + d]).sum::<f64>() / total)
        .collect();
    let mut lost = 0;
    let dev = (0..bucket.len())
        .map(|i| {
            let c = (s.board[i] as usize & 1 ^ 1) * B + bucket[i] as usize;
            let v = &x[i * dim..(i + 1) * dim];
            let e: f64 = if mass[c] > 0.0 {
                v.iter()
                    .zip(&sum[c * dim..])
                    .map(|(v, a)| (*v as f64 - a / mass[c]).abs())
                    .sum()
            } else {
                lost += 1;
                v.iter()
                    .zip(&mean)
                    .map(|(v, a)| (*v as f64 - a).abs())
                    .sum()
            };
            e / dim as f64
        })
        .collect();
    (dev, lost)
}

#[derive(Clone, Copy, Debug)]
pub struct Comparison {
    pub ours: f64,
    pub baseline: f64,
    /// Baseline minus ours: positive means our buckets are better.
    pub difference: f64,
    pub low: f64,
    pub high: f64,
}

/// Weighted means and the interval of their paired difference, with boards as
/// clusters (ratio estimator).
pub fn compare(ours: &[f64], base: &[f64], weight: &[f64], board: &[u32]) -> Comparison {
    let total: f64 = weight.iter().sum();
    let mean = |x: &[f64]| x.iter().zip(weight).map(|(x, w)| x * w).sum::<f64>() / total;
    let (a, b) = (mean(ours), mean(base));
    let groups = board.iter().max().map_or(0, |&m| m as usize + 1);
    let mut residual = vec![0f64; groups];
    for i in 0..ours.len() {
        residual[board[i] as usize] += weight[i] * (base[i] - ours[i] - (b - a));
    }
    let g = groups as f64;
    let se = (residual.iter().map(|r| r * r).sum::<f64>() * g / (g - 1.0)).sqrt() / total;
    Comparison {
        ours: a,
        baseline: b,
        difference: b - a,
        low: b - a - 1.96 * se,
        high: b - a + 1.96 * se,
    }
}

pub struct Report {
    pub boards: usize,
    pub hands: usize,
    pub buckets_used: [usize; 2],
    /// Hands whose bucket was absent in the other half (ours, baseline).
    pub lost: [usize; 2],
    pub decision: Comparison,
    /// The main metric for each size in [`BETS`] alone.
    pub by_bet: [Comparison; 4],
    pub feature: Comparison,
    pub equity: Comparison,
}

/// Compares the tables with the baseline on `split` boards, at most `cap`.
pub fn measure(
    street: Street,
    cards: &CardAbstraction,
    split: Split,
    cap: usize,
    test: &Ranges,
    training: &Ranges,
    threads: usize,
) -> Report {
    let thresholds = baseline_thresholds(street, cards.buckets(street), 5 * cap, threads);
    let boards = pick(street, split, cap);
    let s = collect(street, &boards, cards, &thresholds, test, training, threads);
    let mut lost = [0; 2];
    let mut one = |x: &[f32], dim: usize| {
        let (a, la) = deviations(&s, &s.ours, x, dim);
        let (b, lb) = deviations(&s, &s.base, x, dim);
        lost = [la, lb];
        compare(&a, &b, &s.weight, &s.board)
    };
    let decision = one(&s.value, VALUES);
    let by_bet = std::array::from_fn(|b| {
        let x: Vec<f32> = s
            .value
            .chunks(VALUES)
            .flat_map(|v| &v[b * LANES..(b + 1) * LANES])
            .copied()
            .collect();
        one(&x, LANES)
    });
    let feature = one(&s.feature, s.feature_dim);
    let equity = one(&s.equity, 1);
    let used = |b: &[u8]| {
        let mut u = [false; 256];
        b.iter().for_each(|&x| u[x as usize] = true);
        u.iter().filter(|&&x| x).count()
    };
    Report {
        boards: boards.len(),
        hands: s.ours.len(),
        buckets_used: [used(&s.ours), used(&s.base)],
        lost,
        decision,
        by_bet,
        feature,
        equity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strength::preflop;

    #[test]
    fn interval_by_hand() {
        // Differences 1, 3 on board 0 and 2, 6 on board 1: mean 3, board
        // residuals -2 and 2, se = sqrt(8 * 2) / 4 = 1.
        let c = compare(&[0.0; 4], &[1.0, 3.0, 2.0, 6.0], &[1.0; 4], &[0, 0, 1, 1]);
        assert_eq!((c.difference, c.low, c.high), (3.0, 3.0 - 1.96, 3.0 + 1.96));
        // Doubling the weight equals repeating the hand.
        let a = compare(&[0.0, 0.0], &[1.0, 4.0], &[2.0, 1.0], &[0, 1]);
        let b = compare(&[0.0; 3], &[1.0, 1.0, 4.0], &[1.0; 3], &[0, 0, 1]);
        assert_eq!((a.difference, a.low), (b.difference, b.low));
    }

    #[test]
    fn deviation_uses_the_other_half() {
        let s = Sample {
            board: vec![0, 1, 2, 3],
            weight: vec![1.0, 1.0, 3.0, 1.0],
            ours: vec![],
            base: vec![],
            value: vec![],
            feature: vec![],
            equity: vec![],
            feature_dim: 1,
        };
        // Bucket 0: even boards 1 and 5 (mean 4), odd board 2. Bucket 1: only
        // board 3, so it falls back to the overall mean 28 / 6.
        let (d, lost) = deviations(&s, &[0, 0, 0, 1], &[1.0, 2.0, 5.0, 10.0], 1);
        assert_eq!(lost, 1);
        assert_eq!(d[..3], [1.0, 2.0, 3.0]);
        assert!((d[3] - (10.0 - 28.0 / 6.0)).abs() < 1e-12);
    }

    /// Thresholds against a plain computation on training boards, chosen here
    /// from the definition of the split.
    #[test]
    fn baseline_uses_training_boards() {
        let mut boards = canonical_boards(5);
        boards.retain(|b| mix(b.mask ^ 0x5EED_5B17) % 10 < 7);
        boards.sort_by_key(|b| mix(b.mask ^ 0xB0A2D));
        let mut all = Vec::new();
        for b in &boards[..40] {
            Scratch::default().uniform(b.mask, |_, v| {
                all.extend(std::iter::repeat_n(v, b.weight as usize))
            });
        }
        all.sort_unstable();
        let want: Vec<f64> = (1..10)
            .map(|i| all[(all.len() * i).div_ceil(10)] as f64 / MAX2 as f64)
            .collect();
        assert_eq!(baseline_thresholds(Street::River, 10, 40, 2), want);
    }

    /// Every opponent range of the metric by its size and by typical hands.
    #[test]
    fn opponent_ranges_are_as_named() {
        let p = preflop(2);
        let r = test_ranges(&p);
        let size = |l: usize| r.iter().map(|x| x[l] as u32).sum::<u32>();
        // Pairs 13 * 6; two ranks of five C(20, 2); an ace C(52,2) - C(48,2);
        // suited 4 * (12 + 11 + 10).
        assert_eq!([0, 3, 4, 5, 6].map(size), [1326, 78, 190, 198, 132]);
        // Shares are cut at a class border: at most 12 pairs over.
        for (l, share) in [(1, 0.1), (2, 0.3), (7, 0.4)] {
            let want = (share * 1326.0) as i32;
            assert!((size(l) as i32 - want).abs() <= 12, "{l}: {}", size(l));
        }
        let of = |s: &str| {
            let m = crate::index::mask_of(&pz_engine::Card::parse_many(s).unwrap());
            r[pairs().iter().position(|p| p.mask == m).unwrap()]
        };
        assert_eq!(of("AsAh"), [1, 1, 1, 1, 1, 1, 0, 0]);
        assert_eq!(of("7s2h"), [1, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(of("KsTh"), [1, 0, 1, 0, 1, 0, 0, 0]);
        assert_eq!(of("9s8s"), [1, 0, 0, 0, 0, 0, 1, 1]);
        assert_eq!(of("9s5s"), [1, 0, 0, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn baseline_is_equal_frequency() {
        let t = baseline_thresholds(Street::River, 10, 2000, 2);
        assert_eq!(t.len(), 9);
        assert!(t.windows(2).all(|w| w[0] < w[1]));
        assert!((t[4] - 0.5).abs() < 0.03, "{t:?}");
    }
}
