//! Heads-up No-Limit Hold'em blueprint training (stage 4a): external-sampling
//! MCCFR over a betting menu and card buckets. No pruning, no external
//! dependencies, no `unsafe`.
//!
//! Chips are the unit inside; everything printed is in big blinds.
#![forbid(unsafe_code)]

pub mod cards;
pub mod checkpoint;
pub mod metrics;
pub mod play;
pub mod session;
pub mod setup;
pub mod small;
pub mod table;
pub mod trainer;
pub mod tree;

pub use cards::{Cards, Dealt, HoldemCards};
pub use checkpoint::{CheckpointError, Header};
pub use play::{PlayError, Strategy};
pub use setup::Setup;
pub use trainer::Trainer;
pub use tree::{Kind, Tree};
