//! A cut-down game with an exact answer: the flop is fixed and known from the
//! start, both hands, the turn and the river come from a few cards, and buckets
//! lose nothing. All four betting streets are played by the engine's rules.
//!
//! [`SmallGame`] describes the same game to `pz-cfr` straight from the engine
//! and the menu, without the flattened tree, so that a mistake in one of the
//! two descriptions shows up as a difference.

use crate::cards::{Cards, Dealt, STREETS};
use crate::play::probabilities;
use crate::setup::Setup;
use crate::trainer::Trainer;
use pz_abstraction::util::mix;
use pz_abstraction::{BetMenu, Node};
use pz_cfr::game::{Game, Turn};
use pz_engine::{Card, CardSet, Config, Deal, Rng, Street, MAX_PLAYERS};

#[derive(Clone, Debug)]
pub struct SmallCards {
    pub flop: [Card; 3],
    /// Everything except the flop is drawn from here.
    pub deck: Vec<Card>,
}

impl SmallCards {
    /// Seven cards: 1260 deals, 21 starting hands. Pairs, trips, two pairs,
    /// straights and a flush are possible.
    pub fn seven() -> SmallCards {
        let p = |s| Card::parse_many(s).expect("cards");
        SmallCards {
            flop: p("QsJh2s").try_into().expect("three cards"),
            deck: p("AsKsQdJdTh9c2d"),
        }
    }

    fn position(&self, c: Card) -> usize {
        self.deck
            .iter()
            .position(|&x| x == c)
            .expect("a card of the small deck")
    }

    fn full(&self, holes: [[Card; 2]; 2], turn: Card, river: Card) -> Deal {
        let mut all = [holes[0]; MAX_PLAYERS];
        all[1] = holes[1];
        let f = self.flop;
        Deal {
            holes: all,
            board: [f[0], f[1], f[2], turn, river],
        }
    }

    /// Every deal once; all are equally likely.
    pub fn all(&self) -> Vec<Deal> {
        let d = &self.deck;
        let n = d.len();
        let mut out = vec![];
        for (a, b) in pairs(n) {
            for (c, e) in pairs(n) {
                for t in 0..n {
                    for r in 0..n {
                        let used: CardSet = [a, b, c, e, t, r].iter().map(|&i| d[i]).collect();
                        if used.len() == 6 {
                            out.push(self.full([[d[a], d[b]], [d[c], d[e]]], d[t], d[r]));
                        }
                    }
                }
            }
        }
        out
    }

    fn dealt(&self, d: &Deal) -> Dealt {
        let r = d.ranks(0b11);
        Dealt {
            bucket: [0, 1]
                .map(|p| STREETS.map(|s| self.bucket(s, d.holes[p], &d.board[..s.board_len()]))),
            result: r[0].cmp(&r[1]),
        }
    }
}

fn pairs(n: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..n).flat_map(|b| (0..b).map(move |a| (a, b)))
}

impl Cards for SmallCards {
    fn buckets(&self, street: Street) -> usize {
        let n = self.deck.len();
        n * (n - 1) / 2 * n.pow((street as u32).saturating_sub(1))
    }

    fn deal(&self, rng: &mut Rng) -> Dealt {
        let mut d = self.deck.clone();
        for i in 0..6 {
            let j = i + rng.below((d.len() - i) as u32) as usize;
            d.swap(i, j);
        }
        self.dealt(&self.full([[d[0], d[1]], [d[2], d[3]]], d[4], d[5]))
    }

    /// Own pair, then the turn, then the river, in the order they came.
    fn bucket(&self, _: Street, hole: [Card; 2], open: &[Card]) -> u32 {
        let (x, y) = (self.position(hole[0]), self.position(hole[1]));
        let (lo, hi) = (x.min(y), x.max(y));
        let mut b = hi * (hi - 1) / 2 + lo;
        for &c in open.iter().skip(3) {
            b = b * self.deck.len() + self.position(c);
        }
        b as u32
    }

    fn combos(&self) -> Vec<u32> {
        vec![1; self.buckets(Street::Preflop)]
    }

