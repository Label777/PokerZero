//! No-Limit Hold'em betting state for 2-9 players.
//!
//! [`State`] holds only public betting information. It is `Copy`, has no heap
//! data, and does not know any cards: those live in [`Deal`]. A search can
//! therefore sample one deal and walk the betting tree by copying states.
//!
//! # Seats
//! Seats are numbered in post-flop acting order and the **button is always the
//! last seat**. With three or more players seat 0 is the small blind and seat 1
//! the big blind. Heads-up the button posts the small blind, so seat 0 is the
//! big blind and seat 1 the small blind; seat 1 acts first pre-flop and last on
//! later streets. This is the same numbering as in PHH files.
//!
//! # Rule variants
//! * **Full raise.** A raise must increase the bet by at least the last full
//!   bet or raise of the street (initially the big blind). Going all-in for less
//!   is always allowed. The minimum increment is not changed by a short all-in,
//!   so after bet 100, all-in 150 the minimum raise is to 250.
//! * **Short all-ins, cumulative (TDA) variant.** A player who has already acted
//!   may raise again only if the bet has grown, since that player's last action,
//!   by at least the last full raise. Several short all-ins therefore reopen the
//!   betting together when their sum reaches a full raise; one alone does not.
//!   An all-in bet below the big blind counts as short in the same way.
//! * **Short big blind.** The price to call stays the full big blind. Chips
//!   nobody matches come back when the hand ends.
//! * **Fold** is legal only when facing a bet.
//! * **Raise** is legal only if some opponent still in the hand can bet more than
//!   the current bet, that is `street_bet + stack > current_bet` for an opponent
//!   who has not folded and is not all-in. Otherwise nobody could match any part
//!   of the raise and it would be the same as a call. The upper end of the range
//!   is still the player's whole stack; what nobody matches is returned.
//! * **Odd chips** of each pot go one at a time to its winners in seat order,
//!   that is starting from the first winner left of the button.
//! * **Antes** are posted before blinds and do not count towards the bet to call.
//!   See [`AnteMode`].

use crate::card::{Card, CardSet};
use crate::eval::{evaluate, HandRank};
use crate::rng::Rng;
use std::fmt;

pub const MAX_PLAYERS: usize = 9;

/// Integer number of the smallest chip units.
pub type Chips = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Street {
    Preflop,
    Flop,
    Turn,
    River,
}

impl Street {
    /// Number of board cards visible on this street.
    pub const fn board_len(self) -> usize {
        match self {
            Street::Preflop => 0,
            Street::Flop => 3,
            Street::Turn => 4,
            Street::River => 5,
        }
    }

