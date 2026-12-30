//! Reader and replayer for the part of the PHH hand-history format used by the
//! published Pluribus hands: `variant = "NT"` (No-Limit Texas Hold'em), one
//! hand per file, small and big blind only.
//!
//! Amounts in a file may have decimals while the engine counts integer units,
//! so the caller chooses how many units make one chip. That number is the same
//! for a whole run and is never derived from the expected result of a hand.

use crate::card::{Card, CardSet};
use crate::eval::{evaluate, HandRank};
use crate::state::{
    Action, AnteMode, Chips, Config, ConfigError, IllegalAction, Phase, State, MAX_PLAYERS,
};
use std::fmt;

/// Decimal number kept exactly, in 1/10000 of a chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Amount(i64);

impl Amount {
    const ONE: i64 = 10_000;

    fn parse(s: &str) -> Option<Amount> {
        let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
        let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
        let frac = frac.trim_end_matches('0');
        if whole.is_empty() || !digits(whole) || !digits(frac) || frac.len() > 4 {
            return None;
        }
        let f: i64 = format!("{frac:0<4}").parse().ok()?;
        let w: i64 = whole.parse().ok()?;
        w.checked_mul(Amount::ONE)?.checked_add(f).map(Amount)
    }

    pub fn is_whole(self) -> bool {
        self.0 % Amount::ONE == 0
    }

    fn to_units(self, units_per_chip: u32) -> Result<Chips, HandError> {
        let v = self.0 as i128 * units_per_chip as i128;
        if v % Amount::ONE as i128 != 0 {
            return Err(HandError::FractionalInput(self));
        }
        Chips::try_from(v / Amount::ONE as i128)
            .map_err(|_| HandError::Config(ConfigError::TooManyChips))
    }

    /// The value in 1/10000 of a chip.
    pub fn raw(self) -> i64 {
        self.0
    }

    /// Exact comparison with an engine amount.
    pub fn equals_units(self, units: Chips, units_per_chip: u32) -> bool {
        self.0 as i128 * units_per_chip as i128 == units as i128 * Amount::ONE as i128
    }
}

impl fmt::Display for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0 / Amount::ONE)?;
        if !self.is_whole() {
            let frac = format!("{:04}", self.0 % Amount::ONE);
            write!(f, ".{}", frac.trim_end_matches('0'))?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandError {
    /// The file does not follow the format.
    Parse(String),
    /// Valid PHH, but outside the supported subset.
    Unsupported(String),
    /// A stack, blind or bet is not a whole number of units.
    FractionalInput(Amount),
    Config(ConfigError),
    /// The engine rejected a betting action.
    Illegal {
        index: usize,
        text: String,
        reason: IllegalAction,
    },
    /// The recorded player is not the one the engine expects.
    WrongActor {
        index: usize,
        text: String,
        expected: Option<usize>,
    },
    /// Cards are dealt at the wrong time, repeated, missing or contradictory.
    Cards {
        index: usize,
        text: String,
        reason: &'static str,
    },
    /// The action list stops before the hand is over.
    Unfinished,
}

impl HandError {
    /// Whether the betting in the file breaks the rules of the engine.
    pub fn is_illegal_action(&self) -> bool {
        matches!(
            self,
            HandError::Illegal { .. } | HandError::WrongActor { .. }
        )
    }
}

impl fmt::Display for HandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HandError::Parse(s) => write!(f, "parse error: {s}"),
            HandError::Unsupported(s) => write!(f, "unsupported: {s}"),
            HandError::FractionalInput(a) => write!(f, "{a} chips is not a whole number of units"),
            HandError::Config(e) => write!(f, "bad setup: {e}"),
            HandError::Illegal {
                index,
                text,
                reason,
            } => {
                write!(f, "action {index} ({text:?}): {reason}")
            }
            HandError::WrongActor {
                index,
                text,
                expected,
            } => match expected {
                Some(p) => write!(f, "action {index} ({text:?}): expected player p{}", p + 1),
                None => write!(f, "action {index} ({text:?}): the betting is over"),
            },
            HandError::Cards {
                index,
                text,
                reason,
            } => {
                write!(f, "action {index} ({text:?}): {reason}")
            }
            HandError::Unfinished => write!(f, "the action list ends before the hand does"),
        }
    }
}

impl std::error::Error for HandError {}

impl From<ConfigError> for HandError {
    fn from(e: ConfigError) -> HandError {
        HandError::Config(e)
    }
}

/// Fields of a PHH file that matter for a replay. Seats follow the file order.
#[derive(Clone, Debug)]
pub struct Hand {
    pub antes: Vec<Amount>,
    pub ante_trimming: bool,
    pub blinds: Vec<Amount>,
    pub min_bet: Amount,
    pub starting_stacks: Vec<Amount>,
    pub finishing_stacks: Option<Vec<Amount>>,
    pub actions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Text(String),
    /// Number or boolean, unparsed.
    Bare(String),
    List(Vec<Value>),
}

