//! Numbers for the training log.

use crate::cards::Cards;
use crate::play::probabilities;
use crate::table::{Layout, Table};
use crate::trainer::Trainer;
use crate::tree::{Kind, Tree};
use pz_abstraction::index::cards_of;
use pz_abstraction::indexer;
use pz_engine::{Action, Card, Street};

/// For each seat, the sum over its infosets of the largest positive average
/// regret, in big blinds per hand. If the regrets were exact, a best response
/// inside the abstract game could win no more than the sum of both. They are
/// sampled, and the maximum picks up the noise, so the number is too high,
/// but it must fall as training goes on.
pub fn mean_positive_regret<C: Cards>(t: &Trainer<C>) -> [f64; 2] {
    let mut nodes: [Vec<(usize, usize, usize)>; 4] = Default::default();
    for id in 0..t.tree.len() as u32 {
        if let Kind::Act {
            local,
            actions,
            seat,
            street,
            ..
        } = t.tree.kind(id)
        {
            nodes[street as usize].push((local as usize, actions as usize, seat as usize));
        }
    }
    let mut out = [0.0; 2];
    for (s, list) in nodes.iter().enumerate() {
        let buckets = t.layout.cells()[s] / t.tree.stride()[s].max(1) as usize;
        let mut buf = [0.0f32; crate::tree::MAX_ACTIONS];
        for b in 0..buckets as u32 {
            let block = t.layout.block(s, b);
            for &(local, n, seat) in list {
                t.regrets.read(block + local, &mut buf[..n]);
                out[seat] += buf[..n].iter().fold(0.0f32, |m, &x| m.max(x)) as f64;
            }
        }
    }
    let weight = t.t as f64 * (t.t as f64 + 1.0) / 2.0 * t.setup.big_blind as f64;
    out.map(|x| if t.t == 0 { 0.0 } else { x / weight })
}

/// Preflop classes with the number of their card pairs (6, 4 or 12).
pub fn classes() -> Vec<([Card; 2], u32)> {
    let mut count = vec![0; 169];
    let deck = Card::deck();
    for i in 0..52 {
        for j in 0..i {
            count[indexer().index([deck[i], deck[j]], &[]) as usize] += 1;
        }
    }
    (0..169)
        .map(|c| {
            let v = cards_of(indexer().unindex(Street::Preflop, c).0);
            let (a, b) = if v[0].rank() >= v[1].rank() {
                (0, 1)
            } else {
                (1, 0)
            };
            ([v[a], v[b]], count[c as usize])
        })
        .collect()
}

/// How often each action is taken at a preflop decision, over all starting
/// hands of the player to act; `combos` as in [`Cards::combos`]. Exact for his first decision; later ones ignore
/// which hands he would have played this way.
pub fn preflop_frequencies(
    tree: &Tree,
    layout: &Layout,
    average: &Table,
    combos: &[u32],
    node: u32,
) -> Vec<(Action, f64)> {
    let total = combos.iter().sum::<u32>() as f64;
    let mut sum = vec![0.0; tree.actions(node).len()];
    for (c, &n) in combos.iter().enumerate() {
        let p = probabilities(tree, layout, average, node, c as u32);
        for (s, p) in sum.iter_mut().zip(p) {
            *s += p * n as f64 / total;
        }
    }
    tree.actions(node).iter().copied().zip(sum).collect()
}

/// `f`, `k`, `c`, or `r` with the total bet of the street in big blinds.
pub fn name(a: Action, big_blind: u32) -> String {
    match a {
        Action::Fold => "f".into(),
        Action::Check => "k".into(),
        Action::Call => "c".into(),
        Action::AllIn => "allin".into(),
        Action::RaiseTo(x) => format!("r{}", x as f64 / big_blind as f64),
    }
}

pub fn show(list: &[(Action, f64)], big_blind: u32) -> String {
    let v: Vec<String> = list
        .iter()
        .map(|&(a, p)| format!("{}:{p:.3}", name(a, big_blind)))
        .collect();
    v.join(" ")
}
