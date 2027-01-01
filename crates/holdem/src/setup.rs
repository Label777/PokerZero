//! What game is trained. Stored as text in every checkpoint.

use crate::tree::Tree;
use pz_abstraction::{BetMenu, Level};
use pz_engine::{Chips, Config};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub stack: Chips,
    pub small_blind: Chips,
    pub big_blind: Chips,
    /// `heads_up`, or `short` for the small test game.
    pub menu: String,
}

impl Setup {
    /// 100 big blinds, the stage 4 game.
    pub fn standard() -> Setup {
        Setup {
            stack: 10_000,
            small_blind: 50,
            big_blind: 100,
            menu: "heads_up".into(),
        }
    }

    /// Two sizes and all-in with 5 big blinds: small enough for an exact best
    /// response.
    pub fn short() -> Setup {
        Setup {
            stack: 500,
            menu: "short".into(),
            ..Setup::standard()
        }
    }

    pub fn menu(&self) -> Result<BetMenu, String> {
        match self.menu.as_str() {
            "heads_up" => Ok(BetMenu::heads_up()),
            "short" => {
                let street = || vec![Level::new(&[1.0], true), Level::new(&[], true)];
                BetMenu::new([street(), street(), street(), street()]).map_err(|e| e.to_string())
            }
            other => Err(format!("unknown menu {other:?}")),
        }
    }

    pub fn config(&self) -> Result<Config, String> {
        Config::new(&[self.stack; 2], self.small_blind, self.big_blind).map_err(|e| e.to_string())
    }

    pub fn tree(&self) -> Result<Tree, String> {
        Tree::build(&self.config()?, &self.menu()?)
    }
}
