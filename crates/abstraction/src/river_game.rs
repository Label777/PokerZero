//! Quality of the river buckets inside a game: how much an exact best response
//! wins against the strategy that was solved with the buckets.
//!
//! # The game, fixed before any measurement
//! * One street. The pot is 1, both players have `stack` left. The first bet
//!   is half a pot, a pot or (if smaller) all-in, the only raise is all-in.
//! * The board is dealt from a list, then both hands from the two ranges. As in
//!   a blueprint, one strategy per (betting sequence, bucket) is shared by *all*
//!   boards of the list. It is solved with CFR+ (alternating updates, linear
//!   averaging) and then played against the exact best response, which knows
//!   the board and its own cards.
//! * Exploitability is the average over the two players of what the best
//!   response wins above the value of the game, in thousandths of the pot
//!   ("mpot"): `(BR0 + BR1 - 1) / 2 * 1000`.
//! * Boards are weighted by how often the board and two compatible hands are
//!   dealt. Differences are paired by board; the 95% interval has boards as
//!   clusters and takes the solved strategies as given.
//! * Ranges ([`scenarios`]) are shares of all pairs ordered by preflop equity.
//!
//! Strength is compared by sweeping the sorted hands once with per-card sums,
//! so a showdown costs O(hands), not O(hands^2).

use crate::boards::Board;
use crate::index::cards_of;
use crate::par;
use crate::strength::{pairs, runouts, Scratch, PAIRS};
use crate::util::mix;
use pz_engine::{evaluate, CardSet};

#[derive(Clone, Debug)]
enum Node {
    /// Player to act and children.
    Act(usize, Vec<usize>),
    /// Who folded, and what that player had put in on this street.
    Fold(usize, f64),
    /// What each player has put in on this street.
    Showdown(f64),
}

/// Children always have larger numbers than their parent.
struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    fn new(stack: f64) -> Tree {
        let mut t = Tree { nodes: vec![] };
        t.grow([0.0; 2], 0, 0, stack);
        t
    }

    /// `moves` = actions so far, capped at what the rules below need.
    fn grow(&mut self, put: [f64; 2], me: usize, moves: usize, stack: f64) -> usize {
        let at = self.nodes.len();
        self.nodes.push(Node::Act(me, vec![]));
        let he = 1 - me;
        let mut next = vec![];
        let mut end = |t: &mut Tree, n| {
            t.nodes.push(n);
            next.push(t.nodes.len() - 1);
        };
        if put[he] > put[me] {
            end(self, Node::Fold(me, put[me]));
            end(self, Node::Showdown(put[he]));
            // `put[me] > 0`: this already answers a raise.
            if put[he] < stack && put[me] == 0.0 {
                let mut p = put;
                p[me] = stack;
                next.push(self.grow(p, he, 2, stack));
            }
        } else {
            if moves == 0 {
                next.push(self.grow(put, he, 1, stack));
            } else {
                end(self, Node::Showdown(0.0));
            }
            let mut last = 0.0;
            for f in [0.5f64, 1.0] {
                let mut p = put;
                p[me] = f.min(stack);
                if p[me] > last {
                    last = p[me];
                    next.push(self.grow(p, he, 2, stack));
                }
            }
        }
        self.nodes[at] = Node::Act(me, next);
        at
    }
}

/// One player's possible hands on a board, sorted by strength.
#[derive(Clone, Debug, Default)]
pub struct Side {
    pub pair: Vec<u16>,
    rank: Vec<u32>,
    weight: Vec<f64>,
}

pub struct Deal {
    pub board: u64,
    /// Number of real boards in the class.
    weight: f64,
    pub sides: [Side; 2],
}

pub struct Game {
    pub deals: Vec<Deal>,
    tree: Tree,
}

/// Weight of every pair in one player's range.
pub type Range = Vec<f64>;

pub struct Scenario {
    pub name: &'static str,
    pub stack: f64,
    pub ranges: [Range; 2],
    /// Each player gives up this share of the range before the river: the
    /// hands with the lowest equity against a random hand on the turn.
    pub dropped_on_turn: f64,
}

