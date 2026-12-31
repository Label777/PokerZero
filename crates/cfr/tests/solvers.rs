//! Сходимость алгоритмов. Пороги в анте за раздачу.

use pz_cfr::cfr::{CfrSolver, Weighting};
use pz_cfr::game::Game;
use pz_cfr::games::{Kuhn, Leduc};
use pz_cfr::mccfr::{Mccfr, Pruning, Scale};
use pz_cfr::tree::Tree;

fn close(a: f64, b: f64, eps: f64) {
    assert!(
        (a - b).abs() <= eps,
        "{a} и {b} отличаются больше чем на {eps}"
    );
}

fn full<G: Game>(game: &G, w: Weighting, iters: u64) -> (Tree<G::Key>, Vec<f64>) {
    let tree = Tree::build(game);
    let s = {
        let mut solver = CfrSolver::new(&tree, w);
        solver.run(iters);
        solver.average_strategy()
    };
    (tree, s)
}

/// Известное семейство равновесий Куна (параметр alpha игрока 1).
fn check_kuhn_family(tree: &Tree<(u8, u16)>, s: &[f64], eps: f64) {
    let game = Kuhn::new(2);
    let bet = |name: &str| {
        let set = tree
            .infosets
            .iter()
            .find(|i| game.describe(i.key) == name)
            .unwrap();
        s[set.offset + 1]
    };
    let alpha = bet("J:");
    assert!((-eps..=1.0 / 3.0 + eps).contains(&alpha), "alpha = {alpha}");
    close(bet("K:"), 3.0 * alpha, 3.0 * eps);
    close(bet("Q:"), 0.0, eps);
    close(bet("J:pb"), 0.0, eps);
    close(bet("Q:pb"), alpha + 1.0 / 3.0, eps);
    close(bet("K:pb"), 1.0, eps);
    close(bet("J:p"), 1.0 / 3.0, eps);
    close(bet("J:b"), 0.0, eps);
    close(bet("Q:p"), 0.0, eps);
    close(bet("Q:b"), 1.0 / 3.0, eps);
    close(bet("K:p"), 1.0, eps);
    close(bet("K:b"), 1.0, eps);
}

#[test]
fn kuhn_full_traversal() {
    for w in [Weighting::Uniform, Weighting::Linear] {
        let (tree, s) = full(&Kuhn::new(2), w, 20_000);
        assert!(tree.exploitability(&s) < 0.001);
        close(tree.expected_values(&s)[0], -1.0 / 18.0, 1e-4);
        check_kuhn_family(&tree, &s, 0.01);
    }
}

#[test]
fn kuhn_mccfr() {
    let game = Kuhn::new(2);
    let tree = Tree::build(&game);
    for pruning in [None, Some(Pruning::default())] {
        let mut solver = Mccfr::new(&game, pruning, 7);
        solver.run(300_000);
        let s = solver.average_strategy(&tree);
        assert!(tree.exploitability(&s) < 0.01);
        close(tree.expected_values(&s)[0], -1.0 / 18.0, 0.005);
        check_kuhn_family(&tree, &s, 0.05);
        // Единственный круг в Куне последний, отсекать нельзя ничего.
        assert_eq!(solver.stats.pruned, 0);
    }
}

#[test]
fn leduc_linear_reaches_target() {
    let (tree, s) = full(&Leduc::new(), Weighting::Linear, 1_000);
    assert!(tree.exploitability(&s) < 0.01);
    close(tree.expected_values(&s)[0], -0.0856, 0.001);
}

#[test]
fn leduc_vanilla_converges() {
    let (tree, s) = full(&Leduc::suit_isomorphic(), Weighting::Uniform, 2_000);
    assert!(tree.exploitability(&s) < 0.01);
    close(tree.expected_values(&s)[0], -0.0856, 0.002);
}