/// Tokenizer for the TOML subset found in PHH files: comments, quoted strings
/// without escapes, bare scalars and arrays (possibly over several lines).
struct Reader<'a> {
    s: &'a str,
}

/// Deepest allowed nesting of arrays. The fields used here need one level; the
/// limit keeps a damaged file from exhausting the stack of the recursive reader.
const MAX_ARRAY_DEPTH: usize = 16;

impl<'a> Reader<'a> {
    fn skip(&mut self) {
        loop {
            self.s = self.s.trim_start();
            if !self.s.starts_with('#') {
                return;
            }
            self.s = self.s.find('\n').map_or("", |i| &self.s[i..]);
        }
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip();
        match self.s.strip_prefix(c) {
            Some(rest) => {
                self.s = rest;
                true
            }
            None => false,
        }
    }

    fn fail<T>(&self, what: &str) -> Result<T, HandError> {
        let near: String = self.s.chars().take(20).collect();
        Err(HandError::Parse(format!("expected {what} at {near:?}")))
    }

    fn bare(&mut self) -> Result<&'a str, HandError> {
        self.skip();
        let end = self
            .s
            .find(|c: char| !(c.is_ascii_alphanumeric() || "_-+.:".contains(c)))
            .unwrap_or(self.s.len());
        if end == 0 {
            return self.fail("a value");
        }
        let (word, rest) = self.s.split_at(end);
        self.s = rest;
        Ok(word)
    }

    /// Reads a value inside `depth` open arrays.
    fn value(&mut self, depth: usize) -> Result<Value, HandError> {
        self.skip();
        if let Some(q) = self.s.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let body = &self.s[1..];
            let Some(end) = body.find(q) else {
                return self.fail("a closing quote");
            };
            let text = &body[..end];
            if text.contains('\n') || (q == '"' && text.contains('\\')) {
                return self.fail("a one-line string without escapes");
            }
            self.s = &body[end + 1..];
            return Ok(Value::Text(text.to_string()));
        }
        if self.eat('[') {
            if depth == MAX_ARRAY_DEPTH {
                return Err(HandError::Parse(format!(
                    "arrays are nested deeper than {MAX_ARRAY_DEPTH} levels"
                )));
            }
            let mut items = Vec::new();
            while !self.eat(']') {
                items.push(self.value(depth + 1)?);
                if !self.eat(',') {
                    if self.eat(']') {
                        break;
                    }
                    return self.fail("',' or ']'");
                }
            }
            return Ok(Value::List(items));
        }
        Ok(Value::Bare(self.bare()?.to_string()))
    }
}

fn amount(v: &Value, key: &str) -> Result<Amount, HandError> {
    match v {
        Value::Bare(s) => Amount::parse(s),
        _ => None,
    }
    .ok_or_else(|| HandError::Parse(format!("{key}: bad amount {v:?}")))
}

fn amounts(v: &Value, key: &str) -> Result<Vec<Amount>, HandError> {
    match v {
        Value::List(items) => items.iter().map(|i| amount(i, key)).collect(),
        _ => Err(HandError::Parse(format!("{key}: expected an array"))),
    }
}

impl Hand {
    pub fn parse(text: &str) -> Result<Hand, HandError> {
        let mut fields: Vec<(&str, Value)> = Vec::new();
        let mut r = Reader { s: text };
        loop {
            r.skip();
            if r.s.is_empty() {
                break;
            }
            let key = r.bare()?;
            if !r.eat('=') {
                return r.fail("'='");
            }
            let value = r.value(0)?;
            if fields.iter().any(|(k, _)| *k == key) {
                return Err(HandError::Parse(format!("duplicate field {key}")));
            }
            fields.push((key, value));
        }
        let find = |key: &str| fields.iter().find(|(k, _)| *k == key).map(|(_, v)| v);
        let need =
            |key: &str| find(key).ok_or_else(|| HandError::Parse(format!("missing field {key}")));
        match need("variant")? {
            Value::Text(v) if v == "NT" => {}
            v => return Err(HandError::Unsupported(format!("variant {v:?}"))),
        }
        let ante_trimming = match find("ante_trimming_status") {
            None => false,
            Some(Value::Bare(b)) if b == "true" => true,
            Some(Value::Bare(b)) if b == "false" => false,
            Some(v) => return Err(HandError::Parse(format!("ante_trimming_status: {v:?}"))),
        };
        let actions = match need("actions")? {
            Value::List(items) => items
                .iter()
                .map(|i| match i {
                    Value::Text(t) => Ok(t.clone()),
                    v => Err(HandError::Parse(format!("actions: {v:?}"))),
                })
                .collect::<Result<Vec<_>, _>>()?,
            v => return Err(HandError::Parse(format!("actions: {v:?}"))),
        };
        let hand = Hand {
            antes: amounts(need("antes")?, "antes")?,
            ante_trimming,
            blinds: amounts(need("blinds_or_straddles")?, "blinds_or_straddles")?,
            min_bet: amount(need("min_bet")?, "min_bet")?,
            starting_stacks: amounts(need("starting_stacks")?, "starting_stacks")?,
            finishing_stacks: find("finishing_stacks")
                .map(|v| amounts(v, "finishing_stacks"))
                .transpose()?,
            actions,
        };
        let n = hand.starting_stacks.len();
        let ends = hand.finishing_stacks.as_ref().map_or(n, Vec::len);
        if hand.antes.len() != n || hand.blinds.len() != n || ends != n {
            return Err(HandError::Parse("arrays of different lengths".into()));
        }
        Ok(hand)
    }