    const fn next(self) -> Option<Street> {
        match self {
            Street::Preflop => Some(Street::Flop),
            Street::Flop => Some(Street::Turn),
            Street::Turn => Some(Street::River),
            Street::River => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Somebody has to act.
    Betting,
    /// Everyone but one player folded.
    Folded,
    /// Betting is over with two or more players left; a full board is needed.
    Showdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Fold,
    Check,
    /// Match the current bet, or go all-in for less.
    Call,
    /// Bet or raise so that the player's total bet on this street is the given
    /// amount.
    RaiseTo(Chips),
    /// Put the whole stack in. Becomes a call or a raise, whichever it is, and
    /// is illegal if it would be a raise the player may not make.
    AllIn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegalActions {
    /// Chips needed to continue: 0 means check, otherwise call (already limited
    /// by the stack). Folding is legal exactly when this is not 0.
    pub to_call: Chips,
    /// Inclusive range of legal raise-to amounts, or `None` if raising is not
    /// allowed. If both ends are equal the only raise is all-in, possibly short.
    pub raise_to: Option<(Chips, Chips)>,
}

impl LegalActions {
    pub fn can_fold(&self) -> bool {
        self.to_call > 0
    }

    pub fn can_check(&self) -> bool {
        self.to_call == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IllegalAction {
    HandIsOver,
    NothingToFoldTo,
    CannotCheckFacingBet,
    NothingToCall,
    /// Betting was not reopened, or no opponent can bet more than the current
    /// bet.
    RaiseNotAllowed,
    RaiseTooSmall {
        min: Chips,
    },
    RaiseTooLarge {
        max: Chips,
    },
}

impl fmt::Display for IllegalAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IllegalAction::HandIsOver => write!(f, "the hand is over"),
            IllegalAction::NothingToFoldTo => write!(f, "fold without a bet to face"),
            IllegalAction::CannotCheckFacingBet => write!(f, "check facing a bet"),
            IllegalAction::NothingToCall => write!(f, "call without a bet to face"),
            IllegalAction::RaiseNotAllowed => write!(f, "raising is not allowed"),
            IllegalAction::RaiseTooSmall { min } => write!(f, "raise below the minimum {min}"),
            IllegalAction::RaiseTooLarge { max } => write!(f, "raise above the maximum {max}"),
        }
    }
}

impl std::error::Error for IllegalAction {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnteMode {
    /// Every player's ante is matched against the others' like a bet: a short
    /// ante wins only the same amount from each opponent, and any unmatched
    /// excess is returned. Use when everyone antes the same amount.
    Matched,
    /// All antes go into the main pot whatever their sizes. Use for a big blind
    /// ante or button ante.
    Dead,
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    players: usize,
    stacks: [Chips; MAX_PLAYERS],
    small_blind: Chips,
    big_blind: Chips,
    antes: [Chips; MAX_PLAYERS],
    ante_mode: AnteMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// Must be 2 to 9.
    PlayerCount,
    EmptyStack,
    /// The big blind must be positive and not below the small blind.
    Blinds,
    AnteCount,
    /// The sum of the stacks must fit in `i32`.
    TooManyChips,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ConfigError::PlayerCount => "number of players must be 2 to 9",
            ConfigError::EmptyStack => "every player needs a positive stack",
            ConfigError::Blinds => "need 0 < big blind and small blind <= big blind",
            ConfigError::AnteCount => "one ante per player is required",
            ConfigError::TooManyChips => "too many chips in play",
        })
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    pub fn new(
        stacks: &[Chips],
        small_blind: Chips,
        big_blind: Chips,
    ) -> Result<Config, ConfigError> {
        let n = stacks.len();
        if !(2..=MAX_PLAYERS).contains(&n) {
            return Err(ConfigError::PlayerCount);
        }
        if stacks.contains(&0) {
            return Err(ConfigError::EmptyStack);
        }
        if big_blind == 0 || small_blind > big_blind || big_blind > i32::MAX as u32 {
            return Err(ConfigError::Blinds);
        }
        if stacks.iter().map(|&s| s as u64).sum::<u64>() > i32::MAX as u64 {
            return Err(ConfigError::TooManyChips);
        }
        let mut c = Config {
            players: n,
            stacks: [0; MAX_PLAYERS],
            small_blind,
            big_blind,
            antes: [0; MAX_PLAYERS],
            ante_mode: AnteMode::Matched,
        };
        c.stacks[..n].copy_from_slice(stacks);
        Ok(c)
    }

    /// Adds antes, one per seat.
    pub fn with_antes(mut self, antes: &[Chips], mode: AnteMode) -> Result<Config, ConfigError> {
        if antes.len() != self.players {
            return Err(ConfigError::AnteCount);
        }
        self.antes[..self.players].copy_from_slice(antes);
        self.ante_mode = mode;
        Ok(self)
    }
}

/// A pot and the players (bit per seat) who can win it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Pot {
    pub amount: Chips,
    pub eligible: u16,
}

/// Main pot first, then side pots.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pots {
    // One level per player plus one for dead antes.
    pots: [Pot; MAX_PLAYERS + 1],
    len: usize,
}

impl Pots {
    pub fn as_slice(&self) -> &[Pot] {
        &self.pots[..self.len]
    }

    fn push(&mut self, amount: Chips, eligible: u16) {
        self.pots[self.len] = Pot { amount, eligible };
        self.len += 1;
    }
}

/// Betting state. See the module documentation for the rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    start: [Chips; MAX_PLAYERS],
    stack: [Chips; MAX_PLAYERS],
    /// Bet on the current street (without antes).
    bet: [Chips; MAX_PLAYERS],
    /// Total put in during the hand, except dead antes.
    committed: [Chips; MAX_PLAYERS],
    /// Value of `current_bet` when the player last acted on this street.
    seen_bet: [Chips; MAX_PLAYERS],
    dead: Chips,
    big_blind: Chips,
    current_bet: Chips,
    last_raise: Chips,
    /// Players who have not folded.
    in_hand: u16,
    /// Players who have not folded and still have chips behind.
    active: u16,
    /// Players who still have to act on this street.
    pending: u16,
    /// Players who have acted on this street.
    acted: u16,
    n: u8,
    actor: u8,
    street: Street,
    phase: Phase,
}

