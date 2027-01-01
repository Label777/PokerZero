//! Bet abstraction: a small set of bet sizes per street and raise depth.
//!
//! A node of the abstract tree is an engine [`State`] plus the number of raises
//! on the current street. Every action that [`AbsNode::actions`] returns is an
//! engine [`Action`] that the engine accepts in that state.

use pz_engine::{Action, Chips, IllegalAction, LegalActions, State, Street};

/// One bet size. Fractions are exact rationals, so rounding is the same on
/// every machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// `raise_to = current_bet + num/den * (pot_total + to_call)`: a fraction of
    /// the pot after calling. `1/1` is a pot-sized raise; for a first bet after
    /// the flop it is the fraction of the pot.
    PotFrac { num: u32, den: u32 },
    /// `raise_to = num/den * big_blind`, for pre-flop opens.
    BbTo { num: u32, den: u32 },
}

impl Size {
    pub const fn pot(num: u32, den: u32) -> Size {
        Size::PotFrac { num, den }
    }

    pub const fn bb(num: u32, den: u32) -> Size {
        Size::BbTo { num, den }
    }

    /// Raise-to amount before clamping to the legal range. Rounds half up.
    pub fn raise_to(self, state: &State, legal: &LegalActions, big_blind: Chips) -> u64 {
        match self {
            Size::PotFrac { num, den } => {
                let base = state.pot_total() as u64 + legal.to_call as u64;
                state.current_bet() as u64 + round_div(num as u64 * base, den as u64)
            }
            Size::BbTo { num, den } => round_div(num as u64 * big_blind as u64, den as u64),
        }
    }
}

/// `a / b` rounded half up.
#[inline]
pub fn round_div(a: u64, b: u64) -> u64 {
    (2 * a + b) / (2 * b)
}

/// Sizes of one street for one kind of pot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreetSizes {
    /// `by_depth[d]`: sizes when `d` raises were already made on this street.
    /// Depth 0 is the first bet after the flop, or the open pre-flop (the big
    /// blind is not a raise). At depth `by_depth.len()` and beyond only all-in
    /// is left of the aggressive actions; so the length is the raise limit.
    pub by_depth: Vec<Vec<Size>>,
}

impl StreetSizes {
    pub fn new(by_depth: Vec<Vec<Size>>) -> StreetSizes {
        StreetSizes { by_depth }
    }

    pub fn raise_limit(&self) -> usize {
        self.by_depth.len()
    }
}

/// Bet sizes for every street, separately for pots with three or more players
/// still in the hand and for heads-up pots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BetConfig {
    pub name: &'static str,
    pub big_blind: Chips,
    /// Index: 0 pre-flop, 1 flop, 2 turn, 3 river.
    pub multi: [StreetSizes; 4],
    pub heads_up: [StreetSizes; 4],
    /// Replaces the depth-0 pre-flop sizes when the small blind opens and
    /// nobody has entered the pot yet (folded to the small blind).
    pub sb_open: Option<Vec<Size>>,
}

pub fn street_index(s: Street) -> usize {
    match s {
        Street::Preflop => 0,
        Street::Flop => 1,
        Street::Turn => 2,
        Street::River => 3,
    }
}

