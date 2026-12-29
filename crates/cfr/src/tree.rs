//! Полностью развёрнутое дерево маленькой игры: ожидаемые выигрыши, точный
//! лучший ответ, NashConv и эксплуатируемость.
//!
//! Определения (всё в анте за раздачу):
//! * `NashConv(σ) = Σ_i [ max_{σ'_i} u_i(σ'_i, σ_-i) − u_i(σ) ]`;
//! * `exploitability(σ) = NashConv(σ) / 2`, только для двух игроков с нулевой
//!   суммой: средний проигрыш лучшему сопернику относительно цены игры, если
//!   места чередуются.

use crate::game::{Game, Turn, MAX_ACTIONS};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Начало выигрышей в `utils`.
    Terminal(u32),
    Chance,
    /// Номер инфосета.
    Player(u32),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Node {
    pub kind: Kind,
    /// Начало детей в `children`.
    pub first: u32,
    pub count: u32,
}

#[derive(Clone, Debug)]
pub struct Infoset<K> {
    pub key: K,
    pub player: usize,
    pub num_actions: usize,
    /// Начало вероятностей в плоском массиве стратегии.
    pub offset: usize,
    pub(crate) nodes: Vec<u32>,
    /// Последний собственный (инфосет, действие) игрока: проверка perfect recall.
    prev: Option<(u32, u32)>,
}

/// Узлы лежат в прямом порядке обхода: родитель всегда раньше детей.
pub struct Tree<K> {
    pub(crate) nodes: Vec<Node>,
    pub(crate) children: Vec<u32>,
    /// Вероятности рёбер случая, параллельно `children` (для ходов игроков 0).
    pub(crate) chance: Vec<f64>,
    pub(crate) utils: Vec<f64>,
    pub infosets: Vec<Infoset<K>>,
    pub index: HashMap<K, u32>,
    pub num_players: usize,
    /// Длина плоского массива стратегии.
    pub num_probs: usize,
}

impl<K: Copy + Eq + std::hash::Hash + Ord + std::fmt::Debug> Tree<K> {
    /// Разворачивает игру. Паникует, если ключи инфосетов противоречивы
    /// (разный игрок или число действий) или нарушают perfect recall.
    pub fn build<G: Game<Key = K>>(game: &G) -> Self {
        let mut t = Tree {
            nodes: vec![],
            children: vec![],
            chance: vec![],
            utils: vec![],
            infosets: vec![],
            index: HashMap::new(),
            num_players: game.num_players(),
            num_probs: 0,
        };
        let mut prev = vec![None; t.num_players];
        t.add(game, &game.root(), &mut prev);
        t
    }

    fn add<G: Game<Key = K>>(
        &mut self,
        game: &G,
        s: &G::State,
        prev: &mut Vec<Option<(u32, u32)>>,
    ) -> u32 {
        let id = self.nodes.len() as u32;
        self.nodes.push(Node {
            kind: Kind::Chance,
            first: 0,
            count: 0,
        });
        match game.turn(s) {
            Turn::Terminal => {
                self.nodes[id as usize].kind = Kind::Terminal(self.utils.len() as u32);
                for p in 0..self.num_players {
                    self.utils.push(game.utility(s, p));
                }
            }
            Turn::Chance => {
                let n = game.num_outcomes(s);
                let first = self.reserve(id, n);
                let mut total = 0.0;
                for i in 0..n {
                    let (p, next) = game.outcome(s, i);
                    total += p;
                    self.chance[first + i] = p;
                    self.children[first + i] = self.add(game, &next, prev);
                }
                assert!(
                    (total - 1.0).abs() < 1e-9,
                    "сумма вероятностей случая {total}"
                );
            }
            Turn::Player(p) => {
                let n = game.num_actions(s);
                assert!((1..=MAX_ACTIONS).contains(&n));
                let key = game.key(s);
                let info = match self.index.get(&key) {
                    Some(&i) => i,
                    None => {
                        let i = self.infosets.len() as u32;
                        self.index.insert(key, i);
                        self.infosets.push(Infoset {
                            key,
                            player: p,
                            num_actions: n,
                            offset: self.num_probs,
                            nodes: vec![],
                            prev: prev[p],
                        });
                        self.num_probs += n;
                        i
                    }
                };
                let set = &mut self.infosets[info as usize];
                assert_eq!(
                    (set.player, set.num_actions),
                    (p, n),
                    "инфосет {key:?} противоречив"
                );
                assert_eq!(set.prev, prev[p], "нет perfect recall в инфосете {key:?}");
                set.nodes.push(id);
                self.nodes[id as usize].kind = Kind::Player(info);
                let first = self.reserve(id, n);
                let saved = prev[p];
                for a in 0..n {
                    prev[p] = Some((info, a as u32));
                    self.children[first + a] = self.add(game, &game.apply(s, a), prev);
                }
                prev[p] = saved;
            }
        }
        id
    }

    fn reserve(&mut self, id: u32, n: usize) -> usize {
        let first = self.children.len();
        self.children.resize(first + n, 0);
        self.chance.resize(first + n, 0.0);
        self.nodes[id as usize].first = first as u32;
        self.nodes[id as usize].count = n as u32;
        first
    }

    pub fn num_nodes(&self) -> usize {
        self.nodes.len()
    }

