//! Poker Zero bet abstraction: bet sizes per street, translation of real bets
//! into the abstract tree (pseudo-harmonic mapping) and back, tree size and
//! memory count.
#![forbid(unsafe_code)]

pub mod abstraction;
pub mod sim;
pub mod translate;
pub mod tree;

pub use abstraction::{AbsNode, BetConfig, Size, StreetSizes};
pub use translate::{
    anchors, phm_lower, to_real, translate, translate_dist, Anchor, Dist, Divergence, Sync,
};
