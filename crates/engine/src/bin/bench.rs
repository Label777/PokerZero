//! Single-threaded speed measurements with fixed seeds.
//! usage: bench [seconds per measurement, default 3]

use pz_engine::{evaluate, Action, Card, CardSet, Config, Deal, Rng, State};
use std::hint::black_box;
use std::time::{Duration, Instant};

/// Runs `batch` until the time is up and returns (operations, seconds).
fn measure(limit: Duration, mut batch: impl FnMut() -> u64) -> (u64, f64) {
    batch(); // warm-up
    let t = Instant::now();
    let mut ops = 0;
    while t.elapsed() < limit {
        ops += batch();
    }
    (ops, t.elapsed().as_secs_f64())
}

fn random_action(s: &State, rng: &mut Rng) -> Action {
    let l = s.legal_actions().expect("hand is not over");
    match (rng.below(4), l.raise_to) {
        (0, _) if l.can_fold() => Action::Fold,
        (1, Some((min, max))) => Action::RaiseTo(rng.range(min, max)),
        _ if l.can_check() => Action::Check,
        _ => Action::Call,
    }
}

fn main() {
    let secs: f64 = std::env::args()
        .nth(1)
        .map_or(3.0, |s| s.parse().expect("seconds"));
    let limit = Duration::from_secs_f64(secs);
    println!(
        "State: {} bytes, Deal: {} bytes",
        size_of::<State>(),
        size_of::<Deal>()
    );

    for k in [5usize, 6, 7] {
        let mut rng = Rng::new(1);
        let mut deck = Card::deck();
        let hands: Vec<CardSet> = (0..1 << 16)
            .map(|_| {
                rng.draw(&mut deck, k);
                deck[..k].iter().copied().collect()
            })
            .collect();
        let (ops, t) = measure(limit, || {
            let mut x = 0u32;
            for &h in &hands {
                x ^= evaluate(h).0;
            }
            black_box(x);
            hands.len() as u64
        });
        println!(
            "evaluate, {k} random cards: {:.1} M/s",
            ops as f64 / t / 1e6
        );
    }

    for n in [2usize, 6, 9] {
        let start = State::new(&Config::new(&vec![10_000; n], 50, 100).expect("valid setup"));
        let mut rng = Rng::new(2);
        let mut deck = Card::deck();
        let mut actions = 0u64;
        let (hands, t) = measure(limit, || {
            for _ in 0..1000 {
                let deal = Deal::random(&mut rng, &mut deck, n);
                let mut s = start;
                while !s.is_terminal() {
                    let a = random_action(&s, &mut rng);
                    s.apply(a).expect("legal action");
                    actions += 1;
                }
                black_box(s.payoffs_for(&deal));
            }
            1000
        });
        println!(
            "random hands, {n} players: {:.3} M hands/s ({:.1} actions per hand)",
            hands as f64 / t / 1e6,
            // The warm-up batch adds 1000 hands to the action count.
            actions as f64 / (hands + 1000) as f64
        );
    }

    // Copy a state and apply one action, as a tree walk does.
    let mut rng = Rng::new(3);
    let start = State::new(&Config::new(&[10_000; 6], 50, 100).expect("valid setup"));
    let mut nodes = Vec::new();
    while nodes.len() < 4096 {
        let mut s = start;
        while !s.is_terminal() {
            let a = random_action(&s, &mut rng);
            nodes.push((s, a));
            s.apply(a).expect("legal action");
        }
    }
    let (ops, t) = measure(limit, || {
        for (s, a) in &nodes {
            let mut c = *s;
            c.apply(*a).expect("legal action");
            black_box(&c);
        }
        nodes.len() as u64
    });
    println!("copy + apply, 6 players: {:.1} M/s", ops as f64 / t / 1e6);
}
