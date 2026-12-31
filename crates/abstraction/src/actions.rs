//! Action abstraction: which bets the solver considers, and how a real bet of
//! another size is mapped onto them.
//!
//! A size is a fraction of the pot after calling: `f` raises to
//! `current bet + f * (pot + call)`. So `1.0` is a pot-sized bet or raise.
//!
//! Clamping: an amount below the minimum raise becomes the minimum raise; one
//! that reaches the all-in level becomes that level; equal amounts are merged.
//! The all-in level is the smaller of the player's stack and the largest total
//! any opponent can still match, because chips above it always come back.

use pz_engine::{Action, Chips, Config, IllegalAction, State, Street};
use std::fmt;

/// Most pot fractions in one level; all-in comes on top of them.
pub const MAX_SIZES: usize = 14;

/// Raise sizes offered at one raise number.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub pot_fractions: Vec<f64>,
    pub all_in: bool,
}

impl Level {
    pub fn new(pot_fractions: &[f64], all_in: bool) -> Level {
        Level {
            pot_fractions: pot_fractions.to_vec(),
            all_in,
        }
    }
}

/// For every street, levels by the number of raises already made on it (the
/// blinds do not count). The last level is used for all later raises.
#[derive(Clone, Debug, PartialEq)]
pub struct BetMenu {
    streets: [Vec<Level>; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuError {
    NoLevels(Street),
    /// Each level needs at most 14 fractions, and at least one if it has no
    /// all-in.
    SizeCount(Street),
    /// Fractions must be finite, positive and strictly increasing.
    BadFraction(Street),
}

impl fmt::Display for MenuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MenuError::NoLevels(s) => write!(f, "{s:?}: no levels"),
            MenuError::SizeCount(s) => write!(
                f,
                "{s:?}: each level needs 1 to {MAX_SIZES} pot fractions, or all-in"
            ),
            MenuError::BadFraction(s) => {
                write!(
                    f,
                    "{s:?}: fractions must be positive and strictly increasing"
                )
            }
        }
    }
}

impl std::error::Error for MenuError {}

/// Up to 17 actions without heap memory: fold, check or call, then raises in
/// increasing order. Every raise is `RaiseTo`, all-in included.
#[derive(Clone, Copy, Debug)]
pub struct ActionList {
    items: [Action; MAX_SIZES + 3],
    len: usize,
}

impl ActionList {
    fn push(&mut self, a: Action) {
        self.items[self.len] = a;
        self.len += 1;
    }
}

impl std::ops::Deref for ActionList {
    type Target = [Action];
    #[inline]
    fn deref(&self) -> &[Action] {
        &self.items[..self.len]
    }
}

/// A real raise expressed through menu raises: `low` with probability `p_low`,
/// otherwise `high`. They are equal when no choice is left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Translation {
    pub low: Chips,
    pub high: Chips,
    pub p_low: f64,
}

impl Translation {
    /// `u` is a uniform number in `[0, 1)`.
    pub fn pick(&self, u: f64) -> Action {
        Action::RaiseTo(if u < self.p_low { self.low } else { self.high })
    }
}

/// Pseudo-harmonic mapping of Ganzfried and Sandholm (2013): probability of
/// mapping bet `x` to `a` when `a <= x <= b`, all as pot fractions.
pub fn pseudo_harmonic(a: f64, b: f64, x: f64) -> f64 {
    debug_assert!(0.0 <= a && a < b && a <= x && x <= b);
    (b - x) * (1.0 + a) / ((b - a) * (1.0 + x))
}

/// A betting state plus the number of raises on the current street.
#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub state: State,
    pub raises: u8,
}

impl Node {
    pub fn new(cfg: &Config) -> Node {
        Node {
            state: State::new(cfg),
            raises: 0,
        }
    }

    #[inline]
    pub fn apply(&mut self, a: Action) -> Result<(), IllegalAction> {
        let (street, bet) = (self.state.street(), self.state.current_bet());
        self.state.apply(a)?;
        if self.state.street() != street {
            self.raises = 0;
        } else if self.state.current_bet() > bet {
            self.raises = self.raises.saturating_add(1);
        }
        Ok(())
    }
}

/// Pot after the player to act has called, the unit of all sizes.
fn pot_after_call(s: &State, to_call: Chips) -> f64 {
    (s.pot_total() + to_call) as f64
}

impl BetMenu {
    /// Levels for preflop, flop, turn and river.
    pub fn new(streets: [Vec<Level>; 4]) -> Result<BetMenu, MenuError> {
        const S: [Street; 4] = [Street::Preflop, Street::Flop, Street::Turn, Street::River];
        for (levels, s) in streets.iter().zip(S) {
            if levels.is_empty() {
                return Err(MenuError::NoLevels(s));
            }
            for l in levels {
                let f = &l.pot_fractions;
                if f.len() > MAX_SIZES || f.is_empty() && !l.all_in {
                    return Err(MenuError::SizeCount(s));
                }
                if f.iter().any(|x| !x.is_finite() || *x <= 0.0)
                    || f.windows(2).any(|w| w[0] >= w[1])
                {
                    return Err(MenuError::BadFraction(s));
                }
            }
        }
        Ok(BetMenu { streets })
    }