/// Стратегия, найденная без мастей, так же хороша в игре с мастями.
#[test]
fn suit_isomorphism_is_lossless() {
    let (iso, s) = full(&Leduc::suit_isomorphic(), Weighting::Linear, 500);
    let tree = Tree::build(&Leduc::new());
    let lifted = tree.strategy_from(|set, out| {
        let (c, b, h) = set.key;
        let board = if b == 6 { 6 } else { b / 2 * 2 };
        let at = iso.infosets[iso.index[&(c / 2 * 2, board, h)] as usize].offset;
        out.copy_from_slice(&s[at..at + set.num_actions]);
    });
    close(tree.exploitability(&lifted), iso.exploitability(&s), 1e-10);
    close(
        tree.expected_values(&lifted)[0],
        iso.expected_values(&s)[0],
        1e-10,
    );
}

#[test]
fn leduc_mccfr_declines() {
    let game = Leduc::suit_isomorphic();
    let tree = Tree::build(&game);
    // Порог мельче обычного, чтобы отсечение заметно работало на коротком прогоне.
    let eager = Pruning {
        scale: Scale::Constant,
        threshold: -30.0 / 26.0,
        floor: -31.0 / 26.0,
        ..Pruning::default()
    };
    for pruning in [None, Some(eager)] {
        let mut solver = Mccfr::new(&game, pruning, 3);
        let mut expl = vec![];
        for n in [1_000, 9_000, 190_000] {
            solver.run(n);
            expl.push(tree.exploitability(&solver.average_strategy(&tree)));
        }
        assert!(
            expl[1] < expl[0] / 2.0 && expl[2] < expl[1] / 2.0,
            "{expl:?}"
        );
        assert!(expl[2] < 0.1, "{expl:?}");
        if let Some(p) = pruning {
            assert!(solver.stats.pruned > 0);
            assert!(solver.min_regret(p.scale) >= p.floor - 1e-9);
        }
    }
}

#[test]
fn kuhn3_nash_conv_declines() {
    let game = Kuhn::new(3);
    let (tree, s) = full(&game, Weighting::Linear, 2_000);
    assert!(tree.nash_conv(&s) < 0.01);
    let mut solver = Mccfr::new(&game, None, 5);
    solver.run(200_000);
    assert!(tree.nash_conv(&solver.average_strategy(&tree)) < 0.03);
}

#[test]
fn fixed_seed_is_reproducible() {
    let game = Leduc::new();
    let tree = Tree::build(&game);
    let run = |seed| {
        let mut solver = Mccfr::new(&game, Some(Pruning::default()), seed);
        solver.run(5_000);
        let bits: Vec<u64> = solver
            .average_strategy(&tree)
            .iter()
            .map(|x| x.to_bits())
            .collect();
        (bits, solver.stats.nodes, solver.stats.pruned)
    };
    assert_eq!(run(11), run(11));
    assert_ne!(run(11).0, run(12).0);
}

/// До первого собственного хода вес средней стратегии обязан зависеть только от
/// раздачи, а не от частоты ходов соперников и не от отсечения.
fn check_average_weights<G: Game>(game: &G, pruning: Option<Pruning>, cards: f64, first: &[&str]) {
    let tree = Tree::build(game);
    let iters = 200_000u64;
    let mut solver = Mccfr::new(game, pruning, 9);
    solver.run(iters);
    let expected = (iters * (iters + 1) / 2) as f64 / cards;
    let mut checked = 0;
    for set in &tree.infosets {
        let name = game.describe(set.key);
        if first.contains(&&name[name.find(':').unwrap()..]) {
            close(solver.average_weight(&set.key) / expected, 1.0, 0.04);
            checked += 1;
        }
    }
    assert_eq!(checked, first.len() * cards as usize);
}

#[test]
fn average_weights_do_not_depend_on_others() {
    let eager = Pruning {
        scale: Scale::Constant,
        threshold: -30.0 / 26.0,
        floor: -31.0 / 26.0,
        ..Pruning::default()
    };
    let first3 = [":", ":p", ":b", ":pp", ":pb", ":bp", ":bb"];
    check_average_weights(&Kuhn::new(3), None, 4.0, &first3);
    check_average_weights(&Leduc::suit_isomorphic(), None, 3.0, &[":", ":c", ":r"]);
    check_average_weights(
        &Leduc::suit_isomorphic(),
        Some(eager),
        3.0,
        &[":", ":c", ":r"],
    );
}
