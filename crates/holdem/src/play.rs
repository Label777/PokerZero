//! The trained strategy as a player uses it.
//!
//! A decision is asked for with the player's own cards and the open board only;
//! there is no way to pass the opponent's cards, and a board longer than the
//! street shows is an error.

use crate::cards::{Cards, STREETS};
use crate::checkpoint::{self, CheckpointError, Header};
use crate::table::{Layout, Table};
use crate::tree::{Kind, Tree};
use pz_engine::{Action, Card, CardSet};
use std::fmt;
use std::path::Path;

pub struct Strategy<C> {
    pub header: Header,
    pub tree: Tree,
    pub cards: C,
    layout: Layout,
    average: Table,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayError {
    /// Nobody has to act at this node.
    HandIsOver,
    /// The board must have exactly the cards that are open on the street.
    BoardLength {
        expected: usize,
        found: usize,
    },
    RepeatedCard,
}

impl fmt::Display for PlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayError::HandIsOver => write!(f, "the hand is over"),
            PlayError::BoardLength { expected, found } => {
                write!(f, "{found} board cards, the street shows {expected}")
            }
            PlayError::RepeatedCard => write!(f, "a card is repeated"),
        }
    }
}

impl std::error::Error for PlayError {}

impl<C: Cards> Strategy<C> {
    pub fn load(path: &Path, cards: C) -> Result<Strategy<C>, CheckpointError> {
        let (header, [_, average]) = checkpoint::load(path, &cards)?;
        let tree = header.setup.tree().map_err(CheckpointError::Header)?;
        Ok(Strategy {
            layout: Layout::new(&tree, |s| cards.buckets(s)),
            header,
            tree,
            cards,
            average,
        })
    }

    /// Actions at `node` with their probabilities for the player to act, who
    /// holds `hole` and sees `open`.
    pub fn decide(
        &self,
        node: u32,
        hole: [Card; 2],
        open: &[Card],
    ) -> Result<Vec<(Action, f64)>, PlayError> {
        let Kind::Act { street, .. } = self.tree.kind(node) else {
            return Err(PlayError::HandIsOver);
        };
        let street = STREETS[street as usize];
        if open.len() != street.board_len() {
            return Err(PlayError::BoardLength {
                expected: street.board_len(),
                found: open.len(),
            });
        }
        let seen: CardSet = hole.iter().chain(open).copied().collect();
        if seen.len() as usize != 2 + open.len() {
            return Err(PlayError::RepeatedCard);
        }
        let bucket = self.cards.bucket(street, hole, open);
        let p = probabilities(&self.tree, &self.layout, &self.average, node, bucket);
        Ok(self.tree.actions(node).iter().copied().zip(p).collect())
    }
}

/// Average strategy of a bucket at a decision; uniform if it was never visited.
/// Empty at the end of a hand.
pub fn probabilities(
    tree: &Tree,
    layout: &Layout,
    average: &Table,
    node: u32,
    bucket: u32,
) -> Vec<f64> {
    let Kind::Act {
        local,
        actions,
        street,
        ..
    } = tree.kind(node)
    else {
        return vec![];
    };
    let mut x = vec![0.0f32; actions as usize];
    let street = street as usize;
    average.read(layout.block(street, bucket) + local as usize, &mut x);
    let sum: f64 = x.iter().map(|&v| v as f64).sum();
    x.iter()
        .map(|&v| {
            if sum > 0.0 {
                v as f64 / sum
            } else {
                1.0 / x.len() as f64
            }
        })
        .collect()
}
