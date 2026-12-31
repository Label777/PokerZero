//! Решает маленькую игру и печатает таблицу сходимости.

use pz_cfr::cfr::{CfrSolver, Weighting};
use pz_cfr::game::Game;
use pz_cfr::games::{Kuhn, Leduc};
use pz_cfr::mccfr::{Mccfr, Pruning, Scale};
use pz_cfr::tree::Tree;
use std::time::{Duration, Instant};

const USAGE: &str = "\
solve --game <kuhn|kuhn3|leduc|leduc-iso|leduc-big> --algo <cfr|linear|mccfr|mccfr-p> [параметры]

  --iters N            итераций (по умолчанию 10000)
  --seed S             seed для MCCFR (по умолчанию 1)
  --nodes N            для MCCFR вместо --iters: остановиться после N узлов
  --prune-scale S      avg: порог на среднее сожаление (по умолчанию); const: на R/t, как в Pluribus
  --prune-threshold X  порог в долях размаха выигрышей (по умолчанию -0.03), граница = X*310/300
  --prune-floor X      нижняя граница отдельно (указывать после --prune-threshold), можно -inf
  --prune-prob P       доля обходов с отсечением (по умолчанию 0.95)
  --prune-start N      итераций до начала отсечения (по умолчанию 1000)
  --strategy           напечатать среднюю стратегию

Итерация = по одному обходу на каждого игрока. Время не включает расчёт лучшего ответа.";

struct Args {
    game: String,
    algo: String,
    iters: u64,
    nodes: Option<u64>,
    seed: u64,
    pruning: Pruning,
    strategy: bool,
}

fn parse() -> Result<Args, String> {
    let mut a = Args {
        game: String::new(),
        algo: String::new(),
        iters: 10_000,
        nodes: None,
        seed: 1,
        pruning: Pruning::default(),
        strategy: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        if flag == "--strategy" {
            a.strategy = true;
            continue;
        }
        if flag == "-h" || flag == "--help" {
            println!("{USAGE}");
            std::process::exit(0);
        }
        let v = it.next().ok_or(format!("нет значения для {flag}"))?;
        let bad = |_| format!("неверное значение {flag}: {v}");
        match flag.as_str() {
            "--game" => a.game = v,
            "--algo" => a.algo = v,
            "--iters" => a.iters = v.replace('_', "").parse().map_err(bad)?,
            "--nodes" => a.nodes = Some(v.replace('_', "").parse().map_err(bad)?),
            "--prune-scale" => {
                a.pruning.scale = match v.as_str() {
                    "avg" => Scale::Average,
                    "const" => Scale::Constant,
                    _ => return Err(format!("неверное значение {flag}: {v}")),
                }
            }
            "--seed" => a.seed = v.parse().map_err(bad)?,
            "--prune-start" => a.pruning.start = v.parse().map_err(bad)?,
            "--prune-threshold" | "--prune-floor" | "--prune-prob" => {
                let x: f64 = v
                    .parse()
                    .map_err(|_| format!("неверное значение {flag}: {v}"))?;
                if flag == "--prune-prob" {
                    if !(0.0..1.0).contains(&x) {
                        return Err("--prune-prob должно быть от 0 до 1, не включая 1".into());
                    }
                    a.pruning.probability = x;
                } else if x.is_nan() || x >= 0.0 {
                    return Err(format!("{flag} должно быть отрицательным"));
                } else if flag == "--prune-floor" {
                    a.pruning.floor = x;
                } else {
                    a.pruning.threshold = x;
                    a.pruning.floor = x * 310.0 / 300.0;
                }
            }
            _ => return Err(format!("неизвестный параметр {flag}")),
        }
    }
    if a.pruning.floor > a.pruning.threshold {
        return Err("граница выше порога: отсечение никогда не сработает".into());
    }
    if a.pruning.scale == Scale::Average && a.pruning.threshold <= -1.0 {
        return Err("при --prune-scale avg порог должен быть больше -1 (доля размаха): ниже него сожаление не опускается, и отсечения не будет".into());
    }
    if a.iters == 0 || a.nodes == Some(0) {
        return Err("--iters и --nodes должны быть больше нуля".into());
    }
    if a.nodes.is_some() && !a.algo.starts_with("mccfr") {
        return Err("--nodes работает только с mccfr и mccfr-p".into());
    }
    Ok(a)
}

/// 1, 10, 100, ... и само N.
fn checkpoints(n: u64) -> Vec<u64> {
    let mut v: Vec<u64> = std::iter::successors(Some(1u64), |x| x.checked_mul(10))
        .take_while(|&x| x < n)
        .collect();
    v.push(n);
    v
}

