//! Checks of the dense index: number of classes, coverage, invariance.
//!
//! Why this proves a perfect index: the index does not change under suit
//! permutations (`invariant_*`), so it is a function of the class; it takes
//! every value in `0..N` (`round_trip_*`); and the number of classes is exactly
//! `N` by an independent count (`burnside`). A map from N classes onto N
//! numbers is one to one.

use pz_abstraction::index::{indexer, SIZES};
use pz_abstraction::{boards, par, strength, util};
use pz_engine::{Card, Rng, Street};

const STREETS: [Street; 4] = [Street::Preflop, Street::Flop, Street::Turn, Street::River];

fn permutations() -> Vec<[usize; 4]> {
    let mut v = Vec::new();
    for i in 0..256usize {
        let p = [i & 3, i >> 2 & 3, i >> 4 & 3, i >> 6];
        if (0..4).all(|s| p.contains(&s)) {
            v.push(p);
        }
    }
    v
}

fn permute(m: u64, p: &[usize; 4]) -> u64 {
    (0..4).fold(0, |a, s| a | (m >> (16 * s) & 0xFFFF) << (16 * p[s]))
}

/// Burnside: classes = average over suit permutations of the number of hands
/// they leave in place. A hand is left in place when each cycle of suits is
/// wholly hole, wholly board or wholly absent, for each rank.
#[test]
fn burnside() {
    let perms = permutations();
    assert_eq!(perms.len(), 24);
    for (street, board) in [0usize, 3, 4, 5].into_iter().enumerate() {
        let mut fixed = 0u64;
        for p in &perms {
            // ways[h][b] = fixed sets with h hole and b board cards.
            let mut ways = [[0u64; 6]; 3];
            ways[0][0] = 1;
            let mut seen = [false; 4];
            for s in 0..4 {
                let (mut len, mut x) = (0, s);
                while !seen[x] {
                    seen[x] = true;
                    x = p[x];
                    len += 1;
                }
                for _ in 0..if len > 0 { 13 } else { 0 } {
                    for h in (0..3).rev() {
                        for b in (0..6).rev() {
                            if h >= len {
                                ways[h][b] += ways[h - len][b];
                            }
                            if b >= len {
                                ways[h][b] += ways[h][b - len];
                            }
                        }
                    }
                }
            }
            fixed += ways[2][board];
        }
        assert_eq!(fixed % 24, 0);
        assert_eq!(fixed / 24, SIZES[street] as u64);
    }
}

fn round_trip(street: Street) {
    let n = SIZES[street as usize];
    par::map(64, util::default_threads(), |t| {
        for i in (t as u32..n).step_by(64) {
            let (h, b) = indexer().unindex(street, i);
            assert_eq!((h & b, h.count_ones()), (0, 2));
            assert_eq!(b.count_ones() as usize, street.board_len());
            assert_eq!(indexer().index_masks(h, b), i);
        }
    });
}

/// All 138 million classes.
#[test]
fn round_trip_all_streets() {
    STREETS.into_iter().for_each(round_trip);
}

#[test]
fn invariant_under_suits_and_card_order() {
    let (mut rng, mut deck) = (Rng::new(1), Card::deck());
    let perms = permutations();
    for _ in 0..200_000 {
        rng.draw(&mut deck, 7);
        for s in STREETS {
            let mut c: Vec<Card> = deck[..2 + s.board_len()].to_vec();
            let want = indexer().index([c[0], c[1]], &c[2..]);
            assert!(want < SIZES[s as usize]);
            let (h, b) = (
                pz_abstraction::index::mask_of(&c[..2]),
                pz_abstraction::index::mask_of(&c[2..]),
            );
            for p in &perms {
                assert_eq!(indexer().index_masks(permute(h, p), permute(b, p)), want);
            }
            c[..2].reverse();
            c[2..].rotate_left(1.min(s.board_len()));
            c[2..].reverse();
            assert_eq!(indexer().index([c[0], c[1]], &c[2..]), want);
        }
    }
}

/// Every real flop hand (25 989 600) under a transposition and a 4-cycle,
/// which generate all suit permutations.
#[test]
fn invariant_on_every_flop() {
    let gens = [[1, 0, 2, 3], [1, 2, 3, 0]];
    let bits: Vec<u64> = (0..52).map(|i| 1u64 << (i % 4 * 16 + i / 4)).collect();
    let mut seen = vec![false; SIZES[1] as usize];
    let mut hands = 0;
    for a in 0..52 {
        for b in 0..a {
            for c in 0..b {
                let board = bits[a] | bits[b] | bits[c];
                for p in strength::pairs().iter().filter(|p| p.mask & board == 0) {
                    let i = indexer().index_masks(p.mask, board);
                    seen[i as usize] = true;
                    hands += 1;
                    for g in &gens {
                        assert_eq!(
                            indexer().index_masks(permute(p.mask, g), permute(board, g)),
                            i
                        );
                    }
                }
            }
        }
    }
    assert_eq!(hands, 25_989_600);
    assert!(seen.iter().all(|&s| s));
}

/// The builder walks canonical boards and all hole cards. Weighted by the size
/// of the board class this must count every real river deal once.
#[test]
fn canonical_boards_reach_every_class() {
    let mut seen = vec![false; SIZES[2] as usize];
    let mut hands = 0u64;
    for b in boards::canonical_boards(4) {
        for p in strength::pairs().iter().filter(|p| p.mask & b.mask == 0) {
            seen[indexer().index_masks(p.mask, b.mask) as usize] = true;
            hands += b.weight as u64;
        }
    }
    assert_eq!(hands, 270_725 * 1128);
    assert!(seen.iter().all(|&s| s));
}
