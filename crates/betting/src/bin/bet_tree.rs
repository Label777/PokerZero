//! Full enumeration of the abstract betting tree of both games.
//!
//! Usage: bet_tree [--game hu|6max|both] [--memo] [--stack-bb N]
use pz_betting::sim::config_100bb;
use pz_betting::tree::{count_direct, count_memo, TreeCount};
use pz_betting::{AbsNode, BetConfig};
use pz_engine::{Config, State};
use std::time::Instant;

fn print(name: &str, c: &TreeCount) {
    println!("{name}");
    println!("  street   | decision nodes | actions (sum) | bytes");
    for (i, s) in ["preflop", "flop", "turn", "river"].iter().enumerate() {
        let x = c.street[i];
        println!(
            "  {:<8} | {:>14} | {:>13} | {:>15}",
            s, x.nodes, x.actions, x.bytes
        );
    }
    println!(
        "  total    | {:>14} | {:>13} | {:>15}  ({:.3} GB of 10^9 bytes)",
        c.nodes(),
        c.actions(),
        c.bytes(),
        c.bytes() as f64 / 1e9
    );
    println!(
        "  terminal nodes {}, max actions per node {}",
        c.terminals, c.max_actions
    );
    println!("  decision nodes / bytes by players in the hand:");
    for (i, s) in ["preflop", "flop", "turn", "river"].iter().enumerate() {
        let parts: Vec<String> = (2..10)
            .filter(|&k| c.by_players[i][k] > 0)
            .map(|k| {
                format!(
                    "{k}p: {} / {}",
                    c.by_players[i][k], c.bytes_by_players[i][k]
                )
            })
            .collect();
        println!("    {:<8} {}", s, parts.join(", "));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let get = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .map(|i| args[i + 1].clone())
    };
    let game = get("--game").unwrap_or_else(|| "both".into());
    let memo = args.iter().any(|a| a == "--memo");
    let stack_bb: Option<u32> = get("--stack-bb").map(|s| s.parse().expect("--stack-bb N"));
    let games: Vec<(usize, BetConfig)> = match game.as_str() {
        "hu" => vec![(2, BetConfig::heads_up_100bb())],
        "6max" => vec![(6, BetConfig::six_max_100bb())],
        _ => vec![
            (2, BetConfig::heads_up_100bb()),
            (6, BetConfig::six_max_100bb()),
        ],
    };
    for (players, cfg) in games {
        let ecfg = match stack_bb {
            None => config_100bb(players),
            Some(bb) => Config::new(&vec![bb * 100; players], 50, 100).unwrap(),
        };
        let root = AbsNode::new(State::new(&ecfg));
        let stack = stack_bb.unwrap_or(100);
        let t = Instant::now();
        let c = count_direct(root, &cfg);
        let dt = t.elapsed().as_secs_f64();
        print(
            &format!(
                "{} ({} players, {} bb), direct enumeration, {:.2} s",
                cfg.name, players, stack, dt
            ),
            &c,
        );
        let t = Instant::now();
        let a = pz_betting::sim::audit_tree(root, &cfg);
        println!(
            "  audit of every node, {:.2} s: nodes {}, actions tried {}, refused by the engine {}, missing fold/check/call/all-in {}, nodes with equal chip amounts {}",
            t.elapsed().as_secs_f64(), a.nodes, a.actions_tried, a.refused, a.missing_basic, a.duplicate_amounts
        );
        if memo {
            let t = Instant::now();
            let (m, distinct) = count_memo(root, &cfg);
            let dt = t.elapsed().as_secs_f64();
            println!(
                "  memo count: {:.2} s, {} distinct subtrees, equal to direct: {}",
                dt,
                distinct,
                m == c
            );
        }
    }
}
