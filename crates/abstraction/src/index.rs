//! Dense index of (hole cards, board as a set) up to a permutation of suits.
//!
//! A hand is four pairs `(hole ranks, board ranks)`, one per suit, and a suit
//! permutation only reorders the pairs. So an index of the *multiset* of pairs
//! is an index of the class:
//!
//! 1. each pair gets a shape `(#hole, #board)` and a number `x` inside its
//!    shape (colexicographic rank of the hole mask and of the board mask with
//!    the hole ranks squeezed out);
//! 2. pairs are sorted by `(shape, x)`; the tuple of shapes selects a block;
//! 3. inside a block, runs of equal shapes are numbered as multisets,
//!    `sum C(x_j + j - 1, j)`, and the runs are combined in mixed radix.
//!
//! The method is the one of K. Waugh, "A Fast and Optimal Hand Isomorphism
//! Algorithm" (2013), written from the idea.

use pz_engine::{Card, Street};
use std::sync::OnceLock;

/// Number of classes per street.
pub const SIZES: [u32; 4] = [169, 1_286_792, 13_960_050, 123_156_254];

const SHAPES: usize = 18;

/// Cards as a 64-bit mask: 16 bits per suit, bit = rank.
#[inline]
pub fn card_bit(c: Card) -> u64 {
    1u64 << (c.suit() as u32 * 16 + c.rank() as u32)
}

pub fn mask_of(cards: &[Card]) -> u64 {
    cards.iter().fold(0, |m, &c| m | card_bit(c))
}

/// Cards of a mask, by suit and then by rank.
pub fn cards_of(mut mask: u64) -> Vec<Card> {
    let mut out = Vec::new();
    while mask != 0 {
        let b = mask.trailing_zeros();
        out.push(Card::new((b % 16) as u8, (b / 16) as u8));
        mask &= mask - 1;
    }
    out
}

#[derive(Clone, Copy, Debug)]
struct Block {
    offset: u32,
    shape: [u8; 4],
    /// Position inside a run of equal shapes, from 1.
    place: [u8; 4],
    mul: [u32; 4],
}

pub struct Indexer {
    /// `popcount << 12 | colex rank among masks of the same popcount`.
    rank: Vec<u16>,
    /// Inverse of `rank`: masks by popcount.
    masks: Vec<Vec<u16>>,
    block_of: Vec<u16>,
    blocks: Vec<Block>,
    /// First block of each street, plus the end.
    first: [usize; 5],
}

fn choose(n: u64, k: u64) -> u64 {
    if k > n {
        return 0;
    }
    (0..k).fold(1, |a, i| a * (n - i) / (i + 1))
}

/// Number of pairs of a shape.
fn shape_size(s: usize) -> u64 {
    let (h, b) = ((s / 6) as u64, (s % 6) as u64);
    choose(13, h) * choose(13 - h, b)
}

fn key(shape: [u8; 4]) -> usize {
    shape.iter().fold(0, |a, &s| a * SHAPES + s as usize)
}

const HOLE_WAYS: [u32; 3] = [1, 13, 78];

/// The shared indexer; tables are built on first use.
pub fn indexer() -> &'static Indexer {
    static I: OnceLock<Indexer> = OnceLock::new();
    I.get_or_init(Indexer::new)
}

impl Indexer {
    fn new() -> Indexer {
        let mut masks = vec![Vec::new(); 14];
        let mut rank = vec![0u16; 1 << 13];
        for m in 0..1u16 << 13 {
            // Increasing masks of one popcount are in colex order.
            let c = m.count_ones() as usize;
            rank[m as usize] = (c << 12 | masks[c].len()) as u16;
            masks[c].push(m);
        }
        let mut blocks = Vec::new();
        let mut block_of = vec![u16::MAX; SHAPES.pow(4)];
        let mut first = [0; 5];
        for (street, &want) in SIZES.iter().enumerate() {
            let board = [0, 3, 4, 5][street];
            let mut offset = 0u64;
            for k in 0..SHAPES.pow(4) {
                let shape = [k / 5832 % 18, k / 324 % 18, k / 18 % 18, k % 18].map(|s| s as u8);
                let holes: u8 = shape.iter().map(|s| s / 6).sum();
                let cards: u8 = shape.iter().map(|s| s % 6).sum();
                if !shape.is_sorted() || holes != 2 || cards != board {
                    continue;
                }
                let (mut place, mut mul, mut size) = ([1u8; 4], [0u32; 4], 1u64);
                let mut i = 0;
                while i < 4 {
                    let run = shape[i..].iter().take_while(|&&s| s == shape[i]).count();
                    for j in 0..run {
                        place[i + j] = j as u8 + 1;
                        mul[i + j] = size as u32;
                    }
                    size *= choose(shape_size(shape[i] as usize) + run as u64 - 1, run as u64);
                    i += run;
                }
                block_of[key(shape)] = blocks.len() as u16;
                blocks.push(Block {
                    offset: offset as u32,
                    shape,
                    place,
                    mul,
                });
                offset += size;
            }
            assert_eq!(offset, want as u64, "class count of street {street}");
            first[street + 1] = blocks.len();
        }
        Indexer {
            rank,
            masks,
            block_of,
            blocks,
            first,
        }
    }

