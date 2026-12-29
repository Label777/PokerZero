//! External-sampling MCCFR (Lanctot и др., 2009) с линейными весами и
//! отсечением по отрицательному сожалению, как в Pluribus
//! (Brown, Sandholm, 2019, <https://doi.org/10.1126/science.aay2400>).
//!
//! # Линейные веса
//! Итерация t имеет вес t. В таблице лежит `R = Σ s·r_s`. Порог и нижняя граница
//! отсечения применяются к `R / t`: это ровно то число, которое хранилось бы при
//! схеме Pluribus «после каждой итерации умножать всё на t/(t+1)».
//!
//! # Средняя стратегия
//! Инфосет игрока j должен получать вес, пропорциональный его собственной
//! вероятности дойти до инфосета, и ничему больше, что меняется со временем.
//! * 2 игрока без отсечения: при обходе за i ходы соперника j сэмплируются по его
//!   стратегии, а все ходы i перебираются. Поэтому сумма копится прямо в узлах j.
//! * 3+ игроков: в обходе за i третий игрок тоже сэмплируется, и вес зависел бы от
//!   его текущей стратегии. С отсечением вес зависел бы от того, что отсечено.
//!   В обоих случаях делается отдельный проход (UPDATE-STRATEGY из Pluribus):
//!   ходы j сэмплируются, ходы остальных перебираются все, отсечения нет.
//!   Отличие от Pluribus: прибавляется вся стратегия σ(I), а не единица к
//!   выбранному действию. Ожидание то же, разброс меньше.

use crate::game::{Game, Turn, MAX_ACTIONS};
use crate::rng::Rng;
use crate::tree::Tree;
use crate::{normalize, regret_matching};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Быстрый детерминированный хеш для маленьких ключей.
#[derive(Default, Clone, Copy)]
pub struct KeyHasher(u64);