fn solve<G: Game>(game: &G, args: &Args) -> Result<(), String> {
    let tree = Tree::build(game);
    let two = tree.num_players == 2;
    println!(
        "игра {}, алгоритм {}, seed {}: узлов {}, инфосетов {}",
        args.game,
        args.algo,
        args.seed,
        tree.num_nodes(),
        tree.infosets.len()
    );
    if two {
        println!("expl = NashConv/2, value = u1 средней стратегии; анте за раздачу");
    } else {
        println!("NashConv и выигрыши в анте за раздачу. Для 3+ игроков сходимость CFR к равновесию не гарантирована.");
    }
    println!(
        "{:>12} {:>10} {:>15} {:>12} {}",
        "iters",
        "time_s",
        "nodes",
        if two { "expl" } else { "NashConv" },
        if two { "     value" } else { "  values" }
    );
    let row = |iters: u64, time: Duration, nodes: u64, s: &[f64]| {
        let ev = tree.expected_values(s);
        let (metric, values) = if two {
            (tree.exploitability(s), format!("{:>10.6}", ev[0]))
        } else {
            let list: Vec<String> = ev.iter().map(|v| format!("{v:.6}")).collect();
            (tree.nash_conv(s), format!("  {}", list.join(" ")))
        };
        println!(
            "{iters:>12} {:>10.3} {nodes:>15} {metric:>12.3e} {values}",
            time.as_secs_f64()
        );
    };
    row(0, Duration::ZERO, 0, &tree.uniform());

    let mut time = Duration::ZERO;
    let points = checkpoints(args.iters);
    let last = match args.algo.as_str() {
        "cfr" | "linear" => {
            let w = if args.algo == "cfr" {
                Weighting::Uniform
            } else {
                Weighting::Linear
            };
            let mut solver = CfrSolver::new(&tree, w);
            for p in points {
                let start = Instant::now();
                solver.run(p - solver.iterations());
                time += start.elapsed();
                row(p, time, solver.nodes_touched(), &solver.average_strategy());
            }
            solver.average_strategy()
        }
        "mccfr" | "mccfr-p" => {
            let pruning = (args.algo == "mccfr-p").then_some(args.pruning);
            let mut solver = Mccfr::new(game, pruning, args.seed);
            for p in args.nodes.map_or(points, checkpoints) {
                let start = Instant::now();
                if args.nodes.is_some() {
                    // Перебор бюджета не больше 100 итераций.
                    while solver.stats.nodes < p {
                        solver.run(100);
                    }
                } else {
                    solver.run(p - solver.iterations());
                }
                time += start.elapsed();
                row(
                    solver.iterations(),
                    time,
                    solver.stats.nodes,
                    &solver.average_strategy(&tree),
                );
            }
            println!("встречено инфосетов: {}", solver.num_infosets());
            if let Some(p) = pruning {
                println!(
                    "отсечение ({:?}, доли размаха {} анте): порог {}, граница {:.5}, минимум {:.5}; пропущено действий {}, обходов с отсечением {} из {}",
                    p.scale,
                    game.payoff_range(),
                    p.threshold,
                    p.floor,
                    solver.min_regret(p.scale),
                    solver.stats.pruned,
                    solver.stats.pruning_passes,
                    solver.stats.passes
                );
            }
            solver.average_strategy(&tree)
        }
        other => return Err(format!("неизвестный алгоритм '{other}'")),
    };
    if args.strategy {
        let mut sets: Vec<_> = tree.infosets.iter().collect();
        sets.sort_by_key(|s| (s.player, s.key));
        for s in sets {
            let probs: Vec<String> = last[s.offset..s.offset + s.num_actions]
                .iter()
                .map(|p| format!("{p:.4}"))
                .collect();
            println!(
                "P{} {:<16} {}",
                s.player + 1,
                game.describe(s.key),
                probs.join(" ")
            );
        }
    }
    Ok(())
}

fn main() {
    let result = parse().and_then(|a| match a.game.as_str() {
        "kuhn" => solve(&Kuhn::new(2), &a),
        "kuhn3" => solve(&Kuhn::new(3), &a),
        "leduc" => solve(&Leduc::new(), &a),
        "leduc-big" => solve(&Leduc::big_first_bet(), &a),
        "leduc-iso" => solve(&Leduc::suit_isomorphic(), &a),
        other => Err(format!("неизвестная игра '{other}'")),
    });
    if let Err(e) = result {
        eprintln!("ошибка: {e}\n\n{USAGE}");
        std::process::exit(2);
    }
}