    /// Index of a hand given as disjoint card masks (see [`card_bit`]). The
    /// street follows from the number of board cards.
    ///
    /// Two hole cards and 0, 3, 4 or 5 board cards are required; anything else
    /// panics or, for overlapping masks, gives a meaningless number.
    #[inline]
    pub fn index_masks(&self, hole: u64, board: u64) -> u32 {
        debug_assert_eq!(hole & board, 0);
        debug_assert_eq!(hole.count_ones(), 2);
        let mut k: [u32; 4] = std::array::from_fn(|s| {
            let h = (hole >> (16 * s)) as u32 & 0x1FFF;
            let mut b = (board >> (16 * s)) as u32 & 0x1FFF;
            // Squeeze out hole ranks, upper one first. For a missing one the
            // mask becomes all ones and nothing moves.
            let low = (h & h.wrapping_sub(1)).wrapping_sub(1);
            b = b & low | b >> 1 & !low;
            let low = !h & h.wrapping_sub(1);
            b = b & low | b >> 1 & !low;
            let (rh, rb) = (self.rank[h as usize] as u32, self.rank[b as usize] as u32);
            let holes = rh >> 12;
            let shape = holes * 6 + (rb >> 12);
            shape << 20 | ((rh & 0xFFF) + HOLE_WAYS[holes as usize] * (rb & 0xFFF))
        });
        for (i, j) in [(0, 1), (2, 3), (0, 2), (1, 3), (1, 2)] {
            let (a, b) = (k[i], k[j]);
            k[i] = a.min(b);
            k[j] = a.max(b);
        }
        let id = ((k[0] >> 20) * 18 + (k[1] >> 20)) * 324 + (k[2] >> 20) * 18 + (k[3] >> 20);
        let block = &self.blocks[self.block_of[id as usize] as usize];
        let mut out = block.offset;
        for ((k, place), mul) in k.iter().zip(block.place).zip(block.mul) {
            let x = k & 0xF_FFFF;
            // Two hole cards leave at most three equal shapes.
            out += mul
                * match place {
                    1 => x,
                    2 => x * (x + 1) / 2,
                    _ => x * (x + 1) * (x + 2) / 6,
                };
        }
        out
    }

    #[inline]
    pub fn index(&self, hole: [Card; 2], board: &[Card]) -> u32 {
        self.index_masks(card_bit(hole[0]) | card_bit(hole[1]), mask_of(board))
    }

    /// A representative `(hole, board)` of a class. Panics if out of range.
    pub fn unindex(&self, street: Street, index: u32) -> (u64, u64) {
        let s = street as usize;
        assert!(index < SIZES[s], "index out of range");
        let blocks = &self.blocks[self.first[s]..self.first[s + 1]];
        let block = &blocks[blocks.partition_point(|b| b.offset <= index) - 1];
        let rest = index - block.offset;
        let (mut hole, mut board) = (0u64, 0u64);
        let mut i = 0;
        while i < 4 {
            let run = block.shape[i..]
                .iter()
                .take_while(|&&x| x == block.shape[i])
                .count();
            let ways = shape_size(block.shape[i] as usize);
            let mut r =
                rest as u64 / block.mul[i] as u64 % choose(ways + run as u64 - 1, run as u64);
            for j in (1..=run as u64).rev() {
                // Largest x with C(x + j - 1, j) <= r.
                let (mut lo, mut hi) = (0, ways);
                while hi - lo > 1 {
                    let mid = (lo + hi) / 2;
                    if choose(mid + j - 1, j) <= r {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                r -= choose(lo + j - 1, j);
                let suit = i + j as usize - 1;
                let (nh, nb) = (block.shape[i] as usize / 6, block.shape[i] as usize % 6);
                let h = self.masks[nh][lo as usize % HOLE_WAYS[nh] as usize];
                let mut b = self.masks[nb][lo as usize / HOLE_WAYS[nh] as usize];
                let mut left = h;
                while left != 0 {
                    let low = !left & (left - 1);
                    b = b & low | (b & !low) << 1;
                    left &= left - 1;
                }
                hole |= (h as u64) << (16 * suit);
                board |= (b as u64) << (16 * suit);
            }
            i += run;
        }
        (hole, board)
    }
}