/// The four range sets of the acceptance condition, then "any two". `above[c]`
/// is the share of all pairs that are better preflop than class `c`. The first
/// range acts first.
pub fn scenarios(above: &[f64; 169]) -> [Scenario; 5] {
    let part = |lo: f64, hi: f64| -> Range {
        pairs()
            .iter()
            .map(|p| (lo..hi).contains(&above[p.class as usize]) as u8 as f64)
            .collect()
    };
    let make = |name, stack, a, b, dropped_on_turn| Scenario {
        name,
        stack,
        ranges: [a, b],
        dropped_on_turn,
    };
    let heads_up = || (part(0.08, 0.65), part(0.0, 0.8));
    let (a, b) = heads_up();
    let (c, d) = heads_up();
    [
        make("heads-up", 3.0, a, b, 0.0),
        make("heads-up, turn filter", 3.0, c, d, 0.4),
        make(
            "raise and call",
            3.0,
            part(0.05, 0.35),
            part(0.0, 0.25),
            0.0,
        ),
        make("3-bet", 1.0, part(0.0, 0.08), part(0.03, 0.18), 0.0),
        make("any two", 3.0, part(0.0, 1.0), part(0.0, 1.0), 0.0),
    ]
}

impl Game {
    pub fn new(boards: &[Board], s: &Scenario, threads: usize) -> Game {
        let deals = par::map(boards.len(), threads, |t| {
            let b = boards[t];
            let mut ranges = s.ranges.clone();
            if s.dropped_on_turn > 0.0 {
                let turn = turn_strength(b.mask);
                for r in &mut ranges {
                    drop_weakest(r, &turn, b.mask, s.dropped_on_turn);
                }
            }
            Deal {
                board: b.mask,
                weight: b.weight as f64,
                sides: ranges.map(|r| side(b.mask, &r)),
            }
        });
        Game {
            deals,
            tree: Tree::new(s.stack),
        }
    }

    /// Bucket numbers of all hands, in the layout [`solve`] needs.
    pub fn buckets(&self, mut f: impl FnMut(u64, usize) -> u32) -> Buckets {
        self.deals
            .iter()
            .map(|d| {
                [0, 1].map(|p| {
                    d.sides[p]
                        .pair
                        .iter()
                        .map(|&i| f(d.board, i as usize))
                        .collect()
                })
            })
            .collect()
    }
}

fn side(board: u64, range: &Range) -> Side {
    let set: CardSet = cards_of(board).into_iter().collect();
    let mut v: Vec<(u32, u16)> = pairs()
        .iter()
        .enumerate()
        .filter(|(i, p)| p.mask & board == 0 && range[*i] > 0.0)
        .map(|(i, p)| (evaluate(set.union(p.set)).0, i as u16))
        .collect();
    v.sort_unstable();
    Side {
        pair: v.iter().map(|x| x.1).collect(),
        rank: v.iter().map(|x| x.0).collect(),
        weight: v.iter().map(|x| range[x.1 as usize]).collect(),
    }
}

/// Equity against a random hand on the turn (unnormalised). A board is a set,
/// so which card came last is drawn by hash.
fn turn_strength(board: u64) -> Vec<u32> {
    let mut last = board;
    for _ in 0..mix(board ^ 0x71E5) % 5 {
        last &= last - 1;
    }
    let turn = board ^ last ^ (last & (last - 1));
    let mut sum = vec![0u32; PAIRS];
    let mut s = Scratch::default();
    for r in runouts(turn) {
        s.uniform(turn | r, |i, v| sum[i] += v as u32);
    }
    sum
}

/// Removes the weakest `share` of a range; the hand at the border is split.
fn drop_weakest(range: &mut Range, strength: &[u32], board: u64, share: f64) {
    let mut order: Vec<usize> = (0..PAIRS)
        .filter(|&i| range[i] > 0.0 && pairs()[i].mask & board == 0)
        .collect();
    order.sort_by_key(|&i| (strength[i], i));
    let mut left = share * order.iter().map(|&i| range[i]).sum::<f64>();
    for i in order {
        let cut = left.min(range[i]);
        range[i] -= cut;
        left -= cut;
    }
}

/// For each deal and player, the bucket of each hand of the side.
pub type Buckets = Vec<[Vec<u32>; 2]>;

