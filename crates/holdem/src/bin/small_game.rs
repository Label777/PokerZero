//! Exact check: trains the small game and prints the exploitability, next to
//! the Linear CFR solver of `pz-cfr`.

use pz_abstraction::util::Args;
use pz_cfr::cfr::{CfrSolver, Weighting};
use pz_holdem::small::{SmallCards, SmallGame};
use pz_holdem::{Setup, Trainer};

fn main() -> Result<(), String> {
    let a = Args::parse(&["iters", "seed", "threads", "stack", "exact-iters"])?;
    let iters: u64 = a.get("iters", 1_000_000)?;
    let threads: usize = a.get("threads", 1)?;
    let setup = Setup {
        stack: a.get("stack", Setup::short().stack)?,
        ..Setup::short()
    };
    let cards = SmallCards::seven();
    let game = SmallGame::new(&setup, cards.clone())?;
    let tree = pz_cfr::tree::Tree::build(&game);
    println!(
        "stack {} bb, {} infosets; big blinds per hand, seat 1 is the button",
        setup.stack as f64 / setup.big_blind as f64,
        tree.infosets.len()
    );
    let mut exact = CfrSolver::new(&tree, Weighting::Linear);
    exact.run(a.get("exact-iters", 1000)?);
    let s = exact.average_strategy();
    println!(
        "pz-cfr linear, {} iterations: exploitability {:.3e}, value of seat 0 {:.5}",
        exact.iterations(),
        tree.exploitability(&s),
        tree.expected_values(&s)[0]
    );
    let mut t = Trainer::new(setup, cards, a.get("seed", 1)?)?;
    println!(
        "{:>12} {:>9} {:>14} {:>14} {:>10}",
        "iterations", "seconds", "nodes", "exploitability", "value"
    );
    let mut at = 1000.min(iters);
    loop {
        t.run(at - t.t, threads);
        let s = game.strategy(&tree, &t);
        println!(
            "{:>12} {:>9.2} {:>14} {:>14.3e} {:>10.5}",
            t.t,
            t.seconds,
            t.nodes,
            tree.exploitability(&s),
            tree.expected_values(&s)[0]
        );
        if at == iters {
            return Ok(());
        }
        // 1000, 3000, 10 000, 30 000, ...
        let power = 10u64.pow(at.ilog10());
        at = if at == power { 3 * power } else { 10 * power }.min(iters);
    }
}
