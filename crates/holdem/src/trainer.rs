//! External-sampling MCCFR (Lanctot et al., 2009) with linear weights (Brown and
//! Sandholm, 2019), without pruning.
//!
//! # Weights and overflow
//! Iteration `t` has weight `t`. That is the same as multiplying the whole table
//! by `t / (t + 1)` after every iteration, but nothing has to be rescaled. The
//! sums are 8-byte floats: they are at most `D * t * (t + 1) / 2` for the payoff
//! range `D` (20 000 chips here), so they cannot overflow, and they are precise
//! enough for any training that can be finished (see [`crate::table`]).
//!
//! # Randomness
//! Iteration `t` uses a generator of its own, seeded from `(seed, t)`. The state
//! of the generator is therefore just these two numbers. One thread gives the
//! same bytes every time and after any number of stops. Several threads play the
//! same deals, but in no fixed order, so their tables differ from run to run.
//!
//! # Average strategy
//! Two players: while the opponent of seat `j` is traversed, the moves of `j` are
//! sampled from his own strategy, so adding it up at the visited decisions
//! weights each of them by his own probability of getting there, as it must be.

use crate::cards::{Cards, Dealt};
use crate::checkpoint::{self, CheckpointError, Header};
use crate::setup::Setup;
use crate::table::{Layout, Table};
use crate::tree::{Kind, Tree, MAX_ACTIONS};
use pz_abstraction::util::mix;
use pz_engine::Rng;
use std::cmp::Ordering;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// Iterations that a thread takes at once.
const CHUNK: u64 = 64;

pub struct Trainer<C> {
    pub setup: Setup,
    pub cards: C,
    pub tree: Tree,
    pub layout: Layout,
    pub regrets: Table,
    pub average: Table,
    pub seed: u64,
    /// Iterations done. One iteration: a deal and a traversal for each seat.
    pub t: u64,
    /// Tree nodes visited, ends of the hand included.
    pub nodes: u64,
    /// Time spent in `run`.
    pub seconds: f64,
}

impl<C: Cards> Trainer<C> {
    pub fn new(setup: Setup, cards: C, seed: u64) -> Result<Trainer<C>, String> {
        let tree = setup.tree()?;
        let layout = Layout::new(&tree, |s| cards.buckets(s));
        Ok(Trainer {
            regrets: Table::zeros(&layout),
            average: Table::zeros(&layout),
            setup,
            cards,
            tree,
            layout,
            seed,
            t: 0,
            nodes: 0,
            seconds: 0.0,
        })
    }

    /// Runs `iterations` more iterations.
    pub fn run(&mut self, iterations: u64, threads: usize) {
        let start = Instant::now();
        let (first, end) = (self.t + 1, self.t + iterations);
        let next = AtomicU64::new(first);
        let this = &*self;
        let work = || {
            let mut nodes = 0;
            loop {
                let from = next.fetch_add(CHUNK, Relaxed);
                if from > end {
                    return nodes;
                }
                for t in from..=end.min(from + CHUNK - 1) {
                    nodes += this.iteration(t, t as f32);
                }
            }
        };
        let nodes: u64 = std::thread::scope(|s| {
            let others: Vec<_> = (1..threads).map(|_| s.spawn(work)).collect();
            let mine = work();
            mine + others
                .into_iter()
                .map(|h| h.join().expect("training thread panicked"))
                .sum::<u64>()
        });
        self.t = end;
        self.nodes += nodes;
        self.seconds += start.elapsed().as_secs_f64();
    }

    fn iteration(&self, t: u64, weight: f32) -> u64 {
        let mut rng = Rng::new(mix(self.seed ^ mix(t)));
        let dealt = self.cards.deal(&mut rng);
        let mut w = Walk {
            tree: &self.tree,
            regrets: &self.regrets,
            average: &self.average,
            block: std::array::from_fn(|p| {
                std::array::from_fn(|s| self.layout.block(s, dealt.bucket[p][s]))
            }),
            sign: sign(&dealt),
            weight,
            rng,
            nodes: 0,
        };
        w.traverse(0, 0);
        w.traverse(0, 1);
        w.nodes
    }

    pub fn header(&self) -> Header {
        Header {
            setup: self.setup.clone(),
            seed: self.seed,
            t: self.t,
            nodes: self.nodes,
            seconds: self.seconds,
            tree: self.tree.fingerprint(),
            cards: self.cards.fingerprint(),
            cells: self.layout.cells(),
            code: checkpoint::CODE,
        }
    }

    /// Writes everything needed to go on, replacing `path` only when complete.
    pub fn save(&self, path: &Path) -> Result<(), CheckpointError> {
        checkpoint::save(path, &self.header(), [&self.regrets, &self.average])
    }