/// `out[i] = (mass, balance)` for each hand of `me`: total weight `r` of the
/// opponent's compatible hands, and beaten minus winning ones.
fn sweep(me: &Side, he: &Side, r: &[f64], out: &mut Vec<(f64, f64)>) {
    let all = pairs();
    let (mut total, mut with) = (0.0, [0f64; 52]);
    let mut own = [0f64; PAIRS];
    for (&p, &x) in he.pair.iter().zip(r) {
        let q = &all[p as usize];
        total += x;
        with[q.a as usize] += x;
        with[q.b as usize] += x;
        own[p as usize] = x;
    }
    out.clear();
    out.extend(me.pair.iter().map(|&p| {
        let q = &all[p as usize];
        let m = total - with[q.a as usize] - with[q.b as usize] + own[p as usize];
        (m, -m)
    }));
    // `below + (below or equal) - mass` is wins minus losses. The hand itself
    // ties with itself, so it is in the second sum only.
    for equal in [false, true] {
        let (mut total, mut with, mut j) = (0.0, [0f64; 52], 0);
        for (i, &p) in me.pair.iter().enumerate() {
            while j < he.pair.len()
                && (he.rank[j] < me.rank[i] || equal && he.rank[j] == me.rank[i])
            {
                let q = &all[he.pair[j] as usize];
                total += r[j];
                with[q.a as usize] += r[j];
                with[q.b as usize] += r[j];
                j += 1;
            }
            let q = &all[p as usize];
            let own = if equal { own[p as usize] } else { 0.0 };
            out[i].1 += total - with[q.a as usize] - with[q.b as usize] + own;
        }
    }
}

/// Probabilities per node and bucket: `[node][bucket * actions + action]`.
pub struct Strategy {
    p: Vec<Vec<f64>>,
}

/// Probability that the player's own actions lead to a node, by bucket.
fn reach(tree: &Tree, s: &[Vec<f64>], player: usize, k: usize) -> Vec<Vec<f64>> {
    let mut out = vec![vec![]; tree.nodes.len()];
    out[0] = vec![1.0; k];
    for (n, node) in tree.nodes.iter().enumerate() {
        let Node::Act(who, next) = node else { continue };
        for (a, &c) in next.iter().enumerate() {
            out[c] = if *who == player {
                (0..k)
                    .map(|b| out[n][b] * s[n][b * next.len() + a])
                    .collect()
            } else {
                out[n].clone()
            };
        }
    }
    out
}

/// Calls `f(node, hand, value)` for the end nodes: value of `player`'s hands
/// in pots times the opponent's reach.
fn ends(
    tree: &Tree,
    d: &Deal,
    player: usize,
    he_bucket: &[u32],
    he_reach: &[Vec<f64>],
    mut f: impl FnMut(usize, usize, f64),
) {
    let (me, he) = (&d.sides[player], &d.sides[1 - player]);
    let (mut r, mut out) = (Vec::new(), Vec::new());
    for (n, node) in tree.nodes.iter().enumerate() {
        // Win 1 + put or lose put; a tie is half the pot.
        let (mass, balance) = match *node {
            Node::Act(..) => continue,
            Node::Fold(who, put) if who == player => (-put, 0.0),
            Node::Fold(_, put) => (1.0 + put, 0.0),
            Node::Showdown(put) => (0.5, 0.5 + put),
        };
        r.clear();
        r.extend(
            he_bucket
                .iter()
                .zip(&he.weight)
                .map(|(&b, w)| w * he_reach[n][b as usize]),
        );
        sweep(me, he, &r, &mut out);
        for (i, x) in out.iter().enumerate() {
            f(n, i, mass * x.0 + balance * x.1);
        }
    }
}

const CHUNKS: usize = 32;

fn chunk(n: usize, t: usize) -> std::ops::Range<usize> {
    n * t / CHUNKS..n * (t + 1) / CHUNKS
}

