//! Information and action abstraction for Poker Zero (stage 3): dense suit
//! isomorphic hand indices, card buckets, bet menus and size estimates.
//! No external dependencies, no `unsafe`, deterministic for a given seed.
#![forbid(unsafe_code)]

pub mod actions;
pub mod boards;
pub mod builder;
pub mod index;
pub mod kmeans;
pub mod par;
pub mod quality;
pub mod river_game;
pub mod size;
pub mod strength;
pub mod table;
pub mod util;

pub use actions::{ActionList, BetMenu, Level, MenuError, Node, Translation};
pub use index::{indexer, Indexer};
pub use table::{CardAbstraction, Table, TableError, TableMeta};

/// Compiles the example from the README as a test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct Readme;
