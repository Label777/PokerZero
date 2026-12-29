use pz_engine::{evaluate, evaluate_cards, Card, CardSet, Category, HandRank, Rng};
use std::collections::BTreeMap;

fn rank(s: &str) -> HandRank {
    evaluate_cards(&Card::parse_many(s).unwrap())
}

/// Plain five-card evaluator written independently of the engine: category
/// followed by the ranks in order of importance.
fn naive(cards: &[Card; 5]) -> [u8; 6] {
    let mut count = [0u8; 13];
    for c in cards {
        count[c.rank() as usize] += 1;
    }
    let mut groups: Vec<(u8, u8)> = (0..13u8)
        .filter(|&r| count[r as usize] > 0)
        .map(|r| (count[r as usize], r))
        .collect();
    groups.sort_by(|a, b| b.cmp(a));
    let flush = cards.iter().all(|c| c.suit() == cards[0].suit());
    let mut straight = None;
    if groups.len() == 5 {
        let r: Vec<u8> = groups.iter().map(|g| g.1).collect();
        if r[0] - r[4] == 4 {
            straight = Some(r[0]);
        } else if r == [12, 3, 2, 1, 0] {
            straight = Some(3);
        }
    }
    let shape: Vec<u8> = groups.iter().map(|g| g.0).collect();
    let cat = match (&shape[..], straight, flush) {
        (_, Some(_), true) => 9,
        ([4, 1], _, _) => 8,
        ([3, 2], _, _) => 7,
        (_, _, true) => 6,
        (_, Some(_), _) => 5,
        ([3, 1, 1], _, _) => 4,
        ([2, 2, 1], _, _) => 3,
        ([2, 1, 1, 1], _, _) => 2,
        _ => 1,
    };
    let mut key = [0; 6];
    key[0] = cat;
    match straight {
        Some(top) => key[1] = top,
        None => groups
            .iter()
            .enumerate()
            .for_each(|(i, g)| key[i + 1] = g.1),
    }
    key
}

/// All 2,598,960 hands: known category counts, and the exact same total order
/// as the naive evaluator.
#[test]
fn all_five_card_hands() {
    let d = Card::deck();
    let mut freq: BTreeMap<Category, u32> = BTreeMap::new();
    let mut classes: BTreeMap<[u8; 6], HandRank> = BTreeMap::new();
    let mut royal = 0;
    let mut total = 0;
    for a in 0..52 {
        for b in a + 1..52 {
            for c in b + 1..52 {
                for e in c + 1..52 {
                    for f in e + 1..52 {
                        let h = [d[a], d[b], d[c], d[e], d[f]];
                        let r = evaluate(h.into_iter().collect());
                        *freq.entry(r.category().unwrap()).or_default() += 1;
                        let key = naive(&h);
                        royal += (key[..2] == [9, 12]) as u32;
                        assert_eq!(*classes.entry(key).or_insert(r), r, "{h:?}");
                        total += 1;
                    }
                }
            }
        }
    }
    assert_eq!(total, 2_598_960);
    let got: Vec<(Category, u32)> = freq.into_iter().collect();
    use Category::*;
    assert_eq!(
        got,
        [
            (HighCard, 1_302_540),
            (Pair, 1_098_240),
            (TwoPair, 123_552),
            (Trips, 54_912),
            (Straight, 10_200),
            (Flush, 5_108),
            (FullHouse, 3_744),
            (Quads, 624),
            (StraightFlush, 40),
        ]
    );
    assert_eq!(royal, 4);
    assert_eq!(classes.len(), 7462);
    let ranks: Vec<HandRank> = classes.into_values().collect();
    assert!(
        ranks.windows(2).all(|w| w[0] < w[1]),
        "order differs from the naive evaluator"
    );
}

/// Best five cards out of `cards` by trying every choice.
fn best_of(cards: &[Card]) -> HandRank {
    let n = cards.len();
    (0u32..1 << n)
        .filter(|m| m.count_ones() == 5)
        .map(|m| {
            let s: CardSet = (0..n)
                .filter(|i| m >> i & 1 == 1)
                .map(|i| cards[i])
                .collect();
            evaluate(s)
        })
        .max()
        .unwrap()
}

