//! CFR с полным обходом дерева: vanilla (Zinkevich и др., 2007) и Linear CFR
//! (Brown, Sandholm, 2019, <https://arxiv.org/abs/1809.04040>).
//!
//! Обновления поочерёдные: в одной итерации обновляется каждый игрок по очереди,
//! следующий уже видит новую стратегию предыдущего.

use crate::tree::{Kind, Tree};
use crate::{normalize, regret_matching};
use std::hash::Hash;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weighting {
    /// Все итерации с весом 1.
    Uniform,
    /// Итерация t с весом t и для сожалений, и для средней стратегии.
    Linear,
}

pub struct CfrSolver<'a, K> {
    tree: &'a Tree<K>,
    weighting: Weighting,
    t: u64,
    regrets: Vec<f64>,
    current: Vec<f64>,
    strategy_sum: Vec<f64>,
    nodes_touched: u64,
    // Рабочие буферы по узлам.
    own: Vec<f64>,
    others: Vec<f64>,
    value: Vec<f64>,
}

impl<'a, K: Copy + Eq + Hash + Ord + std::fmt::Debug> CfrSolver<'a, K> {
    pub fn new(tree: &'a Tree<K>, weighting: Weighting) -> Self {
        CfrSolver {
            tree,
            weighting,
            t: 0,
            regrets: vec![0.0; tree.num_probs],
            current: tree.uniform(),
            strategy_sum: vec![0.0; tree.num_probs],
            nodes_touched: 0,
            own: vec![1.0; tree.num_nodes()],
            others: vec![1.0; tree.num_nodes()],
            value: vec![0.0; tree.num_nodes()],
        }
    }

    pub fn iterations(&self) -> u64 {
        self.t
    }

    /// Каждый узел считается один раз на каждый обход (по обходу на игрока).
    pub fn nodes_touched(&self) -> u64 {
        self.nodes_touched
    }

    pub fn run(&mut self, iterations: u64) {
        for _ in 0..iterations {
            self.t += 1;
            for p in 0..self.tree.num_players {
                self.update(p);
            }
        }
    }

    fn update(&mut self, player: usize) {
        let tree = self.tree;
        let weight = match self.weighting {
            Weighting::Uniform => 1.0,
            Weighting::Linear => self.t as f64,
        };
        // Вниз: вероятности достижения, отдельно своя и «случай × соперники».
        for (id, n) in tree.nodes.iter().enumerate() {
            let mine =
                matches!(n.kind, Kind::Player(i) if tree.infosets[i as usize].player == player);
            for e in tree.kids(n) {
                let p = tree.edge_prob(n, e, &self.current);
                let c = tree.children[e] as usize;
                self.own[c] = if mine { self.own[id] * p } else { self.own[id] };
                self.others[c] = if mine {
                    self.others[id]
                } else {
                    self.others[id] * p
                };
            }
        }
        // Вверх: значения узлов и контрфактические сожаления.
        for (id, n) in tree.nodes.iter().enumerate().rev() {
            if let Kind::Terminal(u) = n.kind {
                self.value[id] = tree.utils[u as usize + player];
                continue;
            }
            let v: f64 = tree
                .kids(n)
                .map(|e| {
                    tree.edge_prob(n, e, &self.current) * self.value[tree.children[e] as usize]
                })
                .sum();
            self.value[id] = v;
            if let Kind::Player(i) = n.kind {
                let set = &tree.infosets[i as usize];
                if set.player == player {
                    for (a, e) in tree.kids(n).enumerate() {
                        let gain = self.value[tree.children[e] as usize] - v;
                        self.regrets[set.offset + a] += weight * self.others[id] * gain;
                    }
                }
            }
        }
        // Средняя стратегия с весом собственного достижения, затем новая текущая.
        for set in tree.infosets.iter().filter(|s| s.player == player) {
            let range = set.offset..set.offset + set.num_actions;
            // Собственная вероятность одинакова во всех историях инфосета.
            let own = self.own[set.nodes[0] as usize];
            for i in range.clone() {
                self.strategy_sum[i] += weight * own * self.current[i];
            }
            regret_matching(&self.regrets[range.clone()], &mut self.current[range]);
        }
        self.nodes_touched += tree.num_nodes() as u64;
    }

    /// Средняя стратегия: именно она сходится к равновесию.
    pub fn average_strategy(&self) -> Vec<f64> {
        self.tree.strategy_from(|set, out| {
            normalize(
                &self.strategy_sum[set.offset..set.offset + set.num_actions],
                out,
            )
        })
    }

    pub fn current_strategy(&self) -> &[f64] {
        &self.current
    }
}
