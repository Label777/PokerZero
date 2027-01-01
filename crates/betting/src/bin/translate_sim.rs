//! Random real hands with off-tree opponent bets; the bot plays from the
//! abstract tree. Conditions 1, 2, 5 and 7.
//!
//! Usage: translate_sim [--hands N] [--seed S] [--passive]
use pz_betting::sim::{legality, translate_sim_with, Opponents};
use pz_betting::BetConfig;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let get = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .map(|i| args[i + 1].clone())
    };
    let hands: u64 = get("--hands")
        .map(|s| s.parse().unwrap())
        .unwrap_or(1_000_000);
    let seed: u64 = get("--seed").map(|s| s.parse().unwrap()).unwrap_or(1);
    let opp = if args.iter().any(|a| a == "--passive") {
        Opponents::PASSIVE
    } else {
        Opponents::AGGRESSIVE
    };
    println!("hands per game {hands}, seed {seed}, opponents {opp:?}");
    for (players, cfg) in [
        (6, BetConfig::six_max_100bb()),
        (2, BetConfig::heads_up_100bb()),
    ] {
        let t = Instant::now();
        let l = legality(players, &cfg, hands, seed);
        let dt = t.elapsed().as_secs_f64();
        println!(
            "{} ({} players): walk through the abstract tree, {:.2} s",
            cfg.name, players, dt
        );
        println!(
            "  hands {}, nodes {}, actions tried {}, refused {}, missing fold/check/call/all-in {}, nodes with equal chip amounts {}, digest {:016x}",
            l.hands, l.nodes, l.actions_tried, l.refused, l.missing_basic, l.duplicate_amounts, l.digest
        );
        let t = Instant::now();
        let s = translate_sim_with(players, &cfg, hands, seed, opp);
        let dt = t.elapsed().as_secs_f64();
        println!(
            "{} ({} players): real hands with translation, {:.2} s",
            cfg.name, players, dt
        );
        println!(
            "  hands {}, opponent actions {} (off-tree raises {}), bot actions {}, bot passive after divergence {}",
            s.hands, s.opponent_actions, s.off_tree_raises, s.bot_actions, s.passive_after_divergence
        );
        println!(
            "  opponent raises by a size of the set {}, translated with probability below 1: {}; real all-ins {}, not translated into all-in: {}",
            s.sized_raises, s.sized_not_certain, s.real_all_ins, s.real_all_in_not_all_in
        );
        println!(
            "  refused: abstract {}, bot in real hand {}, opponent in real hand {}",
            s.refused_abstract, s.refused_bot_real, s.refused_opponent_real
        );
        println!(
            "  diverged hands {} ({:.4} %), without an asymmetric all-in before {}, without any all-in before {}, digest {:016x}",
            s.diverged_hands,
            100.0 * s.diverged_hands as f64 / s.hands as f64,
            s.diverged_without_asym_all_in,
            s.diverged_without_any_all_in,
            s.digest
        );
        println!(
            "  divergences by real street (preflop/flop/turn/river) {:?}, with 3+ players in the real hand {}",
            s.diverged_by_street, s.diverged_multiway
        );
    }
}
