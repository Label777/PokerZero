//! Acceptance test of the river buckets: exploitability in one-street games
//! against equal-frequency buckets on mean equity (see `src/river_game.rs`).
//!
//! Report boards are test boards after the first 4000, which `quality` uses, so
//! they were in no earlier measurement. Tune on `--split validation`.

use pz_abstraction::boards::Split;
use pz_abstraction::indexer;
use pz_abstraction::quality::{baseline_thresholds, pick, share_above};
use pz_abstraction::river_game::*;
use pz_abstraction::strength::{pairs, preflop, Scratch, MAX2};
use pz_abstraction::util::{default_threads, peak_rss_mib, Args};
use pz_abstraction::Table;
use pz_engine::Street;
use std::time::Instant;

const SEEN: usize = 4000;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a = Args::parse(&["tables", "split", "boards", "iter", "threads"])?;
    let split = match a.text("split").unwrap_or("test") {
        "test" => Split::Test,
        "validation" => Split::Validation,
        s => return Err(format!("unknown split {s}").into()),
    };
    let threads = a.get("threads", default_threads())?;
    let n: usize = a.get("boards", 1000)?;
    let iterations: usize = a.get("iter", 200)?;
    let mut tables = Vec::new();
    for path in a
        .text("tables")
        .ok_or("--tables river.pzab[,...] is required")?
        .split(',')
    {
        let t = Table::load(path.as_ref()).map_err(|e| format!("{path}: {e}"))?;
        if t.meta().street != Street::River {
            return Err(format!("{path}: not a river table").into());
        }
        tables.push((path, t));
    }
    let k = tables[0].1.meta().buckets as usize;
    if tables.iter().any(|t| t.1.meta().buckets as usize != k) {
        return Err("tables with different numbers of buckets".into());
    }
    let start = Instant::now();
    let skip = if split == Split::Test { SEEN } else { 0 };
    let boards = pick(Street::River, split, skip + n).split_off(skip);
    let thresholds = baseline_thresholds(Street::River, k, 20_000, threads);
    println!(
        "{split:?}, {} boards, {k} buckets, {iterations} iterations, exploitability in mpot",
        boards.len()
    );
    let sets = scenarios(&share_above(&preflop(threads)));
    let mut base = Vec::new();
    let mut ours: Vec<Vec<Vec<BoardResult>>> = tables.iter().map(|_| vec![]).collect();
    for s in &sets {
        let game = Game::new(&boards, s, threads);
        let play = |b: &Buckets| {
            best_response(
                &game,
                b,
                k,
                &solve(&game, b, k, iterations, threads),
                threads,
            )
        };
        let mut now = 0;
        let mut equity = vec![0u16; pairs().len()];
        base.push(play(&game.buckets(|board, i| {
            if now != board {
                Scratch::default().uniform(board, |i, v| equity[i] = v);
                now = board;
            }
            let e = equity[i] as f64 / MAX2 as f64;
            thresholds.partition_point(|&x| x <= e) as u32
        })));
        for ((_, t), out) in tables.iter().zip(&mut ours) {
            out.push(play(&game.buckets(|board, i| {
                t.get(indexer().index_masks(pairs()[i].mask, board)) as u32
            })));
        }
        eprintln!("  {}: {:.0} s", s.name, start.elapsed().as_secs_f64());
    }
    let mut met = true;
    for ((path, t), ours) in tables.iter().zip(&ours) {
        println!(
            "{path}, seed {}, feature {}",
            t.meta().seed,
            t.meta().feature
        );
        let verdict = |d: [f64; 3]| match d {
            [_, low, _] if low > 0.0 => "better",
            [_, _, high] if high < 0.0 => "WORSE",
            _ => "not significant",
        };
        for (s, (a, b)) in sets.iter().zip(ours.iter().zip(&base)) {
            let d = mean_difference(&[a], &[b]);
            println!(
                "  {:<22} ours {:6.2}  baseline {:6.2}  difference {:+6.2}  95% [{:+.2}, {:+.2}]  {}",
                s.name, exploitability(a), exploitability(b), d[0], d[1], d[2], verdict(d)
            );
            met &= s.name == "any two" || d[2] >= 0.0;
        }
        let four = |x: &[Vec<BoardResult>]| -> [f64; 3] {
            let a: Vec<&[BoardResult]> = x[..4].iter().map(|v| &v[..]).collect();
            let b: Vec<&[BoardResult]> = base[..4].iter().map(|v| &v[..]).collect();
            mean_difference(&a, &b)
        };
        let d = four(ours);
        println!(
            "  MEAN OF THE FIRST FOUR  difference {:+.2}  95% [{:+.2}, {:+.2}]  {}",
            d[0],
            d[1],
            d[2],
            verdict(d)
        );
        met &= d[1] > 0.0;
    }
    println!(
        "conditions 1 and 2 met by every table: {}; {:.0} s, peak memory {:.0} MiB",
        if met { "yes" } else { "NO" },
        start.elapsed().as_secs_f64(),
        peak_rss_mib().unwrap_or(f64::NAN)
    );
    std::process::exit(!met as i32)
}