    pub fn level(&self, street: Street, raises: u8) -> &Level {
        let l = &self.streets[street as usize];
        &l[(raises as usize).min(l.len() - 1)]
    }

    /// Actions of the player to act, all legal. Empty when the hand is over.
    pub fn actions(&self, n: &Node) -> ActionList {
        let mut out = ActionList {
            items: [Action::Fold; MAX_SIZES + 3],
            len: 0,
        };
        let s = &n.state;
        let (Some(legal), Some(me)) = (s.legal_actions(), s.to_act()) else {
            return out;
        };
        if legal.can_check() {
            out.push(Action::Check);
        } else {
            out.push(Action::Fold);
            out.push(Action::Call);
        }
        let Some((min, max)) = legal.raise_to else {
            return out;
        };
        let reach = (0..s.players())
            .filter(|&q| q != me && !s.has_folded(q))
            .map(|q| s.street_bet(q) + s.stack(q))
            .max()
            .unwrap_or(max);
        let top = reach.clamp(min, max);
        let level = self.level(s.street(), n.raises);
        let unit = pot_after_call(s, legal.to_call);
        let mut last = 0;
        for f in &level.pot_fractions {
            // The float-to-integer cast saturates, so huge fractions are safe.
            let to = s
                .current_bet()
                .saturating_add((f * unit).round() as Chips)
                .clamp(min, top);
            if to > last {
                out.push(Action::RaiseTo(to));
                last = to;
            }
        }
        if level.all_in && top > last {
            out.push(Action::RaiseTo(top));
        }
        out
    }

    /// Expresses a real raise to `to` through the menu. A raise below the
    /// smallest (above the largest) menu raise becomes that raise, never a call.
    /// `None` if the menu offers no raise here.
    pub fn translate(&self, n: &Node, to: Chips) -> Option<Translation> {
        let list = self.actions(n);
        let raises = || {
            list.iter().filter_map(|a| match a {
                Action::RaiseTo(x) => Some(*x),
                _ => None,
            })
        };
        let low = raises().rfind(|&x| x <= to).or(raises().next())?;
        let high = raises().find(|&x| x >= to).unwrap_or(low);
        if low >= high {
            return Some(Translation {
                low,
                high: low,
                p_low: 1.0,
            });
        }
        let s = &n.state;
        let unit = pot_after_call(s, s.legal_actions()?.to_call);
        let f = |x: Chips| (x - s.current_bet()) as f64 / unit;
        Some(Translation {
            low,
            high,
            p_low: pseudo_harmonic(f(low), f(high), f(to)),
        })
    }

    /// Proposed menu for one-on-one play at 100 big blinds.
    pub fn heads_up() -> BetMenu {
        let shove = Level::new(&[], true);
        BetMenu::new([
            vec![
                Level::new(&[0.5, 0.75, 1.0], false),
                Level::new(&[0.5, 0.75, 1.0, 1.5], true),
                Level::new(&[0.5, 1.0], true),
                shove.clone(),
            ],
            vec![
                Level::new(&[0.33, 0.5, 0.75, 1.0, 1.5], true),
                Level::new(&[0.5, 1.0], true),
                Level::new(&[1.0], true),
                shove.clone(),
            ],
            vec![
                Level::new(&[0.33, 0.66, 1.0, 1.5], true),
                Level::new(&[0.5, 1.0], true),
                Level::new(&[1.0], true),
                shove.clone(),
            ],
            vec![
                Level::new(&[0.33, 0.66, 1.0, 2.0], true),
                Level::new(&[0.5, 1.0], true),
                Level::new(&[1.0], true),
                shove,
            ],
        ])
        .expect("built-in menu")
    }

    /// Proposed menu for six players at 100 big blinds: many preflop sizes, few
    /// later, like the Pluribus blueprint.
    pub fn six_max() -> BetMenu {
        let shove = Level::new(&[], true);
        BetMenu::new([
            vec![
                Level::new(&[0.4, 0.5, 0.6, 0.8, 1.0, 1.5], false),
                Level::new(&[0.6, 0.8, 1.0, 1.4], true),
                Level::new(&[0.6, 1.0], true),
                shove.clone(),
            ],
            vec![
                Level::new(&[0.33, 0.75, 1.25], true),
                Level::new(&[0.75], true),
                shove.clone(),
            ],
            vec![
                Level::new(&[0.5, 1.0], true),
                Level::new(&[1.0], true),
                shove.clone(),
            ],
            vec![
                Level::new(&[0.5, 1.0], true),
                Level::new(&[1.0], true),
                shove,
            ],
        ])
        .expect("built-in menu")
    }
}