/// Iterates over set bits, lowest first.
#[inline]
fn seats(mut mask: u16) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (mask != 0).then(|| {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            i
        })
    })
}

impl State {
    /// Posts antes and blinds. The result may already be terminal if the forced
    /// bets put everybody all-in.
    pub fn new(cfg: &Config) -> State {
        let n = cfg.players;
        let all = (1u16 << n) - 1;
        let mut s = State {
            start: cfg.stacks,
            stack: cfg.stacks,
            bet: [0; MAX_PLAYERS],
            committed: [0; MAX_PLAYERS],
            seen_bet: [0; MAX_PLAYERS],
            dead: 0,
            big_blind: cfg.big_blind,
            current_bet: cfg.big_blind,
            last_raise: cfg.big_blind,
            in_hand: all,
            active: all,
            pending: 0,
            acted: 0,
            n: n as u8,
            actor: 0,
            street: Street::Preflop,
            phase: Phase::Betting,
        };
        for p in 0..n {
            let a = cfg.antes[p].min(s.stack[p]);
            s.stack[p] -= a;
            match cfg.ante_mode {
                AnteMode::Matched => s.committed[p] += a,
                AnteMode::Dead => s.dead += a,
            }
        }
        let (sb, bb) = if n == 2 { (1, 0) } else { (0, 1) };
        s.put_in(sb, cfg.small_blind.min(s.stack[sb]));
        s.put_in(bb, cfg.big_blind.min(s.stack[bb]));
        for p in 0..n {
            if s.stack[p] == 0 {
                s.active &= !(1 << p);
            }
        }
        s.pending = s.active;
        s.actor = bb as u8;
        s.advance();
        s
    }

    #[inline]
    fn put_in(&mut self, p: usize, amount: Chips) {
        self.stack[p] -= amount;
        self.bet[p] += amount;
        self.committed[p] += amount;
    }

    #[inline]
    pub fn players(&self) -> usize {
        self.n as usize
    }

    #[inline]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    #[inline]
    pub fn is_terminal(&self) -> bool {
        self.phase != Phase::Betting
    }

    /// Street of the current or, once the hand is over, of the last betting.
    #[inline]
    pub fn street(&self) -> Street {
        self.street
    }

    /// Board cards that must be open now: 5 at showdown, also after an all-in.
    #[inline]
    pub fn board_len(&self) -> usize {
        match self.phase {
            Phase::Showdown => 5,
            _ => self.street.board_len(),
        }
    }

    /// Seat to act, or `None` when the hand is over.
    #[inline]
    pub fn to_act(&self) -> Option<usize> {
        (self.phase == Phase::Betting).then_some(self.actor as usize)
    }

    /// Chips behind.
    #[inline]
    pub fn stack(&self, seat: usize) -> Chips {
        self.stack[seat]
    }

    #[inline]
    pub fn starting_stack(&self, seat: usize) -> Chips {
        self.start[seat]
    }

    /// Bet of the player on the current street.
    #[inline]
    pub fn street_bet(&self, seat: usize) -> Chips {
        self.bet[seat]
    }

    /// Highest bet of the street that a player has to match.
    #[inline]
    pub fn current_bet(&self) -> Chips {
        self.current_bet
    }

    #[inline]
    pub fn has_folded(&self, seat: usize) -> bool {
        self.in_hand & (1 << seat) == 0
    }

    /// Bit mask of players who have not folded.
    #[inline]
    pub fn in_hand_mask(&self) -> u16 {
        self.in_hand
    }

    /// All chips in the middle, including bets of the current street.
    pub fn pot_total(&self) -> Chips {
        self.dead + self.committed[..self.players()].iter().sum::<Chips>()
    }

    /// Legal actions of the player to act, or `None` when the hand is over.
    #[inline]
    pub fn legal_actions(&self) -> Option<LegalActions> {
        let p = self.to_act()?;
        let to_call = (self.current_bet - self.bet[p]).min(self.stack[p]);
        let max = self.bet[p] + self.stack[p];
        let bit = 1u16 << p;
        let reopened =
            self.acted & bit == 0 || self.current_bet - self.seen_bet[p] >= self.last_raise;
        let raise_to = (max > self.current_bet
            && reopened
            && seats(self.active & !bit).any(|q| self.bet[q] + self.stack[q] > self.current_bet))
        .then(|| ((self.current_bet + self.last_raise).min(max), max));
        Some(LegalActions { to_call, raise_to })
    }