    /// Continues from a checkpoint. Refuses other bucket tables.
    pub fn resume(path: &Path, cards: C) -> Result<Trainer<C>, CheckpointError> {
        let (h, [regrets, average]) = checkpoint::load(path, &cards)?;
        let tree = h.setup.tree().map_err(CheckpointError::Header)?;
        Ok(Trainer {
            layout: Layout::new(&tree, |s| cards.buckets(s)),
            tree,
            setup: h.setup,
            cards,
            regrets,
            average,
            seed: h.seed,
            t: h.t,
            nodes: h.nodes,
            seconds: h.seconds,
        })
    }
}

fn sign(d: &Dealt) -> f32 {
    match d.result {
        Ordering::Greater => 1.0,
        Ordering::Less => -1.0,
        Ordering::Equal => 0.0,
    }
}

/// Probabilities proportional to the positive regrets, uniform without any.
#[inline]
pub fn regret_matching(r: &mut [f32]) {
    let mut sum = 0.0;
    for x in r.iter_mut() {
        *x = x.max(0.0);
        sum += *x;
    }
    if sum > 0.0 {
        r.iter_mut().for_each(|x| *x /= sum);
    } else {
        let p = 1.0 / r.len() as f32;
        r.fill(p);
    }
}

struct Walk<'a> {
    tree: &'a Tree,
    regrets: &'a Table,
    average: &'a Table,
    /// Block of the bucket by seat and street.
    block: [[usize; 4]; 2],
    /// 1 if seat 0 wins the showdown, -1 if it loses.
    sign: f32,
    weight: f32,
    rng: Rng,
    nodes: u64,
}

impl Walk<'_> {
    /// Value for `me` in chips; updates the regrets of `me` and the average
    /// strategy of the other seat.
    fn traverse(&mut self, id: u32, me: usize) -> f32 {
        self.nodes += 1;
        let (first, local, n, seat, street) = match self.tree.kind(id) {
            Kind::Fold { seat0 } => return if me == 0 { seat0 } else { -seat0 } as f32,
            Kind::Showdown { stake } => {
                let v = self.sign * stake as f32;
                return if me == 0 { v } else { -v };
            }
            Kind::Act {
                first,
                local,
                actions,
                seat,
                street,
            } => (
                first,
                local as usize,
                actions as usize,
                seat as usize,
                street as usize,
            ),
        };
        let at = self.block[seat][street] + local;
        let mut buf = [0.0f32; MAX_ACTIONS];
        let sigma = &mut buf[..n];
        self.regrets.read(at, sigma);
        regret_matching(sigma);
        if seat != me {
            let a = self.pick(sigma);
            sigma.iter_mut().for_each(|p| *p *= self.weight);
            self.average.add(at, sigma);
            return self.traverse(first + a as u32, me);
        }
        let mut change = [0.0f32; MAX_ACTIONS];
        let mut v = 0.0;
        for a in 0..n {
            change[a] = self.traverse(first + a as u32, me);
            v += sigma[a] * change[a];
        }
        for x in &mut change[..n] {
            *x = self.weight * (*x - v);
        }
        self.regrets.add(at, &change[..n]);
        v
    }

    /// Never picks an action of probability 0.
    #[inline]
    fn pick(&mut self, sigma: &[f32]) -> usize {
        let x = (self.rng.next_u64() >> 40) as f32 * (1.0 / (1u32 << 24) as f32);
        let mut acc = 0.0;
        let mut last = 0;
        for (i, &p) in sigma.iter().enumerate() {
            if p > 0.0 {
                acc += p;
                last = i;
                if x < acc {
                    return i;
                }
            }
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::small::SmallCards;

    /// Regrets and average strategy of iteration `t` are proportional to its
    /// weight, and the weight that `run` gives is `t`.
    #[test]
    fn weights_are_linear() {
        let fresh = || Trainer::new(Setup::short(), SmallCards::seven(), 1).unwrap();
        let numbers = |t: &Trainer<SmallCards>| {
            [&t.regrets, &t.average].map(|table| {
                let mut out = vec![];
                for s in 0..4 {
                    let mut x = vec![0.0; t.layout.cells()[s]];
                    table.read(t.layout.block(s, 0), &mut x);
                    out.extend(x);
                }
                out
            })
        };
        let (one, eight) = (fresh(), fresh());
        one.iteration(8, 1.0);
        eight.iteration(8, 8.0);
        let mut run = fresh();
        run.t = 7;
        run.run(1, 1);
        assert_eq!(numbers(&run), numbers(&eight));
        for (a, b) in numbers(&one).iter().zip(numbers(&eight)) {
            assert!(a.iter().any(|&x| x != 0.0));
            assert_eq!(a.iter().map(|x| x * 8.0).collect::<Vec<_>>(), b);
        }
    }

    #[test]
    fn regret_matching_ignores_negative_regrets() {
        let mut r = [3.0, -5.0, 1.0];
        regret_matching(&mut r);
        assert_eq!(r, [0.75, 0.0, 0.25]);
        let mut r = [-3.0, 0.0];
        regret_matching(&mut r);
        assert_eq!(r, [0.5, 0.5]);
    }
}
