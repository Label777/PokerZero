//! Translation between the real hand and the abstract tree.
//!
//! Opponent bets off the tree are mapped with the pseudo-harmonic mapping of
//! Ganzfried and Sandholm, "Action Translation in Extensive-Form Games with
//! Large Action Spaces: Axioms, Paradoxes, and the Pseudo-Harmonic Mapping",
//! IJCAI 2013. For a bet `x` (fraction of the pot) between neighbouring sizes
//! `A < x < B` the lower size is chosen with probability
//! `f(x) = ((B - x)(1 + A)) / ((B - A)(1 + x))`.

use crate::abstraction::{pot_fraction, raise_to_of, size_amount, AbsNode, BetConfig};
use pz_engine::{Action, Chips, Phase, Rng, State, Street};

/// Pseudo-harmonic mapping: probability of mapping `x` to the lower size `a`,
/// for `a <= x <= b`, `a < b`.
#[inline]
pub fn phm_lower(a: f64, b: f64, x: f64) -> f64 {
    ((b - x) * (1.0 + a)) / ((b - a) * (1.0 + x))
}

/// Uniform number in `[0, 1)` with 53 random bits.
#[inline]
pub fn unit(rng: &mut Rng) -> f64 {
    (rng.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// Up to two abstract actions with their probabilities (summing to 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dist {
    pub first: (Action, f64),
    pub second: Option<(Action, f64)>,
}

impl Dist {
    fn one(a: Action) -> Dist {
        Dist {
            first: (a, 1.0),
            second: None,
        }
    }

    pub fn sample(&self, rng: &mut Rng) -> Action {
        match self.second {
            None => self.first.0,
            Some((b, _)) => {
                if unit(rng) < self.first.1 {
                    self.first.0
                } else {
                    b
                }
            }
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = (Action, f64)> {
        std::iter::once(self.first).chain(self.second)
    }
}

/// Passive answer in `state`: `fold` says whether the player wanted to give
/// up. Fold is turned into check when there is nothing to call, check into
/// call when facing a bet.
pub fn passive(state: &State, fold: bool) -> Action {
    let legal = state.legal_actions().expect("hand is over");
    if legal.can_check() {
        Action::Check
    } else if fold {
        Action::Fold
    } else {
        Action::Call
    }
}

/// A size of the abstract node as it looks in the real hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    /// Raise-to amount that the size gives in the real state, by the same
    /// rounding and clamping as in the tree ([`size_amount`]).
    pub real_to: Chips,
    /// Action of the abstract node for this size: the amount the size gives
    /// in the abstract state, or all-in.
    pub action: Action,
}

/// Raise-to amount of an abstract raise or all-in, for ordering.
fn abs_amount(abs: &AbsNode, a: Action) -> Chips {
    raise_to_of(&abs.state, a).expect("abstract raise")
}

/// The sizes of the abstract node (its list for the current depth) evaluated
/// in the real hand, plus the real all-in, which stands for the abstract
/// all-in. Sorted by the real amount, then by the abstract amount; the last
/// entry is the real all-in. A size that reaches the real all-in is left out
/// (in the real hand it is the all-in). `None` when either state allows no
/// raise.
///
/// The abstract actions are non-decreasing along the list, because every size
/// list is sorted and both rounding and clamping are monotone (checked by the
/// test `anchors_are_monotone`).
pub fn anchors(real: &State, abs: &AbsNode, cfg: &BetConfig) -> Option<Vec<Anchor>> {
    let real_legal = real.legal_actions()?;
    let (_, real_max) = real_legal.raise_to?;
    let abs_legal = abs.state.legal_actions()?;
    abs_legal.raise_to?;
    let mut out: Vec<Anchor> = cfg
        .sizes(&abs.state, abs.raises_this_street as usize)
        .iter()
        .filter_map(|&size| {
            let real_to = size_amount(size, real, &real_legal, cfg.big_blind)?;
            let action = match size_amount(size, &abs.state, &abs_legal, cfg.big_blind) {
                Some(t) => Action::RaiseTo(t),
                None => Action::AllIn,
            };
            Some(Anchor { real_to, action })
        })
        .collect();
    out.push(Anchor {
        real_to: real_max,
        action: Action::AllIn,
    });
    out.sort_by_key(|a| (a.real_to, abs_amount(abs, a.action)));
    out.dedup();
    Some(out)
}

/// Distribution over the abstract actions of `abs` for the real action
/// `action` taken in `real`. `action` must be legal in `real`; the actor of
/// both states should be the same.
///
/// A raise is compared with the [`anchors`]: the amounts that the sizes of the
/// abstract node give in the real hand.
/// - The real all-in maps to the abstract all-in.
/// - A raise equal to the amount of a size maps to that size's abstract action
///   with probability 1. When several sizes give this amount in the real hand
///   (clamped to the real minimum raise) and different actions in the abstract
///   node, the action whose pot fraction in the abstract node is nearest to
///   the real bet is taken (the smaller one on a tie).
/// - Below the smallest amount: the smallest size.
/// - Between two neighbouring amounts with different actions: the
///   pseudo-harmonic mapping with `A` and `B` the pot fractions of the two
///   amounts in the real hand (`x` is the real bet's pot fraction there).
///   Between two amounts with the same action: that action.
pub fn translate_dist(real: &State, action: Action, abs: &AbsNode, cfg: &BetConfig) -> Dist {
    let Some(to) = raise_to_of(real, action) else {
        return Dist::one(passive(&abs.state, action == Action::Fold));
    };
    let Some(anchors) = anchors(real, abs, cfg) else {
        // No raise in the abstract node (or, for an illegal real raise, in the
        // real hand): the raise is answered as a call.
        return Dist::one(passive(&abs.state, false));
    };
    let p = real.to_act().expect("hand is over");
    if to == real.street_bet(p) + real.stack(p) {
        return Dist::one(Action::AllIn);
    }
    let x = pot_fraction(real, to);
    let abs_x = |a: &&Anchor| (pot_fraction(&abs.state, abs_amount(abs, a.action)) - x).abs();
    if let Some(a) = anchors
        .iter()
        .filter(|a| a.real_to == to)
        .min_by(|a, b| abs_x(a).total_cmp(&abs_x(b)))
    {
        return Dist::one(a.action);
    }
    let i = anchors
        .iter()
        .position(|a| a.real_to > to)
        .expect("the real all-in is above every legal raise");
    if i == 0 {
        return Dist::one(anchors[0].action);
    }
    let (lo, hi) = (anchors[i - 1], anchors[i]);
    if lo.action == hi.action {
        return Dist::one(lo.action);
    }
    let f = phm_lower(
        pot_fraction(real, lo.real_to),
        pot_fraction(real, hi.real_to),
        x,
    );
    Dist {
        first: (lo.action, f),
        second: Some((hi.action, 1.0 - f)),
    }
}

/// Randomised translation of a real action into an action of `abs`.
pub fn translate(
    real: &State,
    action: Action,
    abs: &AbsNode,
    cfg: &BetConfig,
    rng: &mut Rng,
) -> Action {
    translate_dist(real, action, abs, cfg).sample(rng)
}

/// Real action for an abstract action of the bot: the same fraction of the
/// real pot, clamped into the legal range. Always legal in `real`.
pub fn to_real(abs_action: Action, abs: &AbsNode, real: &State) -> Action {
    let legal = real.legal_actions().expect("real hand is over");
    let Some(abs_to) = raise_to_of(&abs.state, abs_action) else {
        return passive(real, abs_action == Action::Fold);
    };
    let Some((min, max)) = legal.raise_to else {
        return passive(real, false);
    };
    if abs_action == Action::AllIn {
        return Action::AllIn;
    }
    let abs_legal = abs.state.legal_actions().expect("abstract hand is over");
    let num = (abs_to - abs.state.current_bet()) as u64;
    let den = abs.state.pot_total() as u64 + abs_legal.to_call as u64;
    let base = real.pot_total() as u64 + legal.to_call as u64;
    let to = real.current_bet() as u64 + crate::abstraction::round_div(num * base, den);
    let to = to.clamp(min as u64, max as u64) as Chips;
    if to == max {
        Action::AllIn
    } else {
        Action::RaiseTo(to)
    }
}

/// Players who are in the hand with no chips behind.
pub fn all_in_mask(s: &State) -> u16 {
    (0..s.players())
        .filter(|&p| !s.has_folded(p) && s.stack(p) == 0)
        .fold(0, |m, p| m | (1 << p))
}

/// What differs between the real hand and the abstract tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divergence {
    pub real_street: Street,
    pub abs_street: Street,
    pub real_phase: Phase,
    pub abs_phase: Phase,
    /// Players in the real hand at the divergence.
    pub real_in_hand: u32,
    /// Some player was all-in in one of the two states but not in the other,
    /// at the divergence or at any earlier point of the hand.
    pub after_asymmetric_all_in: bool,
    /// Somebody was all-in in either state.
    pub after_any_all_in: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncError {
    /// The engine refused the action in the real hand.
    Real(Action),
    /// The engine refused the translated action in the abstract tree.
    Abstract(Action),
}

/// Keeps the real hand and the abstract node side by side.
#[derive(Clone, Debug)]
pub struct Sync {
    pub real: State,
    pub abs: AbsNode,
    pub divergence: Option<Divergence>,
    asym_all_in: bool,
    any_all_in: bool,
}

impl Sync {
    pub fn new(start: State) -> Sync {
        let mut s = Sync {
            real: start,
            abs: AbsNode::new(start),
            divergence: None,
            asym_all_in: false,
            any_all_in: false,
        };
        s.check();
        s
    }

    pub fn diverged(&self) -> bool {
        self.divergence.is_some()
    }

    /// An action of another player in the real hand. Returns the translated
    /// abstract action, or `None` after the divergence.
    pub fn observe(
        &mut self,
        action: Action,
        cfg: &BetConfig,
        rng: &mut Rng,
    ) -> Result<Option<Action>, SyncError> {
        let translated =
            (!self.diverged()).then(|| translate(&self.real, action, &self.abs, cfg, rng));
        self.real
            .apply(action)
            .map_err(|_| SyncError::Real(action))?;
        if let Some(a) = translated {
            self.abs.apply(a).map_err(|_| SyncError::Abstract(a))?;
            self.check();
        }
        Ok(translated)
    }

    /// The bot plays `abs_action` from `self.abs.actions()`. Returns the
    /// action taken in the real hand.
    pub fn act(&mut self, abs_action: Action) -> Result<Action, SyncError> {
        assert!(!self.diverged(), "after the divergence use act_passive");
        let real_action = to_real(abs_action, &self.abs, &self.real);
        self.abs
            .apply(abs_action)
            .map_err(|_| SyncError::Abstract(abs_action))?;
        self.real
            .apply(real_action)
            .map_err(|_| SyncError::Real(real_action))?;
        self.check();
        Ok(real_action)
    }

    /// Check or call in the real hand; used after the divergence.
    pub fn act_passive(&mut self) -> Result<Action, SyncError> {
        let a = passive(&self.real, false);
        self.real.apply(a).map_err(|_| SyncError::Real(a))?;
        Ok(a)
    }

    fn check(&mut self) {
        if self.diverged() {
            return;
        }
        let (ra, aa) = (all_in_mask(&self.real), all_in_mask(&self.abs.state));
        self.asym_all_in |= ra != aa;
        self.any_all_in |= ra != 0 || aa != 0;
        let (r, a) = (&self.real, &self.abs.state);
        if r.to_act() != a.to_act() || r.street() != a.street() || r.phase() != a.phase() {
            self.divergence = Some(Divergence {
                real_street: r.street(),
                abs_street: a.street(),
                real_phase: r.phase(),
                abs_phase: a.phase(),
                real_in_hand: r.in_hand_mask().count_ones(),
                after_asymmetric_all_in: self.asym_all_in,
                after_any_all_in: self.any_all_in,
            });
        }
    }
}
