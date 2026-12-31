//! Speed of `CardAbstraction::bucket` on random deals, single-threaded unless
//! `--threads` is given (then the rate is per thread).
//!
//! Two rates are printed: by the clock, and by the time the thread really spent
//! on a processor. The second one is less disturbed by other programs.

use pz_abstraction::util::{peak_rss_mib, Args};
use pz_abstraction::CardAbstraction;
use pz_engine::{Card, Rng, Street};
use std::hint::black_box;
use std::time::Instant;

const HANDS: usize = 1 << 20;

/// Nanoseconds this thread has spent on a processor (Linux only).
fn cpu_ns() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    s.split(' ').next()?.parse().ok()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a = Args::parse(&["dir", "seconds", "threads"])?;
    let dir = a.text("dir").ok_or("--dir DIR is required")?;
    let seconds: f64 = a.get("seconds", 2.0)?;
    let threads: u64 = a.get("threads", 1)?;
    let start = Instant::now();
    let cards =
        CardAbstraction::load(dir.as_ref()).map_err(|(p, e)| format!("{}: {e}", p.display()))?;
    println!(
        "loaded and checked {} bytes in {:.2} s, fingerprint {:016x}",
        cards.bytes(),
        start.elapsed().as_secs_f64(),
        cards.fingerprint()
    );
    for street in [Street::Preflop, Street::Flop, Street::Turn, Street::River] {
        let rates: Vec<[f64; 2]> = std::thread::scope(|s| {
            let run = |seed| {
                let cards = &cards;
                move || {
                    let (mut rng, mut deck) = (Rng::new(seed), Card::deck());
                    let hands: Vec<[Card; 7]> = (0..HANDS)
                        .map(|_| {
                            rng.draw(&mut deck, 7);
                            std::array::from_fn(|i| deck[i])
                        })
                        .collect();
                    let (t, cpu, mut n, mut sum) = (Instant::now(), cpu_ns(), 0u64, 0u64);
                    while t.elapsed().as_secs_f64() < seconds {
                        for h in &hands {
                            sum += cards.bucket(street, [h[0], h[1]], &h[2..]) as u64;
                        }
                        n += HANDS as u64;
                    }
                    black_box(sum);
                    let wall = t.elapsed().as_secs_f64();
                    let cpu = cpu.zip(cpu_ns()).map(|(a, b)| (b - a) as f64 / 1e9);
                    [wall, cpu.unwrap_or(f64::NAN)].map(|s| n as f64 / s / 1e6)
                }
            };
            let h: Vec<_> = (0..threads).map(|i| s.spawn(run(i + 1))).collect();
            h.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let slowest = |k: usize| rates.iter().map(|r| r[k]).fold(f64::INFINITY, f64::min);
        println!(
            "{street:?}: {:.1} M lookups/s per thread by the clock, {:.1} by processor time ({threads} threads, slowest)",
            slowest(0),
            slowest(1)
        );
    }
    println!("peak memory {:.0} MiB", peak_rss_mib().unwrap_or(f64::NAN));
    Ok(())
}
