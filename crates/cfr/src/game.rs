//! Интерфейс игры в развёрнутой форме (extensive-form game).

use crate::rng::Rng;
use std::fmt::Debug;
use std::hash::Hash;

/// Больше действий в одной точке решения не поддерживается (буферы на стеке).
pub const MAX_ACTIONS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Terminal,
    Chance,
    /// Ходит игрок с этим номером (с нуля).
    Player(usize),
}

/// Игра с N игроками, случайными узлами и скрытой информацией.
///
/// Требуется идеальная память (perfect recall): по ключу инфосета игрок обязан
/// однозначно восстанавливать все свои прошлые инфосеты и действия.
/// Для маленьких игр это проверяет [`crate::tree::Tree::build`].
pub trait Game {
    type State: Clone;
    /// Ключ инфосета. Должен различать игроков и содержать только то, что
    /// видит ходящий игрок.
    type Key: Copy + Eq + Hash + Ord + Debug;

    fn num_players(&self) -> usize;
    fn root(&self) -> Self::State;
    fn turn(&self, s: &Self::State) -> Turn;

    /// Число действий, 1..=MAX_ACTIONS. Только для узлов игроков.
    fn num_actions(&self, s: &Self::State) -> usize;
    fn apply(&self, s: &Self::State, action: usize) -> Self::State;
    fn key(&self, s: &Self::State) -> Self::Key;

    /// Число исходов случая. Только для узлов случая; нужно полному обходу.
    fn num_outcomes(&self, s: &Self::State) -> usize;
    /// Исход случая номер `i`: его вероятность и следующее состояние.
    fn outcome(&self, s: &Self::State, i: usize) -> (f64, Self::State);
    /// Случайный исход. Большие игры переопределяют, чтобы не перебирать исходы.
    fn sample(&self, s: &Self::State, rng: &mut Rng) -> Self::State {
        let x = rng.next_f64();
        let mut acc = 0.0;
        let n = self.num_outcomes(s);
        for i in 0..n - 1 {
            let (p, next) = self.outcome(s, i);
            acc += p;
            if x < acc {
                return next;
            }
        }
        self.outcome(s, n - 1).1
    }

    /// Выигрыш игрока в терминальном узле, в анте.
    fn utility(&self, s: &Self::State, player: usize) -> f64;

    /// Размах выигрышей Δ: наибольший минус наименьший выигрыш игрока за раздачу
    /// (максимум по игрокам), в анте. Масштаб для порога отсечения.
    fn payoff_range(&self) -> f64;

    /// Последний ли это круг торговли. На нём отсечение по сожалению запрещено.
    fn is_last_round(&self, s: &Self::State) -> bool;

    /// Читаемое имя инфосета.
    fn describe(&self, key: Self::Key) -> String;
}
