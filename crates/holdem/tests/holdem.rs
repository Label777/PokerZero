//! The real game. Needs the tables: `PZ_ABSTRACTION_DIR=... cargo test`.

use pz_engine::{Card, Deal, Rng};
use pz_holdem::cards::STREETS;
use pz_holdem::metrics::{classes, preflop_frequencies};
use pz_holdem::table::{Layout, Table};
use pz_holdem::{Cards, HoldemCards, Setup};

#[test]
fn standard_game_size() {
    let t = Setup::standard().tree().unwrap();
    assert_eq!(t.decisions().iter().sum::<u32>(), 245_594);
    assert_eq!(t.stride(), [471, 13_544, 110_368, 532_552]);
}

#[test]
fn preflop_classes_cover_all_pairs() {
    let c = classes();
    assert_eq!(c.len(), 169);
    assert_eq!(c.iter().map(|x| x.1).sum::<u32>(), 1326);
    for (hole, n) in c {
        let want = match (
            hole[0].rank() == hole[1].rank(),
            hole[0].suit() == hole[1].suit(),
        ) {
            (true, _) => 6,
            (_, true) => 4,
            _ => 12,
        };
        assert_eq!(n, want);
    }
}

/// A deal gives each seat the buckets of its own cards and the open board.
#[test]
fn deals_use_own_cards_only() {
    let Ok(dir) = std::env::var("PZ_ABSTRACTION_DIR") else {
        println!("SKIPPED: PZ_ABSTRACTION_DIR is not set");
        return;
    };
    let cards = HoldemCards::load(dir.as_ref()).unwrap();
    for seed in 0..2_000 {
        let dealt = cards.deal(&mut Rng::new(seed));
        let d = Deal::random(&mut Rng::new(seed), &mut Card::deck(), 2);
        for p in 0..2 {
            for s in STREETS {
                let want = cards.0.bucket(s, d.holes[p], &d.board[..s.board_len()]);
                assert_eq!(dealt.bucket[p][s as usize], want as u32);
            }
        }
        let r = d.ranks(0b11);
        assert_eq!(dealt.result, r[0].cmp(&r[1]));
    }
}

/// Pairs call and all other hands fold: 78 of 1326 card pairs call.
#[test]
fn preflop_frequencies_count_card_pairs() {
    let tree = Setup::short().tree().unwrap();
    let layout = Layout::new(&tree, |_| 169);
    let average = Table::zeros(&layout);
    let c = classes();
    for (b, (hole, _)) in c.iter().enumerate() {
        let pair = hole[0].rank() == hole[1].rank();
        // Different totals per hand must not matter.
        let x = 1.0 + b as f32;
        let x = if pair { [0.0, x] } else { [x, 0.0] };
        average.add(layout.block(0, b as u32), &x);
    }
    let combos: Vec<u32> = c.iter().map(|x| x.1).collect();
    let f = preflop_frequencies(&tree, &layout, &average, &combos, 0);
    assert!((f[1].1 - 78.0 / 1326.0).abs() < 1e-12);
    assert!((f[0].1 - 1248.0 / 1326.0).abs() < 1e-12);
}
