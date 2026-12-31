//! Betting tree size and training memory for the built-in menus.

use pz_abstraction::size::{bytes, count};
use pz_abstraction::util::Args;
use pz_abstraction::BetMenu;
use pz_engine::Config;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a = Args::parse(&["buckets", "limit"])?;
    let b: u64 = a.get("buckets", 200)?;
    let limit: u64 = a.get("limit", 2_000_000_000)?;
    for (name, players, menu) in [
        ("heads-up", 2, BetMenu::heads_up()),
        ("6-max", 6, BetMenu::six_max()),
    ] {
        println!("{name}, 100 bb, blinds 50/100, {menu:?}");
        let start = Instant::now();
        let cfg = Config::new(&vec![10_000; players], 50, 100)?;
        let Some(c) = count(&cfg, &menu, limit) else {
            println!(
                "  more than {limit} decision points, not counted ({:.1} s)",
                start.elapsed().as_secs_f64()
            );
            continue;
        };
        let buckets = [169, b, b, b];
        for (s, (c, k)) in ["preflop", "flop", "turn", "river"]
            .iter()
            .zip(c.iter().zip(buckets))
        {
            println!(
                "  {s:8} sequences {:>11}, actions {:>11}, ends {:>11}, infosets {:>14}, action slots {:>14}",
                c.decisions, c.actions, c.ends, c.decisions * k, c.actions * k
            );
        }
        let total: u64 = c.iter().map(|x| x.decisions).sum();
        println!(
            "  total sequences {total}, memory at 4+4 bytes per action: {:.2} GB ({:.1} s)",
            bytes(&c, buckets, 8) as f64 / 1e9,
            start.elapsed().as_secs_f64()
        );
    }
    Ok(())
}