    fn config(&self, units: u32) -> Result<Config, HandError> {
        let conv = |v: &[Amount]| {
            v.iter()
                .map(|a| a.to_units(units))
                .collect::<Result<Vec<_>, _>>()
        };
        let blinds = conv(&self.blinds)?;
        if blinds.len() < 2 || blinds[2..].iter().any(|&b| b != 0) {
            return Err(HandError::Unsupported("straddles or unusual blinds".into()));
        }
        if self.min_bet != self.blinds[1] {
            return Err(HandError::Unsupported(
                "min_bet differs from the big blind".into(),
            ));
        }
        // Heads-up files list blinds and antes in the order small blind, big
        // blind, although player 1 is the big blind. `Config` takes the blinds
        // by role, but the antes by seat, so the antes have to be swapped.
        let mut antes = conv(&self.antes)?;
        if antes.len() == 2 {
            antes.swap(0, 1);
        }
        let mode = if self.ante_trimming {
            AnteMode::Matched
        } else {
            AnteMode::Dead
        };
        Ok(
            Config::new(&conv(&self.starting_stacks)?, blinds[0], blinds[1])?
                .with_antes(&antes, mode)?,
        )
    }

    /// Plays the recorded actions through the engine.
    pub fn replay(&self, units_per_chip: u32) -> Result<Replay, HandError> {
        assert!(units_per_chip > 0);
        let mut t = Table {
            state: State::new(&self.config(units_per_chip)?),
            seen: CardSet::EMPTY,
            holes: [None; MAX_PLAYERS],
            dealt: 0,
            mucked: 0,
            board: CardSet::EMPTY,
            units: units_per_chip,
        };
        for (index, text) in self.actions.iter().enumerate() {
            t.step(text).map_err(|e| match e {
                Fault::Syntax => HandError::Parse(format!("action {index}: {text:?}")),
                Fault::Unsupported => HandError::Unsupported(format!("action {text:?}")),
                Fault::Cards(reason) => HandError::Cards {
                    index,
                    text: text.clone(),
                    reason,
                },
                Fault::Actor(expected) => HandError::WrongActor {
                    index,
                    text: text.clone(),
                    expected,
                },
                Fault::Illegal(reason) => HandError::Illegal {
                    index,
                    text: text.clone(),
                    reason,
                },
                Fault::Other(e) => e,
            })?;
        }
        t.finish()
    }
}

/// Result of a replayed hand.
#[derive(Clone, Debug)]
pub struct Replay {
    pub state: State,
    /// Final stacks in engine units, one per seat.
    pub final_stacks: Vec<Chips>,
    /// A player whose known cards win at least part of a pot did not show them.
    /// The engine pays by the cards and ignores the muck.
    pub winner_mucked: bool,
}

enum Fault {
    Syntax,
    Unsupported,
    Cards(&'static str),
    Actor(Option<usize>),
    Illegal(IllegalAction),
    Other(HandError),
}

struct Table {
    state: State,
    /// Every card seen so far, to detect repeats.
    seen: CardSet,
    holes: [Option<CardSet>; MAX_PLAYERS],
    /// Seats that got hole cards, known or not.
    dealt: u16,
    mucked: u16,
    board: CardSet,
    units: u32,
}

impl Table {
    /// Adds distinct new cards and returns them as a set.
    fn take(&mut self, text: &str) -> Result<CardSet, Fault> {
        let mut set = CardSet::EMPTY;
        for c in Card::parse_many(text).map_err(|_| Fault::Syntax)? {
            if self.seen.contains(c) {
                return Err(Fault::Cards("card is dealt twice"));
            }
            self.seen.insert(c);
            set.insert(c);
        }
        Ok(set)
    }

