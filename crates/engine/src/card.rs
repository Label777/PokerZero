//! Cards and card sets.

use std::fmt;
use std::str::FromStr;

const RANKS: &[u8; 13] = b"23456789TJQKA";
const SUITS: &[u8; 4] = b"cdhs";

/// One card, stored as `rank * 4 + suit` (0..52). Rank 0 is a deuce, 12 an ace.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Card(u8);

impl Card {
    /// Panics if `rank >= 13` or `suit >= 4`.
    pub const fn new(rank: u8, suit: u8) -> Card {
        assert!(rank < 13 && suit < 4);
        Card(rank * 4 + suit)
    }

    /// Panics if `index >= 52`.
    pub const fn from_index(index: u8) -> Card {
        assert!(index < 52);
        Card(index)
    }

    #[inline]
    pub const fn index(self) -> u8 {
        self.0
    }

    #[inline]
    pub const fn rank(self) -> u8 {
        self.0 >> 2
    }

    #[inline]
    pub const fn suit(self) -> u8 {
        self.0 & 3
    }

    /// All 52 cards in index order.
    pub fn deck() -> [Card; 52] {
        std::array::from_fn(|i| Card(i as u8))
    }

    /// Parses a run of cards without separators, e.g. `"JcQh3s"`.
    pub fn parse_many(s: &str) -> Result<Vec<Card>, ParseCardError> {
        let b = s.as_bytes();
        if !b.len().is_multiple_of(2) {
            return Err(ParseCardError(s.to_string()));
        }
        b.chunks(2)
            .map(|c| Card::from_bytes(c[0], c[1]).ok_or_else(|| ParseCardError(s.to_string())))
            .collect()
    }

    fn from_bytes(rank: u8, suit: u8) -> Option<Card> {
        let r = RANKS.iter().position(|&x| x == rank)?;
        let s = SUITS.iter().position(|&x| x == suit)?;
        Some(Card::new(r as u8, s as u8))
    }
}

impl fmt::Display for Card {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}",
            RANKS[self.rank() as usize] as char,
            SUITS[self.suit() as usize] as char
        )
    }
}

impl fmt::Debug for Card {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseCardError(pub String);

impl fmt::Display for ParseCardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bad card text: {:?}", self.0)
    }
}

impl std::error::Error for ParseCardError {}

impl FromStr for Card {
    type Err = ParseCardError;

    fn from_str(s: &str) -> Result<Card, ParseCardError> {
        match s.as_bytes() {
            [r, u] => Card::from_bytes(*r, *u),
            _ => None,
        }
        .ok_or_else(|| ParseCardError(s.to_string()))
    }
}

/// Set of cards. Each suit takes a 16-bit lane; bits 0..13 of a lane are ranks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CardSet(pub(crate) u64);

impl CardSet {
    pub const EMPTY: CardSet = CardSet(0);

    #[inline]
    pub const fn single(c: Card) -> CardSet {
        CardSet(1u64 << (c.suit() as u32 * 16 + c.rank() as u32))
    }

    #[inline]
    pub fn insert(&mut self, c: Card) {
        self.0 |= CardSet::single(c).0;
    }

    #[inline]
    pub const fn contains(self, c: Card) -> bool {
        self.0 & CardSet::single(c).0 != 0
    }

    #[inline]
    pub const fn union(self, other: CardSet) -> CardSet {
        CardSet(self.0 | other.0)
    }

    #[inline]
    pub const fn len(self) -> u32 {
        self.0.count_ones()
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl FromIterator<Card> for CardSet {
    fn from_iter<I: IntoIterator<Item = Card>>(iter: I) -> CardSet {
        let mut s = CardSet::EMPTY;
        for c in iter {
            s.insert(c);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_all_cards() {
        let mut set = CardSet::EMPTY;
        for c in Card::deck() {
            assert_eq!(c.to_string().parse::<Card>().unwrap(), c);
            assert!(!set.contains(c));
            set.insert(c);
        }
        assert_eq!(set.len(), 52);
        assert_eq!("Ah".parse::<Card>().unwrap(), Card::new(12, 2));
        assert_eq!("Tc".parse::<Card>().unwrap(), Card::new(8, 0));
    }

    #[test]
    fn rejects_garbage() {
        for s in ["", "A", "1h", "ah", "AH", "Ahh", "10h", "??"] {
            assert!(s.parse::<Card>().is_err(), "{s}");
        }
        assert!(Card::parse_many("AhK").is_err());
        assert_eq!(Card::parse_many("JcQh3s").unwrap().len(), 3);
    }
}