impl BetConfig {
    /// Heads-up, 100 bb (10 000 chips, blinds 50/100). Chosen so that the
    /// memory of condition 6 stays below 10^10 bytes (see README).
    pub fn heads_up_100bb() -> BetConfig {
        let bb = Size::bb;
        let p = Size::pot;
        let lists = [
            StreetSizes::new(vec![
                // Raise of a small-blind limp by the big blind.
                vec![bb(5, 2), bb(3, 1), bb(4, 1), bb(5, 1), bb(6, 1)],
                // 3-bet.
                vec![
                    p(1, 2),
                    p(2, 3),
                    p(3, 4),
                    p(1, 1),
                    p(5, 4),
                    p(3, 2),
                    p(2, 1),
                ],
                // 4-bet.
                vec![p(1, 2), p(3, 4), p(1, 1), p(3, 2)],
                // 5-bet.
                vec![p(1, 2), p(1, 1)],
            ]),
            StreetSizes::new(vec![
                vec![
                    p(1, 4),
                    p(1, 3),
                    p(1, 2),
                    p(2, 3),
                    p(3, 4),
                    p(1, 1),
                    p(3, 2),
                    p(2, 1),
                ],
                vec![p(1, 2), p(3, 4), p(1, 1), p(2, 1)],
                vec![p(1, 2), p(1, 1), p(2, 1)],
                vec![p(1, 1)],
            ]),
            StreetSizes::new(vec![
                vec![
                    p(1, 4),
                    p(1, 3),
                    p(1, 2),
                    p(2, 3),
                    p(3, 4),
                    p(1, 1),
                    p(3, 2),
                    p(2, 1),
                ],
                vec![p(1, 2), p(3, 4), p(1, 1), p(2, 1)],
                vec![p(1, 2), p(1, 1)],
            ]),
            StreetSizes::new(vec![
                vec![
                    p(1, 4),
                    p(1, 3),
                    p(1, 2),
                    p(2, 3),
                    p(3, 4),
                    p(1, 1),
                    p(3, 2),
                    p(2, 1),
                    p(3, 1),
                ],
                vec![p(1, 2), p(3, 4), p(1, 1), p(2, 1)],
                vec![p(1, 1)],
            ]),
        ];
        BetConfig {
            name: "heads_up_100bb",
            big_blind: 100,
            // Never used heads-up; kept equal to the heads-up lists.
            multi: lists.clone(),
            heads_up: lists,
            // Small blind opens (heads-up it acts first pre-flop).
            sb_open: Some(vec![
                bb(2, 1),
                bb(9, 4),
                bb(5, 2),
                bb(3, 1),
                bb(7, 2),
                bb(4, 1),
                bb(5, 1),
            ]),
        }
    }

    /// Six players, 100 bb (10 000 chips, blinds 50/100). Pots with three or
    /// more players after the flop have only check, call, fold and all-in:
    /// every bet size there multiplies the many multiway lines from the
    /// pre-flop (see README for the measured cost).
    pub fn six_max_100bb() -> BetConfig {
        let bb = Size::bb;
        let p = Size::pot;
        BetConfig {
            name: "six_max_100bb",
            big_blind: 100,
            multi: [
                // Pre-flop with 3+ players in the hand: open, 3-bet, then all-in.
                StreetSizes::new(vec![vec![bb(2, 1), bb(3, 1)], vec![p(3, 4), p(5, 4)]]),
                StreetSizes::new(vec![]),
                StreetSizes::new(vec![]),
                StreetSizes::new(vec![]),
            ],
            heads_up: [
                // Pre-flop with 2 players in the hand.
                StreetSizes::new(vec![
                    vec![bb(2, 1), bb(3, 1)],
                    vec![p(3, 4), p(5, 4)],
                    vec![p(1, 2), p(1, 1)],
                    vec![p(1, 2)],
                ]),
                StreetSizes::new(vec![
                    vec![p(1, 3), p(3, 4)],
                    vec![p(1, 2), p(1, 1)],
                    vec![p(1, 1)],
                ]),
                StreetSizes::new(vec![vec![p(1, 2), p(1, 1)], vec![p(1, 1)]]),
                StreetSizes::new(vec![vec![p(1, 2), p(1, 1), p(2, 1)], vec![p(1, 1)]]),
            ],
            // Folded to the small blind.
            sb_open: Some(vec![bb(2, 1), bb(3, 1), bb(4, 1)]),
        }
    }

    pub fn sizes(&self, state: &State, depth: usize) -> &[Size] {
        let st = street_index(state.street());
        let in_hand = state.in_hand_mask().count_ones();
        let lists = if in_hand >= 3 {
            &self.multi[st]
        } else {
            &self.heads_up[st]
        };
        if st == 0 && depth == 0 {
            if let Some(sb) = &self.sb_open {
                if self.folded_to_sb(state) {
                    return sb;
                }
            }
        }
        match lists.by_depth.get(depth) {
            Some(v) => v,
            None => &[],
        }
    }

    /// True when the small blind is to act pre-flop, nobody has raised and
    /// every player before the small blind has folded.
    fn folded_to_sb(&self, state: &State) -> bool {
        let n = state.players();
        let Some(p) = state.to_act() else {
            return false;
        };
        let sb = if n == 2 { 1 } else { 0 };
        if p != sb || state.street() != Street::Preflop || state.current_bet() != self.big_blind {
            return false;
        }
        // Heads-up the small blind acts first. With more players everyone
        // except the blinds acts before the small blind and must have folded.
        (2..n).all(|q| state.has_folded(q))
    }
}

