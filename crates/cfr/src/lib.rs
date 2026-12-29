//! CFR-алгоритмы Poker Zero, проверенные на играх с известным ответом.
//!
//! Единицы: все выигрыши и эксплуатируемость выражены в анте (ante) за раздачу.
//!
//! * [`game::Game`]: общий интерфейс игры в развёрнутой форме.
//! * [`tree::Tree`]: полностью развёрнутое дерево маленькой игры и точный лучший ответ.
//! * [`cfr::CfrSolver`]: vanilla CFR и Linear CFR (полный обход дерева).
//! * [`mccfr::Mccfr`]: external-sampling MCCFR с линейными весами и отсечением.
//!   Работает прямо через `Game`, дерево ему не нужно.

pub mod cfr;
pub mod game;
pub mod games;
pub mod mccfr;
pub mod rng;
pub mod tree;

/// Regret matching: вероятности пропорциональны положительным сожалениям;
/// если положительных нет, стратегия равномерная.
#[inline]
pub fn regret_matching(regrets: &[f64], out: &mut [f64]) {
    let sum: f64 = regrets.iter().map(|r| r.max(0.0)).sum();
    if sum > 0.0 {
        for (o, r) in out.iter_mut().zip(regrets) {
            *o = r.max(0.0) / sum;
        }
    } else {
        out.fill(1.0 / regrets.len() as f64);
    }
}

/// Нормирует накопленную сумму стратегий; пустая сумма даёт равномерную стратегию.
pub fn normalize(sum: &[f64], out: &mut [f64]) {
    let total: f64 = sum.iter().sum();
    if total > 0.0 {
        for (o, s) in out.iter_mut().zip(sum) {
            *o = s / total;
        }
    } else {
        out.fill(1.0 / sum.len() as f64);
    }
}