#[test]
fn six_and_seven_cards_equal_best_five() {
    let mut rng = Rng::new(20_260_101);
    let mut deck = Card::deck();
    for _ in 0..300_000 {
        rng.draw(&mut deck, 7);
        assert_eq!(
            evaluate_cards(&deck[..7]),
            best_of(&deck[..7]),
            "{:?}",
            &deck[..7]
        );
        assert_eq!(
            evaluate_cards(&deck[..6]),
            best_of(&deck[..6]),
            "{:?}",
            &deck[..6]
        );
    }
    // Few ranks or few suits, to hit rare hands far more often.
    for i in 0..300_000 {
        let mut pool: Vec<Card> = if i % 2 == 0 {
            let lo = rng.below(10) as u8;
            Card::deck()
                .into_iter()
                .filter(|c| (lo..lo + 4).contains(&c.rank()))
                .collect()
        } else {
            let s = rng.below(4) as u8;
            let extra = Card::deck()[rng.below(52) as usize];
            Card::deck()
                .into_iter()
                .filter(|c| c.suit() == s || c.rank() == extra.rank())
                .collect()
        };
        for k in 0..7 {
            let j = k + rng.below((pool.len() - k) as u32) as usize;
            pool.swap(k, j);
        }
        assert_eq!(
            evaluate_cards(&pool[..7]),
            best_of(&pool[..7]),
            "{:?}",
            &pool[..7]
        );
        assert_eq!(
            evaluate_cards(&pool[..6]),
            best_of(&pool[..6]),
            "{:?}",
            &pool[..6]
        );
    }
}

/// All 133,784,560 seven-card hands against the known counts. Slow without
/// optimisation: `cargo test --release -p pz-engine -- --ignored`.
#[test]
#[ignore = "133,784,560 hands; run with --release -- --ignored"]
fn all_seven_card_hands() {
    let one: Vec<CardSet> = Card::deck().into_iter().map(CardSet::single).collect();
    let mut freq = [0u32; 10];
    let mut seen = std::collections::HashSet::new();
    for a in 0..52 {
        for b in a + 1..52 {
            let s2 = one[a].union(one[b]);
            for c in b + 1..52 {
                let s3 = s2.union(one[c]);
                for d in c + 1..52 {
                    let s4 = s3.union(one[d]);
                    let mut last = HandRank::NONE;
                    for e in d + 1..52 {
                        let s5 = s4.union(one[e]);
                        for f in e + 1..52 {
                            let s6 = s5.union(one[f]);
                            for g in &one[f + 1..] {
                                let r = evaluate(s6.union(*g));
                                freq[(r.0 >> 26) as usize] += 1;
                                if r != last {
                                    seen.insert(r);
                                    last = r;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        freq,
        [
            0, 23_294_460, 58_627_800, 31_433_400, 6_461_620, 6_180_020, 4_047_644, 3_473_184,
            224_848, 41_584
        ]
    );
    assert_eq!(seen.len(), 4824);
}

#[test]
fn hand_picked_comparisons() {
    // Kickers, wheel, counterfeited pairs, two sets of trips, board plays.
    assert!(rank("AhAdKc7s2h") > rank("AsAcQc7d2d"));
    assert!(rank("Ah2d3c4s5h") < rank("2d3c4s5h6h"));
    assert_eq!(rank("Ah2d3c4s5h").category(), Some(Category::Straight));
    assert_ne!(rank("QhKdAc2s3h").category(), Some(Category::Straight));
    assert_eq!(rank("KhKdKcQsQhQd2c"), rank("KhKdKcQsQh"));
    assert_eq!(rank("AhAdKcKsQhQd2c"), rank("AhAdKcKsQh"));
    assert_eq!(
        rank("AhKhQhJhTh2c3d").category(),
        Some(Category::StraightFlush)
    );
    assert_eq!(
        rank("9h8h7h6h5hTc").category(),
        Some(Category::StraightFlush)
    );
    assert_eq!(rank("AcKcQdJdTs2h3h"), rank("AdKhQdJdTs4h5h"));
    // Straight flush below a higher plain flush card.
    assert_eq!(rank("Ah6h5h4h3h2hKc"), rank("6h5h4h3h2h"));
}