impl KeyHasher {
    #[inline]
    fn mix(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(23) ^ x).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

impl Hasher for KeyHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.mix(b as u64);
        }
    }
    #[inline]
    fn write_u8(&mut self, x: u8) {
        self.mix(x as u64)
    }
    #[inline]
    fn write_u16(&mut self, x: u16) {
        self.mix(x as u64)
    }
    #[inline]
    fn write_u32(&mut self, x: u32) {
        self.mix(x as u64)
    }
    #[inline]
    fn write_u64(&mut self, x: u64) {
        self.mix(x)
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pruning {
    /// Действие пропускается, если R/t ниже порога (анте).
    pub threshold: f64,
    /// R/t не опускается ниже этой границы, чтобы действие могло вернуться.
    pub floor: f64,
    /// Доля обходов с отсечением; в остальных перебирается всё.
    pub probability: f64,
    /// Первые итерации идут без отсечения.
    pub start: u64,
}

impl Default for Pruning {
    /// 95% и отношение граница/порог = 310/300 взяты из Pluribus. Сам порог
    /// подобран под масштаб Leduc: в Pluribus он -300 млн при ставках в фишках.
    fn default() -> Self {
        Pruning {
            threshold: -300.0,
            floor: -310.0,
            probability: 0.95,
            start: 1_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    /// Все посещённые узлы, включая узлы случая и терминальные.
    pub nodes: u64,
    /// Сколько раз действие было пропущено (вместе со всем поддеревом).
    pub pruned: u64,
}

struct Slot {
    offset: u32,
    actions: u8,
}

pub struct Mccfr<'g, G: Game> {
    game: &'g G,
    pruning: Option<Pruning>,
    rng: Rng,
    t: u64,
    index: HashMap<G::Key, u32, BuildHasherDefault<KeyHasher>>,
    slots: Vec<Slot>,
    regrets: Vec<f64>,
    strategy_sum: Vec<f64>,
    pub stats: Stats,
}

/// Режим одного обхода за игрока.
#[derive(Clone, Copy)]
struct Pass {
    player: usize,
    prune: bool,
    /// Копить среднюю стратегию соперника прямо в этом обходе.
    average_here: bool,
}

impl<'g, G: Game> Mccfr<'g, G> {
    pub fn new(game: &'g G, pruning: Option<Pruning>, seed: u64) -> Self {
        Mccfr {
            game,
            pruning,
            rng: Rng::new(seed),
            t: 0,
            index: HashMap::default(),
            slots: vec![],
            regrets: vec![],
            strategy_sum: vec![],
            stats: Stats::default(),
        }
    }

    pub fn iterations(&self) -> u64 {
        self.t
    }

    /// Сколько инфосетов уже встретилось.
    pub fn num_infosets(&self) -> usize {
        self.slots.len()
    }

    /// Одна итерация: по одному обходу сожалений на каждого игрока (и, если
    /// нужно, по одному проходу средней стратегии).
    pub fn run(&mut self, iterations: u64) {
        let players = self.game.num_players();
        let separate = players > 2 || self.pruning.is_some();
        let root = self.game.root();
        for _ in 0..iterations {
            self.t += 1;
            for player in 0..players {
                if separate {
                    self.update_average(&root, player);
                }
                let prune = match self.pruning {
                    Some(p) => self.t > p.start && self.rng.next_f64() < p.probability,
                    None => false,
                };
                self.traverse(
                    &root,
                    Pass {
                        player,
                        prune,
                        average_here: !separate,
                    },
                );
            }
        }
    }

    /// Номер первого числа инфосета в таблицах; новый инфосет создаётся.
    #[inline]
    fn slot(&mut self, s: &G::State, actions: usize) -> usize {
        let key = self.game.key(s);
        if let Some(&i) = self.index.get(&key) {
            let slot = &self.slots[i as usize];
            debug_assert_eq!(slot.actions as usize, actions);
            return slot.offset as usize;
        }
        assert!(actions <= MAX_ACTIONS);
        let offset = self.regrets.len();
        self.index.insert(key, self.slots.len() as u32);
        self.slots.push(Slot {
            offset: offset as u32,
            actions: actions as u8,
        });
        self.regrets.resize(offset + actions, 0.0);
        self.strategy_sum.resize(offset + actions, 0.0);
        offset
    }

    fn traverse(&mut self, s: &G::State, pass: Pass) -> f64 {
        self.stats.nodes += 1;
        let game = self.game;
        let actor = match game.turn(s) {
            Turn::Terminal => return game.utility(s, pass.player),
            Turn::Chance => {
                let next = game.sample(s, &mut self.rng);
                return self.traverse(&next, pass);
            }
            Turn::Player(p) => p,
        };
        let n = game.num_actions(s);
        let at = self.slot(s, n);
        let mut buf = [0.0; MAX_ACTIONS];
        let sigma = &mut buf[..n];
        regret_matching(&self.regrets[at..at + n], sigma);
        let t = self.t as f64;

        if actor != pass.player {
            if pass.average_here {
                for a in 0..n {
                    self.strategy_sum[at + a] += t * sigma[a];
                }
            }
            let a = self.rng.pick(sigma);
            return self.traverse(&game.apply(s, a), pass);
        }

        let may_prune = pass.prune && !game.is_last_round(s);
        let threshold = self.pruning.map_or(f64::NEG_INFINITY, |p| p.threshold) * t;
        let mut values = [0.0; MAX_ACTIONS];
        let mut skipped = [false; MAX_ACTIONS];
        let mut v = 0.0;
        for a in 0..n {
            let next = game.apply(s, a);
            // sigma > 0 при отрицательном сожалении бывает, только если
            // отрицательны все: тогда не отсекаем ничего.
            if may_prune
                && sigma[a] == 0.0
                && self.regrets[at + a] < threshold
                && game.turn(&next) != Turn::Terminal
            {
                skipped[a] = true;
                self.stats.pruned += 1;
                continue;
            }
            values[a] = self.traverse(&next, pass);
            v += sigma[a] * values[a];
        }
        let floor = self.pruning.map_or(f64::NEG_INFINITY, |p| p.floor) * t;
        for a in (0..n).filter(|&a| !skipped[a]) {
            let r = &mut self.regrets[at + a];
            *r = (*r + t * (values[a] - v)).max(floor);
        }
        v
    }

    /// Проход средней стратегии: ходы `player` сэмплируются, остальные
    /// перебираются все, случай сэмплируется.
    fn update_average(&mut self, s: &G::State, player: usize) {
        self.stats.nodes += 1;
        let game = self.game;
        match game.turn(s) {
            Turn::Terminal => {}
            Turn::Chance => {
                let next = game.sample(s, &mut self.rng);
                self.update_average(&next, player);
            }
            Turn::Player(p) if p == player => {
                let n = game.num_actions(s);
                let at = self.slot(s, n);
                let mut buf = [0.0; MAX_ACTIONS];
                let sigma = &mut buf[..n];
                regret_matching(&self.regrets[at..at + n], sigma);
                for a in 0..n {
                    self.strategy_sum[at + a] += self.t as f64 * sigma[a];
                }
                let a = self.rng.pick(sigma);
                self.update_average(&game.apply(s, a), player);
            }
            Turn::Player(_) => {
                for a in 0..game.num_actions(s) {
                    self.update_average(&game.apply(s, a), player);
                }
            }
        }
    }

    /// Средняя стратегия в порядке дерева. Невстреченные инфосеты равномерны.
    pub fn average_strategy(&self, tree: &Tree<G::Key>) -> Vec<f64> {
        tree.strategy_from(|set, out| match self.index.get(&set.key) {
            Some(&i) => {
                let at = self.slots[i as usize].offset as usize;
                normalize(&self.strategy_sum[at..at + set.num_actions], out)
            }
            None => out.fill(1.0 / set.num_actions as f64),
        })
    }

    /// Накопленный вес средней стратегии в инфосете. В ожидании равен
    /// `Σ_t t · P(карты) · π_j(I)`, где π_j: собственное достижение игрока.
    pub fn average_weight(&self, key: &G::Key) -> f64 {
        self.index.get(key).map_or(0.0, |&i| {
            let slot = &self.slots[i as usize];
            let at = slot.offset as usize;
            self.strategy_sum[at..at + slot.actions as usize]
                .iter()
                .sum()
        })
    }

    /// Наименьшее R/t в таблице: для контроля нижней границы.
    pub fn min_regret(&self) -> f64 {
        self.regrets.iter().copied().fold(0.0, f64::min) / self.t.max(1) as f64
    }
}