/// Average strategy of CFR+ with `k` buckets.
pub fn solve(g: &Game, buckets: &Buckets, k: usize, iterations: usize, threads: usize) -> Strategy {
    let nodes = &g.tree.nodes;
    let width = |n: usize| match &nodes[n] {
        Node::Act(_, next) => next.len(),
        _ => 0,
    };
    let zero = || -> Vec<Vec<f64>> { (0..nodes.len()).map(|n| vec![0.0; k * width(n)]).collect() };
    let normal = |x: &[Vec<f64>]| -> Vec<Vec<f64>> {
        let mut s = zero();
        for n in 0..nodes.len() {
            let w = width(n);
            for (s, x) in s[n].chunks_mut(w.max(1)).zip(x[n].chunks(w.max(1))) {
                let sum: f64 = x.iter().sum();
                for (s, x) in s.iter_mut().zip(x) {
                    *s = if sum > 0.0 { x / sum } else { 1.0 / w as f64 };
                }
            }
        }
        s
    };
    let (mut regret, mut sum) = (zero(), zero());
    for t in 1..=iterations {
        for me in 0..2 {
            let now = normal(&regret);
            let he_reach = reach(&g.tree, &now, 1 - me, k);
            // All rules above the hand level are linear, so values are added
            // up by bucket at the end nodes and the tree is walked once.
            let parts = par::map(CHUNKS, threads, |c| {
                let mut v = vec![vec![]; nodes.len()];
                for n in (0..nodes.len()).filter(|&n| width(n) == 0) {
                    v[n] = vec![0f64; k];
                }
                for i in chunk(g.deals.len(), c) {
                    let (d, b) = (&g.deals[i], &buckets[i]);
                    ends(&g.tree, d, me, &b[1 - me], &he_reach, |n, h, x| {
                        v[n][b[me][h] as usize] += d.weight * d.sides[me].weight[h] * x;
                    });
                }
                v
            });
            let mut value = vec![vec![0f64; k]; nodes.len()];
            for p in parts {
                for (v, p) in value.iter_mut().zip(p) {
                    v.iter_mut().zip(p).for_each(|(a, b)| *a += b);
                }
            }
            let my_reach = reach(&g.tree, &now, me, k);
            for n in (0..nodes.len()).rev() {
                let Node::Act(who, next) = &nodes[n] else {
                    continue;
                };
                let w = next.len();
                for b in 0..k {
                    let x: f64 = if *who == me {
                        (0..w).map(|a| now[n][b * w + a] * value[next[a]][b]).sum()
                    } else {
                        next.iter().map(|&c| value[c][b]).sum()
                    };
                    value[n][b] = x;
                    if *who == me {
                        for a in 0..w {
                            let r = &mut regret[n][b * w + a];
                            *r = (*r + value[next[a]][b] - x).max(0.0);
                            sum[n][b * w + a] += t as f64 * my_reach[n][b] * now[n][b * w + a];
                        }
                    }
                }
            }
        }
    }
    Strategy { p: normal(&sum) }
}

/// Result on one board.
#[derive(Clone, Copy, Debug)]
pub struct BoardResult {
    /// Weight of the board in the game.
    pub weight: f64,
    /// Best-response value of each player, in pots.
    pub best: [f64; 2],
}

impl BoardResult {
    pub fn mpot(&self) -> f64 {
        500.0 * (self.best[0] + self.best[1] - 1.0)
    }
}

/// Exact best responses to `s`, board by board.
pub fn best_response(
    g: &Game,
    buckets: &Buckets,
    k: usize,
    s: &Strategy,
    threads: usize,
) -> Vec<BoardResult> {
    let nodes = &g.tree.nodes;
    let reaches = [0, 1].map(|p| reach(&g.tree, &s.p, p, k));
    par::map(g.deals.len(), threads, |i| {
        let d = &g.deals[i];
        let mut mass = 0.0;
        let best = [0, 1].map(|me| {
            let hands = &d.sides[me];
            let mut value = vec![vec![0f64; hands.pair.len()]; nodes.len()];
            let he = 1 - me;
            ends(&g.tree, d, me, &buckets[i][he], &reaches[he], |n, h, x| {
                value[n][h] = x
            });
            for n in (0..nodes.len()).rev() {
                let Node::Act(who, next) = &nodes[n] else {
                    continue;
                };
                for h in 0..hands.pair.len() {
                    let x = next.iter().map(|&c| value[c][h]);
                    value[n][h] = if *who == me {
                        x.fold(f64::NEG_INFINITY, f64::max)
                    } else {
                        x.sum()
                    };
                }
            }
            let mut out = Vec::new();
            sweep(hands, &d.sides[he], &d.sides[he].weight, &mut out);
            mass = out.iter().zip(&hands.weight).map(|(x, w)| x.0 * w).sum();
            value[0]
                .iter()
                .zip(&hands.weight)
                .map(|(v, w)| v * w)
                .sum::<f64>()
        });
        BoardResult {
            weight: mass * d.weight,
            best: if mass > 0.0 {
                best.map(|b| b / mass)
            } else {
                [0.5; 2]
            },
        }
    })
}