    /// Applies an action of the player to act. On error the state is unchanged.
    #[inline]
    pub fn apply(&mut self, action: Action) -> Result<(), IllegalAction> {
        let legal = self.legal_actions().ok_or(IllegalAction::HandIsOver)?;
        let p = self.actor as usize;
        let bit = 1u16 << p;
        let action = match action {
            Action::AllIn if self.stack[p] <= legal.to_call => Action::Call,
            Action::AllIn => Action::RaiseTo(self.bet[p] + self.stack[p]),
            a => a,
        };
        match action {
            Action::Fold => {
                if !legal.can_fold() {
                    return Err(IllegalAction::NothingToFoldTo);
                }
                self.in_hand &= !bit;
                self.active &= !bit;
            }
            Action::Check => {
                if !legal.can_check() {
                    return Err(IllegalAction::CannotCheckFacingBet);
                }
            }
            Action::Call => {
                if legal.can_check() {
                    return Err(IllegalAction::NothingToCall);
                }
                self.put_in(p, legal.to_call);
            }
            Action::RaiseTo(to) => {
                let (min, max) = legal.raise_to.ok_or(IllegalAction::RaiseNotAllowed)?;
                if to < min {
                    return Err(IllegalAction::RaiseTooSmall { min });
                }
                if to > max {
                    return Err(IllegalAction::RaiseTooLarge { max });
                }
                self.put_in(p, to - self.bet[p]);
                self.last_raise = self.last_raise.max(to - self.current_bet);
                self.current_bet = to;
                self.pending = self.active;
            }
            Action::AllIn => unreachable!("replaced above"),
        }
        self.pending &= !bit;
        self.acted |= bit;
        self.seen_bet[p] = self.current_bet;
        if self.stack[p] == 0 {
            self.active &= !bit;
        }
        self.advance();
        Ok(())
    }

    /// Finds the next player to act, opening new streets as needed, or ends the
    /// hand.
    fn advance(&mut self) {
        if self.in_hand & (self.in_hand - 1) == 0 {
            return self.finish(Phase::Folded);
        }
        if self.active & self.active.wrapping_sub(1) == 0 {
            // At most one player has chips: only an unmatched bet needs an answer.
            let p = self.active.trailing_zeros() as usize;
            let owes = self.pending != 0 && seats(self.in_hand).any(|q| self.bet[q] > self.bet[p]);
            if !owes {
                return self.finish(Phase::Showdown);
            }
        }
        if self.pending == 0 {
            let Some(next) = self.street.next() else {
                return self.finish(Phase::Showdown);
            };
            self.street = next;
            self.bet = [0; MAX_PLAYERS];
            self.current_bet = 0;
            self.last_raise = self.big_blind;
            self.acted = 0;
            self.pending = self.active;
            self.actor = self.active.trailing_zeros() as u8;
            return;
        }
        // First pending seat after the last actor, wrapping around.
        let after = self.pending & !((2u16 << self.actor) - 1);
        let m = if after != 0 { after } else { self.pending };
        self.actor = m.trailing_zeros() as u8;
    }

    /// Ends the hand and returns the part of the largest contribution that
    /// nobody matched.
    fn finish(&mut self, phase: Phase) {
        self.phase = phase;
        self.pending = 0;
        let (mut best, mut second) = (0, 0);
        let mut who = 0;
        for (p, &c) in self.committed.iter().enumerate() {
            if c > best {
                second = best;
                best = c;
                who = p;
            } else {
                second = second.max(c);
            }
        }
        if !self.has_folded(who) {
            let excess = best - second;
            self.committed[who] -= excess;
            self.stack[who] += excess;
            // An excess can contain a matched-mode ante, which is not in `bet`.
            self.bet[who] -= excess.min(self.bet[who]);
        }
    }

