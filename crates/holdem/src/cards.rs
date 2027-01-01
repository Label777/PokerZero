//! Where deals come from and which bucket each hand is in.

use pz_abstraction::{CardAbstraction, TableError};
use pz_engine::{Card, Deal, Rng, Street};
use std::cmp::Ordering;

pub const STREETS: [Street; 4] = [Street::Preflop, Street::Flop, Street::Turn, Street::River];

/// All that a traversal needs from the cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dealt {
    /// Bucket by seat and street.
    pub bucket: [[u32; 4]; 2],
    /// Showdown of seat 0 against seat 1.
    pub result: Ordering,
}

pub trait Cards: Sync {
    fn buckets(&self, street: Street) -> usize;
    /// A random deal. Must use nothing but `rng`.
    fn deal(&self, rng: &mut Rng) -> Dealt;
    /// Bucket as the owner of the hand sees it: own cards and the open board.
    fn bucket(&self, street: Street, hole: [Card; 2], open: &[Card]) -> u32;
    /// How many pairs of cards each preflop bucket holds.
    fn combos(&self) -> Vec<u32>;
    /// Identifies the buckets; stored with the strategy.
    fn fingerprint(&self) -> u64;
}

/// The real game with the bucket tables of stage 3.
pub struct HoldemCards(pub CardAbstraction);

impl HoldemCards {
    pub fn load(dir: &std::path::Path) -> Result<HoldemCards, String> {
        CardAbstraction::load(dir)
            .map(HoldemCards)
            .map_err(|(p, e): (_, TableError)| format!("{}: {e}", p.display()))
    }
}

impl Cards for HoldemCards {
    fn buckets(&self, street: Street) -> usize {
        self.0.buckets(street)
    }

    #[inline]
    fn deal(&self, rng: &mut Rng) -> Dealt {
        // A fresh deck, so that the deal depends on `rng` alone.
        let d = Deal::random(rng, &mut Card::deck(), 2);
        let r = d.ranks(0b11);
        Dealt {
            bucket: [0, 1]
                .map(|p| STREETS.map(|s| self.bucket(s, d.holes[p], &d.board[..s.board_len()]))),
            result: r[0].cmp(&r[1]),
        }
    }

    #[inline]
    fn bucket(&self, street: Street, hole: [Card; 2], open: &[Card]) -> u32 {
        self.0.bucket(street, hole, open) as u32
    }

    fn combos(&self) -> Vec<u32> {
        crate::metrics::classes().iter().map(|x| x.1).collect()
    }

    fn fingerprint(&self) -> u64 {
        self.0.fingerprint()
    }
}