    fn seat(&self, text: &str) -> Result<usize, Fault> {
        let n: usize = text
            .strip_prefix('p')
            .and_then(|t| t.parse().ok())
            .ok_or(Fault::Syntax)?;
        if n == 0 || n > self.state.players() {
            return Err(Fault::Syntax);
        }
        Ok(n - 1)
    }

    fn step(&mut self, text: &str) -> Result<(), Fault> {
        let text = text.split('#').next().unwrap_or("");
        let words: Vec<&str> = text.split_whitespace().collect();
        match words[..] {
            // Commentary without an action.
            [] => Ok(()),
            ["d", "dh", who, cards] => {
                let p = self.seat(who)?;
                if self.dealt & (1 << p) != 0 {
                    return Err(Fault::Cards("hole cards are dealt twice"));
                }
                self.dealt |= 1 << p;
                if cards != "????" {
                    self.holes[p] = Some(self.hole(cards)?);
                }
                Ok(())
            }
            ["d", "db", cards] => {
                let before = self.board.len() as usize;
                let set = self.take(cards)?;
                let after = before + set.len() as usize;
                if !matches!((before, after), (0, 3) | (3, 4) | (4, 5)) {
                    return Err(Fault::Cards("wrong number of board cards"));
                }
                if after > self.state.board_len() {
                    return Err(Fault::Cards("board is dealt before the betting is over"));
                }
                self.board = self.board.union(set);
                Ok(())
            }
            [who, "sm"] => {
                let p = self.at_showdown(who)?;
                self.mucked |= 1 << p;
                Ok(())
            }
            [who, "sm", cards] => {
                let p = self.at_showdown(who)?;
                if let Some(known) = self.holes[p] {
                    let shown = Card::parse_many(cards).map_err(|_| Fault::Syntax)?;
                    if shown.into_iter().collect::<CardSet>() != known {
                        return Err(Fault::Cards("shown cards differ from the dealt ones"));
                    }
                } else {
                    self.holes[p] = Some(self.hole(cards)?);
                }
                Ok(())
            }
            [who, "f"] => self.bet(who, |_| Action::Fold),
            [who, "cc"] => self.bet(who, |s| {
                let check = s.legal_actions().is_some_and(|l| l.can_check());
                if check {
                    Action::Check
                } else {
                    Action::Call
                }
            }),
            [who, "cbr", to] => {
                let to = Amount::parse(to).ok_or(Fault::Syntax)?;
                let to = to.to_units(self.units).map_err(Fault::Other)?;
                self.bet(who, |_| Action::RaiseTo(to))
            }
            _ => Err(Fault::Unsupported),
        }
    }

    fn hole(&mut self, cards: &str) -> Result<CardSet, Fault> {
        let set = self.take(cards)?;
        if set.len() != 2 {
            return Err(Fault::Cards("need two hole cards"));
        }
        Ok(set)
    }

    fn at_showdown(&self, who: &str) -> Result<usize, Fault> {
        let p = self.seat(who)?;
        if self.state.phase() != Phase::Showdown || self.state.has_folded(p) {
            return Err(Fault::Cards("unexpected showdown"));
        }
        Ok(p)
    }

    fn bet(&mut self, who: &str, choose: impl FnOnce(&State) -> Action) -> Result<(), Fault> {
        let p = self.seat(who)?;
        if self.dealt.count_ones() as usize != self.state.players() {
            return Err(Fault::Cards("betting before all hole cards are dealt"));
        }
        if self.state.to_act() != Some(p) {
            return Err(Fault::Actor(self.state.to_act()));
        }
        if self.board.len() as usize != self.state.board_len() {
            return Err(Fault::Cards("betting before the board is dealt"));
        }
        let action = choose(&self.state);
        self.state.apply(action).map_err(Fault::Illegal)
    }

    fn finish(self) -> Result<Replay, HandError> {
        let s = self.state;
        if !s.is_terminal() || self.board.len() as usize != s.board_len() {
            return Err(HandError::Unfinished);
        }
        let mut ranks = [HandRank::NONE; MAX_PLAYERS];
        if s.phase() == Phase::Showdown {
            for p in (0..s.players()).filter(|&p| !s.has_folded(p)) {
                match self.holes[p] {
                    Some(h) => ranks[p] = evaluate(self.board.union(h)),
                    // Unknown cards thrown away unseen cannot win.
                    None if self.mucked & (1 << p) != 0 => {}
                    None => {
                        return Err(HandError::Unsupported(format!(
                            "cards of p{} are unknown at showdown",
                            p + 1
                        )))
                    }
                }
            }
        }
        let end = s.final_stacks(&ranks);
        Ok(Replay {
            state: s,
            final_stacks: end[..s.players()].to_vec(),
            winner_mucked: (0..s.players())
                .any(|p| self.mucked & (1 << p) != 0 && end[p] > s.stack(p)),
        })
    }
}
