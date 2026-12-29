//! Hand evaluation for 5, 6 or 7 cards with bit operations only (no tables).

use crate::card::{Card, CardSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Category {
    HighCard = 1,
    Pair,
    TwoPair,
    Trips,
    Straight,
    Flush,
    FullHouse,
    Quads,
    /// Includes the royal flush.
    StraightFlush,
}

/// Strength of the best five-card hand. Larger is better, equal means a tie.
///
/// Layout: `category << 26 | major ranks << 13 | kicker ranks`, where both rank
/// fields are 13-bit masks. Within a category the number of set bits is fixed,
/// so comparing masks as integers compares the hands rank by rank.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct HandRank(pub u32);

impl HandRank {
    /// Below every real hand; used for players who cannot win a showdown.
    pub const NONE: HandRank = HandRank(0);

    #[inline]
    const fn make(cat: Category, major: u32, minor: u32) -> HandRank {
        HandRank((cat as u32) << 26 | major << 13 | minor)
    }

    pub fn category(self) -> Option<Category> {
        use Category::*;
        [
            HighCard,
            Pair,
            TwoPair,
            Trips,
            Straight,
            Flush,
            FullHouse,
            Quads,
            StraightFlush,
        ]
        .into_iter()
        .find(|&c| c as u32 == self.0 >> 26)
    }
}

/// Highest set bit, as a mask. `m` must be non-zero.
#[inline]
const fn top(m: u32) -> u32 {
    1 << (31 - m.leading_zeros())
}

/// Bit of the highest card of the best straight, or 0. A wheel gives the five.
#[inline]
const fn straight_top(ranks: u32) -> u32 {
    // Shift by one so that the ace can also sit below the deuce.
    let x = ranks << 1 | ranks >> 12;
    let run = x & x << 1 & x << 2 & x << 3 & x << 4;
    if run == 0 {
        0
    } else {
        top(run) >> 1
    }
}

/// Drops the lowest `n` set bits.
#[inline]
const fn drop_low(mut m: u32, mut n: u32) -> u32 {
    while n > 0 {
        m &= m - 1;
        n -= 1;
    }
    m
}

/// Evaluates the best five-card hand of a set of 5, 6 or 7 cards.
/// Other sizes are a caller bug (checked in debug builds).
#[inline]
pub fn evaluate(cards: CardSet) -> HandRank {
    debug_assert!((5..=7).contains(&cards.len()));
    let x = cards.0;
    let a = (x & 0x1FFF) as u32;
    let b = (x >> 16 & 0x1FFF) as u32;
    let c = (x >> 32 & 0x1FFF) as u32;
    let d = (x >> 48) as u32;

    // Number of cards of each suit, computed in parallel in four 16-bit lanes.
    let mut n = x - (x >> 1 & 0x5555_5555_5555_5555);
    n = (n & 0x3333_3333_3333_3333) + (n >> 2 & 0x3333_3333_3333_3333);
    n = (n + (n >> 4)) & 0x0F0F_0F0F_0F0F_0F0F;
    n = (n + (n >> 8)) & 0x000F_000F_000F_000F;
    // count + 3 reaches bit 3 exactly when count >= 5 (count <= 7).
    let flush = (n + 0x0003_0003_0003_0003) & 0x0008_0008_0008_0008;
    if flush != 0 {
        // With at most 7 cards a flush leaves no room for quads or a full house.
        let lane = flush.trailing_zeros() & !15;
        let m = (x >> lane & 0x1FFF) as u32;
        let s = straight_top(m);
        if s != 0 {
            return HandRank::make(Category::StraightFlush, s, 0);
        }
        return HandRank::make(Category::Flush, 0, drop_low(m, m.count_ones() - 5));
    }

    let any = a | b | c | d;
    let odd = a ^ b ^ c ^ d;
    let both = (a & b) | (c & d);
    let trips = both & odd; // exactly three of a rank
    let quads = a & b & c & d;
    let pairs = any & !odd & !quads; // exactly two of a rank

    if quads != 0 {
        return HandRank::make(Category::Quads, quads, top(any & !quads));
    }
    if trips != 0 {
        let t = top(trips);
        let rest = (trips & !t) | pairs;
        if rest != 0 {
            return HandRank::make(Category::FullHouse, t, top(rest));
        }
    }
    let s = straight_top(any);
    if s != 0 {
        return HandRank::make(Category::Straight, s, 0);
    }
    if trips != 0 {
        let k = any & !trips;
        return HandRank::make(Category::Trips, trips, drop_low(k, k.count_ones() - 2));
    }
    if pairs != 0 {
        let p1 = top(pairs);
        let rest = pairs & !p1;
        if rest != 0 {
            let two = p1 | top(rest);
            return HandRank::make(Category::TwoPair, two, top(any & !two));
        }
        let k = any & !pairs;
        return HandRank::make(Category::Pair, pairs, drop_low(k, k.count_ones() - 3));
    }
    HandRank::make(Category::HighCard, 0, drop_low(any, any.count_ones() - 5))
}

/// Same as [`evaluate`] for a slice of distinct cards.
pub fn evaluate_cards(cards: &[Card]) -> HandRank {
    let set: CardSet = cards.iter().copied().collect();
    assert_eq!(set.len() as usize, cards.len(), "duplicate cards");
    evaluate(set)
}