    /// Main and side pots from the contributions so far. Pots always add up to
    /// [`State::pot_total`].
    pub fn pots(&self) -> Pots {
        let n = self.players();
        let mut out = Pots::default();
        let mut carry = self.dead;
        if carry > 0 && seats(self.in_hand).any(|p| self.committed[p] == 0) {
            out.push(carry, self.in_hand);
            carry = 0;
        }
        let mut prev = 0;
        loop {
            let mut level = Chips::MAX;
            let mut eligible = 0u16;
            for p in seats(self.in_hand) {
                if self.committed[p] > prev {
                    level = level.min(self.committed[p]);
                    eligible |= 1 << p;
                }
            }
            if eligible == 0 {
                break;
            }
            let amount: Chips = self.committed[..n]
                .iter()
                .map(|&c| c.min(level) - c.min(prev))
                .sum();
            out.push(amount + carry, eligible);
            carry = 0;
            prev = level;
        }
        // Chips of folded players above every remaining contribution.
        let over: Chips = self.committed[..n]
            .iter()
            .map(|&c| c.saturating_sub(prev))
            .sum();
        if over + carry > 0 {
            if out.len == 0 {
                out.push(over + carry, self.in_hand);
            } else {
                out.pots[out.len - 1].amount += over + carry;
            }
        }
        out
    }

    /// Chips each seat has after the pots are paid. `ranks` is read only for
    /// players still in the hand, and only at showdown.
    ///
    /// Panics if the hand is not over.
    pub fn final_stacks(&self, ranks: &[HandRank; MAX_PLAYERS]) -> [Chips; MAX_PLAYERS] {
        assert!(self.is_terminal(), "the hand is not over");
        let mut out = self.stack;
        if self.phase == Phase::Folded {
            out[self.in_hand.trailing_zeros() as usize] += self.pot_total();
            return out;
        }
        for pot in self.pots().as_slice() {
            let mut best = HandRank::NONE;
            let mut winners = 0u16;
            for p in seats(pot.eligible) {
                if winners == 0 || ranks[p] > best {
                    best = ranks[p];
                    winners = 1 << p;
                } else if ranks[p] == best {
                    winners |= 1 << p;
                }
            }
            let k = winners.count_ones();
            let (share, odd) = (pot.amount / k, pot.amount % k);
            for (i, p) in seats(winners).enumerate() {
                out[p] += share + (i < odd as usize) as Chips;
            }
        }
        out
    }

    /// Net result of each seat; the sum is always 0. Panics if the hand is not
    /// over.
    pub fn payoffs(&self, ranks: &[HandRank; MAX_PLAYERS]) -> [i32; MAX_PLAYERS] {
        let end = self.final_stacks(ranks);
        std::array::from_fn(|p| end[p] as i32 - self.start[p] as i32)
    }

    /// [`State::payoffs`] with hands evaluated from a full deal.
    pub fn payoffs_for(&self, deal: &Deal) -> [i32; MAX_PLAYERS] {
        let ranks = match self.phase {
            Phase::Showdown => deal.ranks(self.in_hand),
            _ => [HandRank::NONE; MAX_PLAYERS],
        };
        self.payoffs(&ranks)
    }
}

/// Hole cards of every seat and the complete five-card board.
#[derive(Clone, Copy, Debug)]
pub struct Deal {
    pub holes: [[Card; 2]; MAX_PLAYERS],
    pub board: [Card; 5],
}

impl Deal {
    /// Draws a random deal for `players` seats. `deck` is a reusable buffer
    /// holding all 52 cards in any order. Unused seats get arbitrary cards.
    #[inline]
    pub fn random(rng: &mut Rng, deck: &mut [Card; 52], players: usize) -> Deal {
        debug_assert!((2..=MAX_PLAYERS).contains(&players));
        rng.draw(deck, 5 + 2 * players);
        Deal {
            board: std::array::from_fn(|i| deck[i]),
            holes: std::array::from_fn(|p| [deck[5 + 2 * p], deck[6 + 2 * p]]),
        }
    }

    /// Seven-card ranks for the seats in `mask`, [`HandRank::NONE`] for others.
    #[inline]
    pub fn ranks(&self, mask: u16) -> [HandRank; MAX_PLAYERS] {
        let board: CardSet = self.board.into_iter().collect();
        let mut out = [HandRank::NONE; MAX_PLAYERS];
        for p in seats(mask) {
            let hole: CardSet = self.holes[p].into_iter().collect();
            out[p] = evaluate(board.union(hole));
        }
        out
    }
}