/// Node of the abstract betting tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbsNode {
    pub state: State,
    /// Raises (bets count as raises) made on the current street. The big
    /// blind is not one.
    pub raises_this_street: u8,
    street: Street,
}

impl AbsNode {
    pub fn new(state: State) -> AbsNode {
        AbsNode {
            state,
            raises_this_street: 0,
            street: state.street(),
        }
    }

    pub fn is_terminal(&self) -> bool {
        self.state.is_terminal()
    }

    /// Applies an engine action; counts it as a raise if it increases the
    /// current bet on the same street.
    pub fn apply(&mut self, action: Action) -> Result<(), IllegalAction> {
        let before = self.state.current_bet();
        self.state.apply(action)?;
        if self.state.street() != self.street {
            self.street = self.state.street();
            self.raises_this_street = 0;
        } else if self.state.current_bet() > before {
            self.raises_this_street = self.raises_this_street.saturating_add(1);
        }
        Ok(())
    }

    /// Actions of the abstract tree in this node, in a fixed order: fold,
    /// check or call, sized raises by increasing amount, all-in. Empty when the
    /// hand is over.
    pub fn actions(&self, cfg: &BetConfig) -> Vec<Action> {
        let mut out = Vec::with_capacity(8);
        let Some(legal) = self.state.legal_actions() else {
            return out;
        };
        if legal.can_fold() {
            out.push(Action::Fold);
            out.push(Action::Call);
        } else {
            out.push(Action::Check);
        }
        if legal.raise_to.is_some() {
            let mut amounts: Vec<Chips> = cfg
                .sizes(&self.state, self.raises_this_street as usize)
                .iter()
                .filter_map(|&size| size_amount(size, &self.state, &legal, cfg.big_blind))
                .collect();
            amounts.sort_unstable();
            amounts.dedup();
            out.extend(amounts.into_iter().map(Action::RaiseTo));
            out.push(Action::AllIn);
        }
        out
    }

    /// Chips the actor puts in with the action (0 for fold and check).
    pub fn chips_of(&self, action: Action) -> Option<Chips> {
        chips_of(&self.state, action)
    }
}

/// Raise-to amount of `size` in `state` by the rules of the set: rounded half
/// up, raised to the minimum raise. `None` when it reaches the maximum (the
/// size is the all-in there) or when no raise is allowed. The tree
/// ([`AbsNode::actions`]) and the translation of opponent bets
/// ([`crate::translate::anchors`]) both use it, so a size gives an amount by
/// the same rules in the abstract node and in the real hand.
pub fn size_amount(
    size: Size,
    state: &State,
    legal: &LegalActions,
    big_blind: Chips,
) -> Option<Chips> {
    let (min, max) = legal.raise_to?;
    let to = size.raise_to(state, legal, big_blind).max(min as u64);
    (to < max as u64).then_some(to as Chips)
}

/// Chips the player to act puts in with the action, `None` if the hand is
/// over.
pub fn chips_of(state: &State, action: Action) -> Option<Chips> {
    let p = state.to_act()?;
    let legal = state.legal_actions()?;
    Some(match action {
        Action::Fold | Action::Check => 0,
        Action::Call => legal.to_call,
        Action::RaiseTo(to) => to - state.street_bet(p),
        Action::AllIn => state.stack(p),
    })
}

/// Raise-to amount of a raise or all-in in this state, `None` for passive
/// actions or an all-in that is only a call.
pub fn raise_to_of(state: &State, action: Action) -> Option<Chips> {
    let p = state.to_act()?;
    let legal = state.legal_actions()?;
    match action {
        Action::RaiseTo(to) => Some(to),
        Action::AllIn if state.stack(p) > legal.to_call => {
            Some(state.street_bet(p) + state.stack(p))
        }
        _ => None,
    }
}

/// Size of a raise to `to` as a fraction of the pot after calling:
/// `(to - current_bet) / (pot_total + to_call)`.
pub fn pot_fraction(state: &State, to: Chips) -> f64 {
    let legal = state.legal_actions().expect("hand is over");
    let base = state.pot_total() as f64 + legal.to_call as f64;
    (to as f64 - state.current_bet() as f64) / base
}
