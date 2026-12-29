//! Poker Zero engine: cards, hand evaluation, No-Limit Hold'em rules and
//! hand-history replay. No external dependencies, no `unsafe`, integer chips.
#![forbid(unsafe_code)]

pub mod card;
pub mod eval;
pub mod phh;
pub mod rng;
pub mod state;

pub use card::{Card, CardSet, ParseCardError};
pub use eval::{evaluate, evaluate_cards, Category, HandRank};
pub use rng::Rng;
pub use state::{
    Action, AnteMode, Chips, Config, ConfigError, Deal, IllegalAction, LegalActions, Phase, Pot,
    Pots, State, Street, MAX_PLAYERS,
};

/// Compiles and runs the example from the README as a test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct Readme;