    pub(crate) fn kids(&self, n: &Node) -> std::ops::Range<usize> {
        n.first as usize..(n.first + n.count) as usize
    }

    pub fn uniform(&self) -> Vec<f64> {
        self.strategy_from(|set, out| out.fill(1.0 / set.num_actions as f64))
    }

    /// Собирает плоскую стратегию, заполняя каждый инфосет функцией.
    pub fn strategy_from(&self, mut f: impl FnMut(&Infoset<K>, &mut [f64])) -> Vec<f64> {
        let mut v = vec![0.0; self.num_probs];
        for set in &self.infosets {
            f(set, &mut v[set.offset..set.offset + set.num_actions]);
        }
        v
    }

    /// Вероятность ребра `e` (индекс в `children`), выходящего из узла `n`.
    #[inline]
    pub(crate) fn edge_prob(&self, n: &Node, e: usize, strategy: &[f64]) -> f64 {
        match n.kind {
            Kind::Player(i) => strategy[self.infosets[i as usize].offset + e - n.first as usize],
            _ => self.chance[e],
        }
    }

    /// Ожидаемый выигрыш каждого игрока, если все играют по `strategy`.
    pub fn expected_values(&self, strategy: &[f64]) -> Vec<f64> {
        let mut reach = vec![0.0; self.nodes.len()];
        reach[0] = 1.0;
        let mut ev = vec![0.0; self.num_players];
        for (id, n) in self.nodes.iter().enumerate() {
            if let Kind::Terminal(u) = n.kind {
                for (p, e) in ev.iter_mut().enumerate() {
                    *e += reach[id] * self.utils[u as usize + p];
                }
            }
            for e in self.kids(n) {
                reach[self.children[e] as usize] = reach[id] * self.edge_prob(n, e, strategy);
            }
        }
        ev
    }

    /// Значение точного лучшего ответа игрока `player` на стратегии остальных.
    ///
    /// Действие выбирается одно на весь инфосет: максимизируется сумма по всем
    /// его историям с весом «случай × соперники», поэтому скрытые карты
    /// отвечающему не видны.
    pub fn best_response_value(&self, strategy: &[f64], player: usize) -> f64 {
        let mut cf = vec![0.0; self.nodes.len()];
        cf[0] = 1.0;
        for (id, n) in self.nodes.iter().enumerate() {
            let mine =
                matches!(n.kind, Kind::Player(i) if self.infosets[i as usize].player == player);
            for e in self.kids(n) {
                let p = if mine {
                    1.0
                } else {
                    self.edge_prob(n, e, strategy)
                };
                cf[self.children[e] as usize] = cf[id] * p;
            }
        }
        let mut br = BestResponse {
            tree: self,
            strategy,
            player,
            cf,
            value: vec![f64::NAN; self.nodes.len()],
            choice: vec![usize::MAX; self.infosets.len()],
        };
        br.value(0)
    }

    pub fn nash_conv(&self, strategy: &[f64]) -> f64 {
        let ev = self.expected_values(strategy);
        (0..self.num_players)
            .map(|p| self.best_response_value(strategy, p) - ev[p])
            .sum()
    }

    /// NashConv / 2, в анте за раздачу. Только для двух игроков.
    pub fn exploitability(&self, strategy: &[f64]) -> f64 {
        assert_eq!(self.num_players, 2, "для 3+ игроков используйте nash_conv");
        self.nash_conv(strategy) / 2.0
    }
}

struct BestResponse<'a, K> {
    tree: &'a Tree<K>,
    strategy: &'a [f64],
    player: usize,
    /// Вероятность дойти до узла без учёта собственных ходов.
    cf: Vec<f64>,
    value: Vec<f64>,
    choice: Vec<usize>,
}

impl<K: Copy + Eq + std::hash::Hash + Ord + std::fmt::Debug> BestResponse<'_, K> {
    fn value(&mut self, id: u32) -> f64 {
        let known = self.value[id as usize];
        if !known.is_nan() {
            return known;
        }
        let tree = self.tree;
        let n = tree.nodes[id as usize];
        let v = match n.kind {
            Kind::Terminal(u) => tree.utils[u as usize + self.player],
            Kind::Player(i) if tree.infosets[i as usize].player == self.player => {
                let a = self.best_action(i as usize);
                self.value(tree.children[n.first as usize + a])
            }
            _ => {
                let mut sum = 0.0;
                for e in tree.kids(&n) {
                    sum += tree.edge_prob(&n, e, self.strategy) * self.value(tree.children[e]);
                }
                sum
            }
        };
        self.value[id as usize] = v;
        v
    }

    fn best_action(&mut self, info: usize) -> usize {
        if self.choice[info] != usize::MAX {
            return self.choice[info];
        }
        let tree = self.tree;
        let set = &tree.infosets[info];
        let mut best = (f64::NEG_INFINITY, 0);
        for a in 0..set.num_actions {
            let mut q = 0.0;
            for &h in &set.nodes {
                let child = tree.children[tree.nodes[h as usize].first as usize + a];
                q += self.cf[h as usize] * self.value(child);
            }
            if q > best.0 {
                best = (q, a);
            }
        }
        self.choice[info] = best.1;
        best.1
    }
}