/// `baseline - ours` in mpot with a 95% interval, boards as clusters. With
/// several games over the same boards it is the mean over the games, each
/// weighted by its own board weights (ratio estimators).
pub fn mean_difference(ours: &[&[BoardResult]], base: &[&[BoardResult]]) -> [f64; 3] {
    let boards = ours[0].len();
    let games = ours.len() as f64;
    let mut residual = vec![0f64; boards];
    let mut mean = 0.0;
    for (a, b) in ours.iter().zip(base) {
        assert_eq!((a.len(), b.len()), (boards, boards));
        let total: f64 = a.iter().map(|x| x.weight).sum();
        let d = |i: usize| b[i].mpot() - a[i].mpot();
        let m = (0..boards).map(|i| a[i].weight * d(i)).sum::<f64>() / total;
        mean += m / games;
        for (i, r) in residual.iter_mut().enumerate() {
            *r += a[i].weight * (d(i) - m) / total / games;
        }
    }
    let g = boards as f64;
    let se = (residual.iter().map(|r| r * r).sum::<f64>() * g / (g - 1.0)).sqrt();
    [mean, mean - 1.96 * se, mean + 1.96 * se]
}

/// Weighted mean exploitability in mpot.
pub fn exploitability(r: &[BoardResult]) -> f64 {
    r.iter().map(|x| x.weight * x.mpot()).sum::<f64>() / r.iter().map(|x| x.weight).sum::<f64>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boards::canonical_boards;
    use crate::index::mask_of;
    use pz_engine::Card;

    fn mask(s: &str) -> u64 {
        mask_of(&Card::parse_many(s).unwrap())
    }

    fn range(hands: &[&str]) -> Range {
        let mut r = vec![0.0; PAIRS];
        for h in hands {
            r[pairs().iter().position(|p| p.mask == mask(h)).unwrap()] = 1.0;
        }
        r
    }

    /// Mass and balance against a direct count over all opponents.
    #[test]
    fn sweep_equals_direct_count() {
        for board in ["2c7d9hJsKc", "AcKcQcJcTc", "AsAdAh2c2d"] {
            let r = |salt: u64| -> Range {
                (0..PAIRS as u64)
                    .map(|i| (mix(i ^ salt << 20) % 4) as f64)
                    .collect()
            };
            let (me, he) = (side(mask(board), &r(1)), side(mask(board), &r(2)));
            let mut out = Vec::new();
            sweep(&me, &he, &he.weight, &mut out);
            let set: CardSet = cards_of(mask(board)).into_iter().collect();
            let strength = |p: u16| evaluate(set.union(pairs()[p as usize].set));
            for (i, x) in out.iter().enumerate() {
                let (mut mass, mut balance) = (0.0, 0.0);
                for j in 0..he.pair.len() {
                    let m = |p: u16| pairs()[p as usize].mask;
                    if m(me.pair[i]) & m(he.pair[j]) == 0 {
                        mass += he.weight[j];
                        balance += he.weight[j]
                            * (strength(me.pair[i]).cmp(&strength(he.pair[j])) as i8) as f64;
                    }
                }
                assert_eq!(*x, (mass, balance));
            }
        }
    }

    /// Nuts or air, half each, against one bluff-catcher, bet = pot. By hand:
    /// always bet the nuts and half of the air, call half: worth 1.5 / 2.
    #[test]
    fn known_game() {
        let board = Board {
            mask: mask("AsKsQsJs2d"),
            weight: 1,
        };
        let s = Scenario {
            name: "",
            stack: 1.0,
            ranges: [range(&["Ts9s", "4c3d"]), range(&["AhAd"])],
            dropped_on_turn: 0.0,
        };
        let g = Game::new(&[board], &s, 1);
        let id = g.buckets(|_, i| i as u32);
        let r = best_response(&g, &id, PAIRS, &solve(&g, &id, PAIRS, 2000, 1), 1)[0];
        assert!(r.mpot() >= -1e-9 && r.mpot() < 0.5, "{r:?}");
        assert!((r.best[0] - 0.75).abs() < 2e-3, "{r:?}");
        // One bucket for both hands: the bettor cannot tell them apart.
        let one = g.buckets(|_, _| 0);
        let r = best_response(&g, &one, 1, &solve(&g, &one, 1, 2000, 1), 1)[0];
        assert!(r.mpot() > 100.0, "{r:?}");
    }

    /// Without abstraction the exploitability goes to zero; threads do not
    /// change anything.
    #[test]
    fn lossless_buckets_reach_equilibrium() {
        let boards: Vec<Board> = canonical_boards(5).into_iter().step_by(40_000).collect();
        let above = std::array::from_fn(|c| c as f64 / 169.0);
        for s in &scenarios(&above)[1..4] {
            let g = Game::new(&boards, s, 2);
            let mut next = 0;
            let id = g.buckets(|_, _| {
                next += 1;
                next - 1
            });
            let k = next as usize;
            let run = |n, threads| {
                let r = best_response(&g, &id, k, &solve(&g, &id, k, n, threads), threads);
                assert!(r.iter().all(|x| x.mpot() > -1e-9));
                let w: f64 = r.iter().map(|x| x.weight).sum();
                r.iter().map(|x| x.mpot() * x.weight).sum::<f64>() / w
            };
            let e = [run(20, 1), run(100, 2), run(1000, 2)];
            println!("{}: {e:?}", s.name);
            assert!(e[0] > e[1] && e[1] > e[2] && e[2] < 0.5, "{e:?}");
            assert_eq!(run(20, 3), e[0]);
        }
    }

    #[test]
    fn range_sets_are_as_named() {
        let above = crate::quality::share_above(&crate::strength::preflop(2));
        let share = |r: &Range| r.iter().sum::<f64>() / PAIRS as f64;
        let want = [
            ("heads-up", 0.57, 0.8, 0.0),
            ("heads-up, turn filter", 0.57, 0.8, 0.4),
            ("raise and call", 0.3, 0.25, 0.0),
            ("3-bet", 0.08, 0.15, 0.0),
            ("any two", 1.0, 1.0, 0.0),
        ];
        let aces = pairs().iter().position(|p| p.mask == mask("AsAh")).unwrap();
        for (s, w) in scenarios(&above).iter().zip(want) {
            assert_eq!((s.name, s.dropped_on_turn), (w.0, w.3));
            for (r, w) in s.ranges.iter().zip([w.1, w.2]) {
                assert!((share(r) - w).abs() < 0.01, "{}: {}", s.name, share(r));
            }
            assert_eq!(
                s.ranges[0][aces] == 1.0,
                ["3-bet", "any two"].contains(&s.name)
            );
        }
    }

    #[test]
    fn interval_of_the_mean() {
        let r = |weight: f64, mpot: f64| BoardResult {
            weight,
            best: [0.5, 0.5 + mpot / 500.0],
        };
        let zero = [r(1.0, 0.0), r(1.0, 0.0)];
        // Differences 1 and 3: mean 2, se = sqrt((1 + 1) * 2) / 2 = 1.
        let a = [r(1.0, 1.0), r(1.0, 3.0)];
        // The opposite noise in a second game cancels it.
        let b = [r(1.0, 3.0), r(1.0, 1.0)];
        let near = |x: [f64; 3], y: [f64; 3]| {
            assert!(x.iter().zip(y).all(|(x, y)| (x - y).abs() < 1e-9), "{x:?}")
        };
        near(mean_difference(&[&zero], &[&a]), [2.0, 0.04, 3.96]);
        near(mean_difference(&[&zero, &zero], &[&a, &b]), [2.0; 3]);
        assert!((exploitability(&[r(3.0, 1.0), r(1.0, 5.0)]) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn filter_drops_the_weakest() {
        let b = mask("2c7d9hJsKc");
        let s = turn_strength(b);
        let mut r = vec![1.0; PAIRS];
        drop_weakest(&mut r, &s, b, 0.4);
        let live = |i: &usize| pairs()[*i].mask & b == 0;
        let kept: f64 = (0..PAIRS).filter(live).map(|i| r[i]).sum();
        assert!((kept - 0.6 * 1081.0).abs() < 1e-9);
        let low = (0..PAIRS)
            .filter(live)
            .filter(|&i| r[i] == 1.0)
            .map(|i| s[i])
            .min();
        let high = (0..PAIRS)
            .filter(live)
            .filter(|&i| r[i] == 0.0)
            .map(|i| s[i])
            .max();
        assert!(low >= high);
    }
}