    fn fingerprint(&self) -> u64 {
        self.flop
            .iter()
            .chain(&self.deck)
            .fold(self.deck.len() as u64, |h, c| mix(h ^ c.index() as u64))
    }
}

pub struct SmallGame {
    pub cards: SmallCards,
    deals: Vec<Deal>,
    config: Config,
    menu: BetMenu,
    big_blind: f64,
    stack: f64,
}

#[derive(Clone)]
pub struct State {
    deal: Option<u32>,
    node: Node,
    /// The actions so far, see [`push`].
    history: u64,
}

/// Appends an action number to a history that starts at 1. Room for 12
/// actions.
fn push(history: u64, action: usize) -> u64 {
    assert!(history < 1 << 59 && action < 31);
    history << 5 | action as u64
}

impl SmallGame {
    pub fn new(setup: &Setup, cards: SmallCards) -> Result<SmallGame, String> {
        Ok(SmallGame {
            deals: cards.all(),
            cards,
            config: setup.config()?,
            menu: setup.menu()?,
            big_blind: setup.big_blind as f64,
            stack: setup.stack as f64,
        })
    }

    /// Average strategy of the trainer in the order of the `pz-cfr` tree.
    pub fn strategy(
        &self,
        exact: &pz_cfr::tree::Tree<<SmallGame as Game>::Key>,
        t: &Trainer<SmallCards>,
    ) -> Vec<f64> {
        exact.strategy_from(|set, out| {
            let (_, history, bucket) = set.key;
            let length = (63 - history.leading_zeros()) / 5;
            let node = (0..length).rev().fold(0, |node, i| {
                let a = (history >> (5 * i) & 31) as usize;
                t.tree.child(node, a).expect("the same tree")
            });
            out.copy_from_slice(&probabilities(&t.tree, &t.layout, &t.average, node, bucket));
        })
    }
}

/// Utilities are in big blinds.
impl Game for SmallGame {
    type State = State;
    /// Seat, history, bucket (which loses nothing here).
    type Key = (u8, u64, u32);

    fn num_players(&self) -> usize {
        2
    }

    fn root(&self) -> State {
        State {
            deal: None,
            node: Node::new(&self.config),
            history: 1,
        }
    }

    fn turn(&self, s: &State) -> Turn {
        match (s.deal, s.node.state.to_act()) {
            (None, _) => Turn::Chance,
            (_, Some(p)) => Turn::Player(p),
            _ => Turn::Terminal,
        }
    }

    fn num_actions(&self, s: &State) -> usize {
        self.menu.actions(&s.node).len()
    }

    fn apply(&self, s: &State, action: usize) -> State {
        let mut next = s.clone();
        next.node
            .apply(self.menu.actions(&s.node)[action])
            .expect("the menu gives legal actions");
        next.history = push(s.history, action);
        next
    }

    fn key(&self, s: &State) -> Self::Key {
        let (p, street) = (
            s.node.state.to_act().expect("a decision"),
            s.node.state.street(),
        );
        let d = &self.deals[s.deal.expect("dealt") as usize];
        let open = &d.board[..street.board_len()];
        (
            p as u8,
            s.history,
            self.cards.bucket(street, d.holes[p], open),
        )
    }

    fn num_outcomes(&self, _: &State) -> usize {
        self.deals.len()
    }

    fn outcome(&self, s: &State, i: usize) -> (f64, State) {
        let mut next = s.clone();
        next.deal = Some(i as u32);
        (1.0 / self.deals.len() as f64, next)
    }

    fn utility(&self, s: &State, player: usize) -> f64 {
        let d = &self.deals[s.deal.expect("dealt") as usize];
        s.node.state.payoffs_for(d)[player] as f64 / self.big_blind
    }

    fn payoff_range(&self) -> f64 {
        2.0 * self.stack / self.big_blind
    }

    fn is_last_round(&self, s: &State) -> bool {
        s.node.state.street() == Street::River
    }

    fn describe(&self, key: Self::Key) -> String {
        format!("{key:?}")
    }
}
