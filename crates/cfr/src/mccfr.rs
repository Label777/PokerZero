//! External-sampling MCCFR (Lanctot и др., 2009) с линейными весами и
//! отсечением по отрицательному сожалению, как в Pluribus
//! (Brown, Sandholm, 2019, <https://doi.org/10.1126/science.aay2400>).
//!
//! # Линейные веса
//! Итерация t имеет вес t. В таблице лежит `R = Σ s·r_s`.
//!
//! # Порог отсечения
//! Порог и нижняя граница заданы в долях размаха выигрышей Δ ([`Game::payoff_range`]).
//! К чему они применяются, решает [`Scale`]:
//! * `Average`: к `R / W(I)`, где W(I) = сумма весов t обходов, в которых владелец
//!   инфосета в нём ходил. Это число всегда в [-1, 1] размаха и не зависит от того,
//!   как часто в инфосет попадают. Пока действие не пропускают, оно равно среднему
//!   сожалению на посещение. Для пропускаемого действия это уже не так: `R` стоит, а
//!   W растёт, `R / W(I)` поднимается обратно к порогу, и действие снова
//!   перебирается. Поэтому действие, теряющее долю r > c размаха, пропускается не в
//!   95% посещений, а примерно в min(0.95, 1 - c/r).
//! * `Constant`: к `R / t`, то есть к сожалению в единицах веса текущей итерации.
//!   Так устроен Pluribus: сожаления целые, порог и граница постоянны, а после
//!   начальной фазы веса итераций одинаковы. Среднее сожаление на пороге -C равно
//!   -2CΔ/(t+1) и стремится к нулю: чем дольше счёт, тем строже порог.
//!
//! # Средняя стратегия
//! Инфосет игрока j должен получать вес, пропорциональный его собственной
//! вероятности дойти до инфосета, и ничему больше, что меняется со временем.
//! * 2 игрока: при обходе за i ходы соперника j сэмплируются по его стратегии, а
//!   все ходы i перебираются. Поэтому сумма копится прямо в узлах j. Под
//!   действиями i ниже порога обход бывает лишь с вероятностью 1 - p, и там вес
//!   умножается на 1/(1 - p): ожидание то же, что без отсечения.
//! * 3+ игроков: в обходе за i третий игрок тоже сэмплируется, и вес зависел бы от
//!   его текущей стратегии. Делается отдельный проход (UPDATE-STRATEGY из Pluribus):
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

/// К какой величине применяются порог и граница (см. описание модуля).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    /// `R / W(I)`; без пропусков это среднее сожаление на посещение.
    Average,
    /// `R / t`, как постоянный порог Pluribus.
    Constant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pruning {
    pub scale: Scale,
    /// Действие пропускается, если сожаление ниже порога (в долях Δ).
    pub threshold: f64,
    /// Сожаление не опускается ниже этой границы (в долях Δ), чтобы действие
    /// могло вернуться.
    pub floor: f64,
    /// Доля обходов с отсечением, меньше 1; в остальных перебирается всё.
    pub probability: f64,
    /// Первые итерации идут без отсечения.
    pub start: u64,
}

