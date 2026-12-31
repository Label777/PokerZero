//! Compares the bucket tables with equal-frequency buckets on mean equity.
//! The metrics are described in `src/quality.rs`.

use pz_abstraction::boards::Split;
use pz_abstraction::builder::{river_groups, Params};
use pz_abstraction::quality::{measure, test_ranges, Comparison, BETS, RANGE_NAMES};
use pz_abstraction::strength::preflop;
use pz_abstraction::util::{default_threads, peak_rss_mib, Args};
use pz_abstraction::CardAbstraction;
use pz_engine::Street;
use std::time::Instant;

fn show(name: &str, c: &Comparison) {
    let sign = if c.low > 0.0 {
        "better"
    } else if c.high < 0.0 {
        "WORSE"
    } else {
        "not significant"
    };
    println!(
        "  {name:<16} ours {:.6}  baseline {:.6}  difference {:+.6}  95% [{:+.6}, {:+.6}]  {:+.1}%  {sign}",
        c.ours, c.baseline, c.difference, c.low, c.high, -100.0 * c.difference / c.baseline
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a = Args::parse(&["dir", "split", "threads", "flop", "turn", "river"])?;
    let dir = a.text("dir").ok_or("--dir DIR is required")?;
    let split = match a.text("split").unwrap_or("test") {
        "test" => Split::Test,
        "validation" => Split::Validation,
        s => return Err(format!("unknown split {s}").into()),
    };
    let threads = a.get("threads", default_threads())?;
    let caps = [
        a.get("flop", usize::MAX / 8)?,
        a.get("turn", 1500)?,
        a.get("river", 4000)?,
    ];
    let start = Instant::now();
    let cards =
        CardAbstraction::load(dir.as_ref()).map_err(|(p, e)| format!("{}: {e}", p.display()))?;
    let seed = cards.table(Street::River).unwrap().meta().seed;
    let test = test_ranges(&preflop(threads));
    let (_, training) = river_groups(&Params {
        seed,
        threads,
        ..Params::default()
    });
    println!(
        "{split:?} boards, main metric: decision error in pots, opponent ranges {RANGE_NAMES:?}"
    );
    let mut met = true;
    for (street, cap) in [Street::Flop, Street::Turn, Street::River]
        .into_iter()
        .zip(caps)
    {
        let r = measure(street, &cards, split, cap, &test, &training, threads);
        println!(
            "{street:?}: {} boards, {} hands, buckets used {:?}, hands without a bucket average {:?}",
            r.boards, r.hands, r.buckets_used, r.lost
        );
        show("DECISION (main)", &r.decision);
        for (b, c) in BETS.iter().zip(&r.by_bet) {
            show(&format!("  bet {b} pot"), c);
        }
        show(
            if street == Street::River {
                "group equities"
            } else {
                "earth mover"
            },
            &r.feature,
        );
        show("mean equity", &r.equity);
        met &= r.decision.low > 0.0;
    }
    println!(
        "main metric better on every street: {}; {:.1} s, peak memory {:.0} MiB",
        if met { "yes" } else { "NO" },
        start.elapsed().as_secs_f64(),
        peak_rss_mib().unwrap_or(f64::NAN)
    );
    std::process::exit(!met as i32)
}