impl Default for Pruning {
    /// 95% и отношение граница/порог = 310/300 взяты из Pluribus, остальное
    /// подобрано на Leduc (README, раздел про отсечение).
    fn default() -> Self {
        Pruning {
            scale: Scale::Average,
            threshold: -0.03,
            floor: -0.03 * 310.0 / 300.0,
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
    /// Обходов сожалений всего и сколько из них шло с отсечением.
    pub passes: u64,
    pub pruning_passes: u64,
}

struct Slot {
    offset: u32,
    actions: u8,
    /// Сумма весов t посещений хозяином инфосета. Ведётся только с отсечением.
    visits: f64,
}

pub struct Mccfr<'g, G: Game> {
    game: &'g G,
    pruning: Option<Pruning>,
    payoff_range: f64,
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
    /// Вес, с которым в этом обходе копится средняя стратегия соперника
    /// (0, если для неё есть отдельный проход).
    weight: f64,
    /// Во сколько раз растёт `weight` под действиями, которые обход с отсечением
    /// пропустил бы.
    detour: f64,
}

impl<'g, G: Game> Mccfr<'g, G> {
    pub fn new(game: &'g G, pruning: Option<Pruning>, seed: u64) -> Self {
        if let Some(p) = pruning {
            assert!(p.threshold < 0.0 && p.floor <= p.threshold);
            assert!((0.0..1.0).contains(&p.probability));
        }
        Mccfr {
            game,
            pruning,
            payoff_range: game.payoff_range(),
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
        let separate = players > 2;
        let root = self.game.root();
        for _ in 0..iterations {
            self.t += 1;
            for player in 0..players {
                if separate {
                    self.update_average(&root, player);
                }
                let (prune, detour) = match self.pruning {
                    Some(p) if self.t > p.start => (
                        self.rng.next_f64() < p.probability,
                        1.0 / (1.0 - p.probability),
                    ),
                    _ => (false, 1.0),
                };
                self.stats.passes += 1;
                self.stats.pruning_passes += u64::from(prune);
                self.traverse(
                    &root,
                    Pass {
                        player,
                        prune,
                        weight: if separate { 0.0 } else { self.t as f64 },
                        detour,
                    },
                );
            }
        }
    }

    /// Перевод долей Δ в единицы таблицы `R` для инфосета.
    #[inline]
    fn unit(&self, scale: Scale, slot: &Slot) -> f64 {
        self.payoff_range
            * match scale {
                Scale::Average => slot.visits,
                Scale::Constant => self.t as f64,
            }
    }

    /// Номер инфосета и номер его первого числа в таблицах; новый создаётся.
    #[inline]
    fn slot(&mut self, s: &G::State, actions: usize) -> (usize, usize) {
        let key = self.game.key(s);
        if let Some(&i) = self.index.get(&key) {
            let slot = &self.slots[i as usize];
            debug_assert_eq!(slot.actions as usize, actions);
            return (i as usize, slot.offset as usize);
        }
        assert!(actions <= MAX_ACTIONS);
        let offset = self.regrets.len();
        self.index.insert(key, self.slots.len() as u32);
        self.slots.push(Slot {
            offset: offset as u32,
            actions: actions as u8,
            visits: 0.0,
        });
        self.regrets.resize(offset + actions, 0.0);
        self.strategy_sum.resize(offset + actions, 0.0);
        (self.slots.len() - 1, offset)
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
        let (i, at) = self.slot(s, n);
        let mut buf = [0.0; MAX_ACTIONS];
        let sigma = &mut buf[..n];
        regret_matching(&self.regrets[at..at + n], sigma);
        let t = self.t as f64;

        if actor != pass.player {
            if pass.weight > 0.0 {
                for a in 0..n {
                    self.strategy_sum[at + a] += pass.weight * sigma[a];
                }
            }
            let a = self.rng.pick(sigma);
            return self.traverse(&game.apply(s, a), pass);
        }

        let last_round = game.is_last_round(s);
        let (threshold, floor) = match self.pruning {
            Some(p) => {
                self.slots[i].visits += t;
                let unit = self.unit(p.scale, &self.slots[i]);
                (p.threshold * unit, p.floor * unit)
            }
            None => (f64::NEG_INFINITY, f64::NEG_INFINITY),
        };
        let mut values = [0.0; MAX_ACTIONS];
        let mut skipped = [false; MAX_ACTIONS];
        let mut v = 0.0;
        for a in 0..n {
            let next = game.apply(s, a);
            let mut below = pass;
            // sigma > 0 при отрицательном сожалении бывает, только если
            // отрицательны все: тогда не отсекаем ничего.
            if !last_round
                && sigma[a] == 0.0
                && self.regrets[at + a] < threshold
                && game.turn(&next) != Turn::Terminal
            {
                if pass.prune {
                    skipped[a] = true;
                    self.stats.pruned += 1;
                    continue;
                }
                // Дважды не умножаем: вероятность дойти сюда 1 - p, а не её степень.
                below.weight = pass.weight * pass.detour;
                below.detour = 1.0;
            }
            values[a] = self.traverse(&next, below);
            v += sigma[a] * values[a];
        }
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
                let (_, at) = self.slot(s, n);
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

    /// Наименьшее сожаление в таблице, в долях Δ: для контроля нижней границы.
    pub fn min_regret(&self, scale: Scale) -> f64 {
        let mut min = 0.0f64;
        for slot in &self.slots {
            let at = slot.offset as usize;
            let unit = self.unit(scale, slot);
            for r in &self.regrets[at..at + slot.actions as usize] {
                if unit > 0.0 {
                    min = min.min(r / unit);
                }
            }
        }
        min
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Игра без случая. Игрок 0 выбирает одно из четырёх действий: нулевое сразу
    /// завершает раздачу, после остальных игрок 1 делает единственный ход.
    /// Игра записывает, какие исходы посетил обход.
    struct Probe {
        last_round: bool,
        seen: RefCell<Vec<usize>>,
    }

    const PAY: [f64; 4] = [-1.0, 3.0, -2.0, 0.5];

    impl Game for Probe {
        /// (действие игрока 0, раздача окончена)
        type State = (Option<usize>, bool);
        type Key = u8;

        fn num_players(&self) -> usize {
            2
        }
        fn root(&self) -> Self::State {
            (None, false)
        }
        fn turn(&self, s: &Self::State) -> Turn {
            match s {
                (_, true) => Turn::Terminal,
                (None, _) => Turn::Player(0),
                _ => Turn::Player(1),
            }
        }
        fn num_actions(&self, s: &Self::State) -> usize {
            if s.0.is_none() {
                4
            } else {
                1
            }
        }
        fn apply(&self, s: &Self::State, a: usize) -> Self::State {
            match s.0 {
                None => (Some(a), a == 0),
                first => (first, true),
            }
        }
        fn key(&self, s: &Self::State) -> u8 {
            s.0.map_or(0, |a| a as u8)
        }
        fn num_outcomes(&self, _: &Self::State) -> usize {
            unreachable!()
        }
        fn outcome(&self, _: &Self::State, _: usize) -> (f64, Self::State) {
            unreachable!()
        }
        fn utility(&self, s: &Self::State, player: usize) -> f64 {
            let a = s.0.unwrap();
            self.seen.borrow_mut().push(a);
            if player == 0 {
                PAY[a]
            } else {
                -PAY[a]
            }
        }
        fn payoff_range(&self) -> f64 {
            10.0
        }
        fn is_last_round(&self, _: &Self::State) -> bool {
            self.last_round
        }
        fn describe(&self, key: u8) -> String {
            key.to_string()
        }
    }

    const T: u64 = 100;
    /// Вес прошлых посещений корня; вместе с текущим обходом W = 500.
    const PAST: f64 = 400.0;

    fn rule(scale: Scale) -> Pruning {
        // В единицах R: порог -100 и граница -200 для обоих правил.
        let unit = match scale {
            Scale::Average => 10.0 * (PAST + T as f64),
            Scale::Constant => 10.0 * T as f64,
        };
        Pruning {
            scale,
            threshold: -100.0 / unit,
            floor: -200.0 / unit,
            ..Pruning::default()
        }
    }

    /// Один обход за игрока 0 с заданными сожалениями в корне. Возвращает
    /// посещённые исходы, сожаления после обхода и число пропусков.
    fn step(
        regrets: [f64; 4],
        scale: Scale,
        prune: bool,
        last: bool,
    ) -> (Vec<usize>, Vec<f64>, u64) {
        let game = Probe {
            last_round: last,
            seen: RefCell::default(),
        };
        let mut solver = Mccfr::new(&game, Some(rule(scale)), 1);
        let (i, at) = solver.slot(&game.root(), 4);
        solver.t = T;
        solver.slots[i].visits = PAST;
        solver.regrets[at..at + 4].copy_from_slice(&regrets);
        let pass = Pass {
            player: 0,
            prune,
            weight: 1.0,
            detour: 20.0,
        };
        solver.traverse(&game.root(), pass);
        let after = solver.regrets[at..at + 4].to_vec();
        let pruned = solver.stats.pruned;
        (game.seen.into_inner(), after, pruned)
    }

    const SCALES: [Scale; 2] = [Scale::Average, Scale::Constant];

    #[test]
    fn skips_exactly_the_actions_below_threshold() {
        // Играется только действие 1, цена узла 3. Действие 2 ниже порога -100,
        // действие 3 чуть выше него.
        for scale in SCALES {
            let (seen, after, pruned) = step([-50.0, 7.0, -101.0, -99.0], scale, true, false);
            assert_eq!(seen, [0, 1, 3]);
            assert_eq!(pruned, 1);
            // Пропущенное не изменилось ни на бит, у прочих r += t·(v_a - v),
            // не ниже границы -200.
            assert_eq!(after, [-200.0, 7.0, -101.0, -200.0]);
        }
    }

    #[test]
    fn full_pass_visits_and_updates_everything() {
        for scale in SCALES {
            let (seen, after, pruned) = step([-50.0, 7.0, -101.0, -99.0], scale, false, false);
            assert_eq!((seen, pruned), (vec![0, 1, 2, 3], 0));
            assert_eq!(after, [-200.0, 7.0, -200.0, -200.0]);
        }
    }

    #[test]
    fn updates_above_floor_are_exact() {
        // Играется действие 2 (цена -2): остальные только растут.
        let (seen, after, _) = step([-150.0, -500.0, 1.0, -150.0], Scale::Average, true, false);
        // 1 и 3 ниже порога и пропущены, 0 ведёт к концу раздачи.
        assert_eq!(seen, [0, 2]);
        assert_eq!(after, [-150.0 + 100.0, -500.0, 1.0, -150.0]);
    }

    #[test]
    fn terminal_actions_are_never_skipped() {
        for scale in SCALES {
            let (seen, after, pruned) = step([-150.0, 7.0, -150.0, 7.0], scale, true, false);
            assert_eq!((seen, pruned), (vec![0, 1, 3], 1));
            assert_eq!(after[0], -200.0);
            assert_eq!(after[2], -150.0);
        }
    }

    #[test]
    fn nothing_is_skipped_when_all_regrets_are_negative() {
        // Положительных нет: стратегия равномерная, все действия играются.
        let (seen, after, pruned) = step([-150.0; 4], Scale::Average, true, false);
        assert_eq!((seen, pruned), (vec![0, 1, 2, 3], 0));
        let v = PAY.iter().sum::<f64>() / 4.0;
        for a in 0..4 {
            assert!((after[a] - (-150.0 + 100.0 * (PAY[a] - v)).max(-200.0)).abs() < 1e-9);
        }
    }

    #[test]
    fn nothing_is_skipped_on_the_last_round() {
        let (seen, _, pruned) = step([-150.0, 7.0, -150.0, -150.0], Scale::Average, true, true);
        assert_eq!((seen, pruned), (vec![0, 1, 2, 3], 0));
    }

    /// Порог среднего сожаления значит одно и то же при любом t, постоянный
    /// ужесточается: то же среднее сожаление со временем оказывается ниже него.
    #[test]
    fn average_scale_does_not_drift_with_time() {
        let game = Probe {
            last_round: false,
            seen: RefCell::default(),
        };
        let skipped = |scale, t: u64| {
            let p = Pruning {
                scale,
                threshold: -0.05,
                floor: -1.0,
                ..Pruning::default()
            };
            let mut solver = Mccfr::new(&game, Some(p), 1);
            let (i, at) = solver.slot(&game.root(), 4);
            solver.t = t;
            let past = (t * (t - 1) / 2) as f64;
            solver.slots[i].visits = past;
            // Среднее сожаление -1% размаха (10): выше порога -5%.
            solver.regrets[at..at + 4].copy_from_slice(&[0.0, 1.0, -0.1 * past, 0.0]);
            let pass = Pass {
                player: 0,
                prune: true,
                weight: 0.0,
                detour: 1.0,
            };
            solver.traverse(&game.root(), pass);
            solver.stats.pruned
        };
        assert_eq!(
            [3, 1_000, 10_000_000].map(|t| skipped(Scale::Average, t)),
            [0; 3]
        );
        assert_eq!(
            [3, 1_000, 10_000_000].map(|t| skipped(Scale::Constant, t)),
            [0, 1, 1]
        );
    }

    #[test]
    fn pruning_waits_for_start_and_covers_95_percent() {
        let game = crate::games::Kuhn::new(2);
        let p = Pruning {
            start: 500,
            ..Pruning::default()
        };
        let mut solver = Mccfr::new(&game, Some(p), 4);
        solver.run(500);
        assert_eq!(
            (solver.stats.passes, solver.stats.pruning_passes),
            (1_000, 0)
        );
        solver.run(50_000);
        let share = solver.stats.pruning_passes as f64 / 100_000.0;
        // Стандартная ошибка 0.0007, допуск 5 ошибок.
        assert!((share - 0.95).abs() < 0.0035, "{share}");
    }

    /// Средняя стратегия соперника под действием ниже порога: в обходе с
    /// отсечением вес 0, в полном 20, в остальных местах всегда 1.
    #[test]
    fn average_weight_compensates_skipped_passes() {
        let weights = |prune, last_round| {
            let game = Probe {
                last_round,
                seen: RefCell::default(),
            };
            let mut solver = Mccfr::new(&game, Some(rule(Scale::Average)), 1);
            let (i, at) = solver.slot(&game.root(), 4);
            solver.t = T;
            solver.slots[i].visits = PAST;
            solver.regrets[at..at + 4].copy_from_slice(&[-50.0, 7.0, -101.0, -99.0]);
            let pass = Pass {
                player: 0,
                prune,
                weight: 1.0,
                detour: 20.0,
            };
            solver.traverse(&game.root(), pass);
            [1, 2, 3].map(|key| solver.average_weight(&key))
        };
        assert_eq!(weights(true, false), [1.0, 0.0, 1.0]);
        assert_eq!(weights(false, false), [1.0, 20.0, 1.0]);
        // На последнем круге ничего не пропускают, поэтому и возмещать нечего.
        assert_eq!(weights(true, true), [1.0; 3]);
        assert_eq!(weights(false, true), [1.0; 3]);
    }

    /// До `start` пропусков нет, значит и вес под действием ниже порога обычный.
    #[test]
    fn average_weight_is_plain_before_start() {
        let game = Probe {
            last_round: false,
            seen: RefCell::default(),
        };
        let p = Pruning {
            start: 5,
            ..Pruning::default()
        };
        let mut solver = Mccfr::new(&game, Some(p), 1);
        let (_, at) = solver.slot(&game.root(), 4);
        solver.regrets[at..at + 4].copy_from_slice(&[0.0, 1e6, -1e6, 0.0]);
        solver.run(5);
        // Под действием 2 соперник ходил в каждом из пяти обходов: 1+2+3+4+5.
        assert_eq!(solver.average_weight(&2), 15.0);
    }

    #[test]
    fn defaults_are_the_documented_ones() {
        let p = Pruning::default();
        assert_eq!(p.scale, Scale::Average);
        assert_eq!(p.threshold, -0.03);
        assert!((p.floor + 0.031).abs() < 1e-12);
        assert_eq!((p.probability, p.start), (0.95, 1_000));
    }

    /// Два действия ниже порога подряд: монета на обход одна, поэтому вес под
    /// обоими 20, а не 400.
    #[test]
    fn nested_skips_are_compensated_once() {
        let game = crate::games::Leduc::new();
        let mut solver = Mccfr::new(&game, Some(rule(Scale::Constant)), 1);
        solver.t = T;
        let mut deep = vec![];
        for deal in 0..30 {
            // Чек (ниже порога), рейз соперника, рейз (ниже порога), ход соперника.
            let mut s = game.outcome(&game.root(), deal).1;
            for (a, regrets) in [
                (0, &[-1e6, 1.0][..]),
                (1, &[0.0, 1.0]),
                (2, &[0.0, 1.0, -1e6]),
            ] {
                let (_, at) = solver.slot(&s, regrets.len());
                solver.regrets[at..at + regrets.len()].copy_from_slice(regrets);
                s = game.apply(&s, a);
            }
            deep.push(game.key(&s));
        }
        let pass = Pass {
            player: 0,
            prune: false,
            weight: 1.0,
            detour: 20.0,
        };
        solver.traverse(&game.root(), pass);
        deep.sort();
        deep.dedup();
        assert_eq!(deep.len(), 6);
        let total: f64 = deep.iter().map(|k| solver.average_weight(k)).sum();
        assert_eq!(total, 20.0);
    }

    /// Проход средней стратегии (нужен для 3+ игроков): вклад в инфосет игрока
    /// равен t · P(карты) · его собственная вероятность дойти до инфосета. Ходы
    /// соперников на вес не влияют. Сожаления заморожены, ожидание считается
    /// точным перебором дерева и сравнивается с 100 000 проходов.
    #[test]
    fn average_pass_weights_by_own_reach() {
        use crate::games::Kuhn;
        type K = <Kuhn as Game>::Key;
        let game = Kuhn::new(3);
        let mut solver = Mccfr::new(&game, None, 7);
        solver.t = 10;
        // Первый ход игрока 0: пас 0.25, ставка 0.75. Остальные инфосеты равномерны.
        let root = game.root();
        for deal in 0..game.num_outcomes(&root) {
            let (_, at) = solver.slot(&game.outcome(&root, deal).1, 2);
            solver.regrets[at..at + 2].copy_from_slice(&[1.0, 3.0]);
        }
        let passes = 100_000;
        for _ in 0..passes {
            solver.update_average(&root, 0);
        }

        fn expect(
            m: &Mccfr<'_, Kuhn>,
            s: &<Kuhn as Game>::State,
            reach: f64,
            out: &mut HashMap<K, f64>,
        ) {
            let game = m.game;
            match game.turn(s) {
                Turn::Terminal => {}
                Turn::Chance => {
                    for i in 0..game.num_outcomes(s) {
                        let (p, next) = game.outcome(s, i);
                        expect(m, &next, reach * p, out);
                    }
                }
                Turn::Player(p) => {
                    let n = game.num_actions(s);
                    let mut sigma = [0.0; MAX_ACTIONS];
                    match m.index.get(&game.key(s)) {
                        Some(&i) => {
                            let at = m.slots[i as usize].offset as usize;
                            regret_matching(&m.regrets[at..at + n], &mut sigma[..n]);
                        }
                        None => sigma[..n].fill(1.0 / n as f64),
                    }
                    if p == 0 {
                        *out.entry(game.key(s)).or_default() += m.t as f64 * reach;
                    }
                    for (a, &prob) in sigma[..n].iter().enumerate() {
                        let own = if p == 0 { prob } else { 1.0 };
                        expect(m, &game.apply(s, a), reach * own, out);
                    }
                }
            }
        }
        let mut expected = HashMap::new();
        expect(&solver, &root, 1.0, &mut expected);
        // 4 карты игрока 0 · (первый ход + 3 продолжения после паса).
        assert_eq!(expected.len(), 16);
        let mut deep = 0;
        for (key, want) in &expected {
            let got = solver.average_weight(key) / passes as f64;
            let name = game.describe(*key);
            assert!(
                (got / want - 1.0).abs() < 0.05,
                "{name}: {got} вместо {want}"
            );
            if *want < 1.0 {
                deep += 1;
            }
        }
        // Глубокие инфосеты: 10 · 1/4 · 0.25 = 0.625 за проход.
        assert_eq!(deep, 12);
    }
}
