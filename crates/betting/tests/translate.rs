//! Conditions 3, 4, 5 and 7: translation of bets, clairvoyance game,
//! legality in real hands, repeatability.

use pz_betting::abstraction::{pot_fraction, raise_to_of, size_amount};
use pz_betting::sim::{config_100bb, legality, random_opponent_action, translate_sim, Opponents};
use pz_betting::translate::{passive, unit};
use pz_betting::{anchors, phm_lower, to_real, translate_dist, AbsNode, BetConfig, Size, Sync};
use pz_engine::{Action, Config, Rng, State};

fn hands() -> u64 {
    if cfg!(debug_assertions) {
        20_000
    } else {
        200_000
    }
}

const GRID: usize = 10_000;

/// Call frequency of the defender in the clairvoyance game after the bet is
/// translated: the defender calls a bet of `s` pots with probability
/// `1/(1+s)`.
fn call_freq(dist: &[(f64, f64)]) -> f64 {
    dist.iter().map(|&(p, s)| p / (1.0 + s)).sum()
}

/// Neighbouring pot fractions of every size list of both configs, all-in
/// left out (checked in nodes below).
fn config_pairs() -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for cfg in [BetConfig::heads_up_100bb(), BetConfig::six_max_100bb()] {
        for lists in cfg.multi.iter().chain(cfg.heads_up.iter()) {
            for sizes in &lists.by_depth {
                let mut f: Vec<f64> = sizes
                    .iter()
                    .filter_map(|s| match *s {
                        Size::PotFrac { num, den } => Some(num as f64 / den as f64),
                        Size::BbTo { .. } => None,
                    })
                    .collect();
                f.sort_by(|a, b| a.partial_cmp(b).unwrap());
                out.extend(f.windows(2).map(|w| (w[0], w[1])));
            }
        }
    }
    out
}

fn check_pair(a: f64, b: f64) -> f64 {
    assert!(a < b);
    assert_eq!(phm_lower(a, b, a), 1.0, "f(A) = 1 for {a} {b}");
    assert_eq!(phm_lower(a, b, b), 0.0, "f(B) = 0 for {a} {b}");
    let mut worst: f64 = 0.0;
    let mut prev = f64::INFINITY;
    for i in 0..=GRID {
        let x = (a + (b - a) * i as f64 / GRID as f64).min(b);
        let f = phm_lower(a, b, x);
        assert!((0.0..=1.0).contains(&f));
        assert!(f <= prev, "not monotone at {x} between {a} and {b}");
        prev = f;
        let err = (call_freq(&[(f, a), (1.0 - f, b)]) - 1.0 / (1.0 + x)).abs();
        worst = worst.max(err);
    }
    assert!(worst < 1e-9, "error {worst} between {a} and {b}");
    worst
}

#[test]
fn clairvoyance_on_config_sizes() {
    let pairs = config_pairs();
    assert!(pairs.len() > 20);
    let worst = pairs
        .iter()
        .map(|&(a, b)| check_pair(a, b))
        .fold(0.0, f64::max);
    eprintln!("{} pairs, worst error {worst:e}", pairs.len());
}

/// Nodes met on random walks, with at least two raise sizes.
fn sample_nodes(players: usize, cfg: &BetConfig, count: usize, seed: u64) -> Vec<AbsNode> {
    let mut rng = Rng::new(seed);
    let start = State::new(&config_100bb(players));
    let mut out = Vec::new();
    while out.len() < count {
        let mut n = AbsNode::new(start);
        while !n.is_terminal() {
            let acts = n.actions(cfg);
            if acts
                .iter()
                .filter(|&&a| raise_to_of(&n.state, a).is_some())
                .count()
                >= 2
                && rng.below(4) == 0
            {
                out.push(n);
            }
            let a = acts[rng.below(acts.len() as u32) as usize];
            n.apply(a).unwrap();
        }
    }
    out.truncate(count);
    out
}

/// Clairvoyance check on real nodes: every neighbouring pair of abstract
/// raises, all-in included. Twice: with the exact grid value of `x` and with
/// the real bet rounded to chips and translated by `translate_dist`.
#[test]
fn clairvoyance_in_nodes() {
    let per_game = if cfg!(debug_assertions) { 20 } else { 200 };
    let mut pairs = 0;
    let mut worst: f64 = 0.0;
    for (players, cfg) in [
        (2, BetConfig::heads_up_100bb()),
        (6, BetConfig::six_max_100bb()),
    ] {
        for node in sample_nodes(players, &cfg, per_game, 5) {
            let s = node.state;
            let legal = s.legal_actions().unwrap();
            let base = s.pot_total() as f64 + legal.to_call as f64;
            let sizes: Vec<(Action, f64)> = node
                .actions(&cfg)
                .into_iter()
                .filter_map(|a| raise_to_of(&s, a).map(|t| (a, pot_fraction(&s, t))))
                .collect();
            for w in sizes.windows(2) {
                let (a, b) = (w[0].1, w[1].1);
                worst = worst.max(check_pair(a, b));
                pairs += 1;
                for i in 0..=GRID {
                    let x = a + (b - a) * i as f64 / GRID as f64;
                    let to = (s.current_bet() as f64 + x * base).round() as u32;
                    let xr = pot_fraction(&s, to);
                    let d = translate_dist(&s, Action::RaiseTo(to), &node, &cfg);
                    let mut dist = Vec::new();
                    let mut total = 0.0;
                    for (act, p) in d.entries() {
                        let f = sizes
                            .iter()
                            .find(|z| z.0 == act)
                            .expect("translated to a raise")
                            .1;
                        dist.push((p, f));
                        total += p;
                    }
                    assert!((total - 1.0).abs() < 1e-12);
                    let err = (call_freq(&dist) - 1.0 / (1.0 + xr)).abs();
                    assert!(err < 1e-9, "error {err} at {to} in {s:?}");
                    worst = worst.max(err);
                }
            }
        }
    }
    eprintln!("{pairs} pairs in nodes, worst error {worst:e}");
}

/// Condition 3: a bet equal to a size of the set maps to it with
/// probability 1, in the same state and by the pot fraction in another one.
#[test]
fn exact_size_maps_with_probability_one() {
    for (players, cfg) in [
        (2, BetConfig::heads_up_100bb()),
        (6, BetConfig::six_max_100bb()),
    ] {
        let n_nodes = if cfg!(debug_assertions) { 300 } else { 3000 };
        for node in sample_nodes(players, &cfg, n_nodes, 9) {
            for a in node.actions(&cfg) {
                let d = translate_dist(&node.state, a, &node, &cfg);
                assert_eq!(d.first, (a, 1.0), "{a:?} in {:?}", node.state);
                assert!(d.second.is_none());
            }
        }
    }
    // Different real hand: the open was 260 instead of 250, so the flop pot is
    // 520 against 500. A real bet of 260 is exactly 1/2 of the real pot.
    let cfg = BetConfig::heads_up_100bb();
    let start = State::new(&config_100bb(2));
    let mut abs = AbsNode::new(start);
    abs.apply(Action::RaiseTo(250)).unwrap();
    abs.apply(Action::Call).unwrap();
    let mut real = start;
    real.apply(Action::RaiseTo(260)).unwrap();
    real.apply(Action::Call).unwrap();
    assert_eq!(real.pot_total(), 520);
    let d = translate_dist(&real, Action::RaiseTo(260), &abs, &cfg);
    assert_eq!(d.first, (Action::RaiseTo(250), 1.0));
    assert!(d.second.is_none());
}

#[test]
fn passive_and_out_of_range_bets() {
    let cfg = BetConfig::heads_up_100bb();
    let start = State::new(&config_100bb(2));
    // Limped pot, flop: no bet to call in the abstract node.
    let mut abs = AbsNode::new(start);
    abs.apply(Action::Call).unwrap();
    abs.apply(Action::Check).unwrap();
    // Real hand: same, but a bet is faced after the opponent bet.
    let mut real = abs.state;
    real.apply(Action::RaiseTo(150)).unwrap();
    // Fold with nothing to call in the abstract node becomes check.
    let mut abs2 = abs;
    abs2.apply(Action::Check).unwrap();
    assert_eq!(
        translate_dist(&real, Action::Fold, &abs2, &cfg).first.0,
        Action::Check
    );
    assert_eq!(
        translate_dist(&real, Action::Call, &abs2, &cfg).first.0,
        Action::Check
    );
    assert_eq!(passive(&real, true), Action::Fold);
    // A bet below the smallest size maps to the smallest (min bet 100 into 200).
    let d = translate_dist(&abs.state, Action::RaiseTo(100), &abs, &cfg);
    assert_eq!(d.first, (Action::RaiseTo(100), 1.0));
    // Real all-in maps to all-in.
    let d = translate_dist(&abs.state, Action::AllIn, &abs, &cfg);
    assert_eq!(d.first, (Action::AllIn, 1.0));
    // A bet just below all-in: between the largest size (400) and all-in.
    let d = translate_dist(&abs.state, Action::RaiseTo(9000), &abs, &cfg);
    assert_eq!(d.first.0, Action::RaiseTo(400));
    assert_eq!(d.second.unwrap().0, Action::AllIn);
}

#[test]
fn sampling_matches_probabilities() {
    let cfg = BetConfig::heads_up_100bb();
    let start = State::new(&config_100bb(2));
    let mut abs = AbsNode::new(start);
    abs.apply(Action::Call).unwrap();
    abs.apply(Action::Check).unwrap();
    // 175 into 200: between 150 (3/4) and 200 (1).
    let d = translate_dist(&abs.state, Action::RaiseTo(175), &abs, &cfg);
    let (lo, p) = d.first;
    assert_eq!(lo, Action::RaiseTo(150));
    let mut rng = Rng::new(3);
    let n = 200_000;
    let hits = (0..n).filter(|_| d.sample(&mut rng) == lo).count() as f64;
    let sd = (p * (1.0 - p) / n as f64).sqrt();
    assert!(((hits / n as f64) - p).abs() < 5.0 * sd, "{hits} vs {p}");
    let u: f64 = (0..1000).map(|_| unit(&mut rng)).fold(0.0, f64::max);
    assert!(u < 1.0);
}

#[test]
fn to_real_is_identity_on_the_same_state() {
    for (players, cfg) in [
        (2, BetConfig::heads_up_100bb()),
        (6, BetConfig::six_max_100bb()),
    ] {
        for node in sample_nodes(players, &cfg, 500, 21) {
            for a in node.actions(&cfg) {
                assert_eq!(to_real(a, &node, &node.state), a);
            }
        }
    }
}

/// Condition 5 on fewer hands; the full run is the `translate_sim` binary.
#[test]
fn real_hands_six_max() {
    let st = translate_sim(6, &BetConfig::six_max_100bb(), hands(), 31);
    assert_eq!(st.refused_abstract, 0, "{st:?}");
    assert_eq!(st.refused_bot_real, 0, "{st:?}");
    assert_eq!(st.refused_opponent_real, 0, "{st:?}");
    assert!(st.off_tree_raises > 1000);
    assert_eq!(st.diverged_without_asym_all_in, 0, "{st:?}");
    assert!(st.sized_raises > 1000 && st.real_all_ins > 1000, "{st:?}");
    assert_eq!(st.sized_not_certain, 0, "{st:?}");
    assert_eq!(st.real_all_in_not_all_in, 0, "{st:?}");
}

#[test]
fn real_hands_heads_up() {
    let st = translate_sim(2, &BetConfig::heads_up_100bb(), hands(), 32);
    assert_eq!(st.refused_abstract, 0, "{st:?}");
    assert_eq!(st.refused_bot_real, 0, "{st:?}");
    assert_eq!(st.refused_opponent_real, 0, "{st:?}");
    assert!(st.off_tree_raises > 1000);
    assert_eq!(st.diverged_without_asym_all_in, 0, "{st:?}");
    assert!(st.sized_raises > 1000 && st.real_all_ins > 1000, "{st:?}");
    assert_eq!(st.sized_not_certain, 0, "{st:?}");
    assert_eq!(st.real_all_in_not_all_in, 0, "{st:?}");
}

/// Condition 7: same seed, same numbers; another seed, other numbers.
#[test]
fn same_seed_same_result() {
    let n = hands() / 4;
    for (players, cfg) in [
        (2, BetConfig::heads_up_100bb()),
        (6, BetConfig::six_max_100bb()),
    ] {
        let a = translate_sim(players, &cfg, n, 77);
        let b = translate_sim(players, &cfg, n, 77);
        let c = translate_sim(players, &cfg, n, 78);
        assert_eq!(a, b);
        assert_ne!(a.digest, c.digest);
        assert_eq!(legality(players, &cfg, n, 5), legality(players, &cfg, n, 5));
    }
}

/// The bot's raise keeps its pot fraction in a real hand with another pot.
#[test]
fn to_real_scales_by_the_real_pot() {
    let start = State::new(&config_100bb(2));
    let mut abs = AbsNode::new(start);
    abs.apply(Action::RaiseTo(250)).unwrap();
    abs.apply(Action::Call).unwrap();
    let mut real = start;
    real.apply(Action::RaiseTo(260)).unwrap();
    real.apply(Action::Call).unwrap();
    // 1/2 pot: 250 of 500 in the tree, 260 of 520 in the real hand.
    assert_eq!(
        to_real(Action::RaiseTo(250), &abs, &real),
        Action::RaiseTo(260)
    );
    // Pot-sized: 500 -> 520.
    assert_eq!(
        to_real(Action::RaiseTo(500), &abs, &real),
        Action::RaiseTo(520)
    );
    assert_eq!(to_real(Action::AllIn, &abs, &real), Action::AllIn);
    assert_eq!(to_real(Action::Check, &abs, &real), Action::Check);
    assert_eq!(to_real(Action::Fold, &abs, &real), Action::Check);
}

/// Independent check of the divergence flag: while `Sync` reports no
/// divergence, both states have the same player to act, street and phase.
/// Also with unequal stacks (20-200 bb), where the player to act can differ
/// while street and phase are the same; there every divergence still comes
/// after an all-in in at least one of the two states.
#[test]
fn sync_reports_every_mismatch() {
    for (players, cfg) in [
        (2, BetConfig::heads_up_100bb()),
        (6, BetConfig::six_max_100bb()),
    ] {
        for unequal in [false, true] {
            let mut rng = Rng::new(41);
            let (mut diverged, mut no_asym) = (0u64, 0u64);
            for h in 0..hands() / 4 {
                let stacks: Vec<u32> = (0..players)
                    .map(|_| {
                        if unequal {
                            2000 + rng.below(18_001)
                        } else {
                            10_000
                        }
                    })
                    .collect();
                let start = State::new(&Config::new(&stacks, 50, 100).unwrap());
                let bot = (h % players as u64) as usize;
                let mut sync = Sync::new(start);
                while let Some(p) = sync.real.to_act() {
                    if !sync.diverged() {
                        let (r, a) = (&sync.real, &sync.abs.state);
                        assert_eq!(r.to_act(), a.to_act());
                        assert_eq!(r.street(), a.street());
                        assert_eq!(r.phase(), a.phase());
                    }
                    if p == bot && !sync.diverged() {
                        let acts = sync.abs.actions(&cfg);
                        sync.act(acts[rng.below(acts.len() as u32) as usize])
                            .unwrap();
                    } else if p == bot {
                        sync.act_passive().unwrap();
                    } else {
                        let (a, _) = random_opponent_action(
                            &sync.real,
                            &sync.abs,
                            &cfg,
                            Opponents::AGGRESSIVE,
                            &mut rng,
                        );
                        sync.observe(a, &cfg, &mut rng).unwrap();
                    }
                }
                match sync.divergence {
                    None => {
                        assert_eq!(sync.real.phase(), sync.abs.state.phase());
                        assert_eq!(sync.real.street(), sync.abs.state.street());
                    }
                    Some(d) => {
                        diverged += 1;
                        no_asym += !d.after_asymmetric_all_in as u64;
                        assert!(d.after_any_all_in, "{d:?}");
                        if !unequal {
                            assert!(d.after_asymmetric_all_in, "{d:?}");
                        }
                    }
                }
            }
            eprintln!(
                "{} unequal={unequal}: diverged {diverged}, of them without an asymmetric all-in before {no_asym}",
                cfg.name
            );
            assert!(diverged > 0);
        }
    }
}

/// Pairs (real hand, abstract node) before the divergence where an opponent
/// is to act and both states allow a raise. The real hands are played with
/// random opponents (off-tree sizes) and the bot taking random actions of the
/// tree, so the real pot differs from the pot of the tree. `unequal`: stacks
/// 20-200 bb instead of 100 bb.
fn real_pairs(
    players: usize,
    cfg: &BetConfig,
    hands: u64,
    unequal: bool,
    seed: u64,
) -> Vec<(State, AbsNode)> {
    let mut rng = Rng::new(seed);
    let mut out = Vec::new();
    for h in 0..hands {
        let stacks: Vec<u32> = (0..players)
            .map(|_| {
                if unequal {
                    2000 + rng.below(18_001)
                } else {
                    10_000
                }
            })
            .collect();
        let start = State::new(&Config::new(&stacks, 50, 100).unwrap());
        let bot = (h % players as u64) as usize;
        let mut sync = Sync::new(start);
        while let Some(p) = sync.real.to_act() {
            if sync.diverged() {
                break;
            }
            if p == bot {
                let acts = sync.abs.actions(cfg);
                sync.act(acts[rng.below(acts.len() as u32) as usize])
                    .unwrap();
                continue;
            }
            if anchors(&sync.real, &sync.abs, cfg).is_some() {
                out.push((sync.real, sync.abs));
            }
            let (a, _) =
                random_opponent_action(&sync.real, &sync.abs, cfg, Opponents::AGGRESSIVE, &mut rng);
            sync.observe(a, cfg, &mut rng).unwrap();
        }
    }
    out
}

fn games() -> [(usize, BetConfig); 2] {
    [
        (2, BetConfig::heads_up_100bb()),
        (6, BetConfig::six_max_100bb()),
    ]
}

/// The case of Kirill's report: the tree opened to 250 and was called (flop
/// pot 500), the real hand opened to 300 (flop pot 600). 1/3 and 2/3 of 500
/// round to 167 and 333; the real bets 200 and 400 are exactly 1/3 and 2/3 of
/// 600 and must map to those sizes with probability 1. So must every other
/// size of the list.
#[test]
fn exact_size_in_another_pot_with_rounding() {
    let cfg = BetConfig::heads_up_100bb();
    let start = State::new(&config_100bb(2));
    let mut abs = AbsNode::new(start);
    abs.apply(Action::RaiseTo(250)).unwrap();
    abs.apply(Action::Call).unwrap();
    let mut real = start;
    real.apply(Action::RaiseTo(300)).unwrap();
    real.apply(Action::Call).unwrap();
    assert_eq!((abs.state.pot_total(), real.pot_total()), (500, 600));
    let pairs = [
        (150, 125),   // 1/4
        (200, 167),   // 1/3
        (300, 250),   // 1/2
        (400, 333),   // 2/3
        (450, 375),   // 3/4
        (600, 500),   // 1
        (900, 750),   // 3/2
        (1200, 1000), // 2
    ];
    for (real_to, abs_to) in pairs {
        let d = translate_dist(&real, Action::RaiseTo(real_to), &abs, &cfg);
        assert_eq!(d.first, (Action::RaiseTo(abs_to), 1.0), "{real_to}");
        assert!(d.second.is_none(), "{real_to}: {d:?}");
    }
    // Between 1/3 and 1/2 of the real pot: the pseudo-harmonic mapping with
    // the real fractions 200/600 and 300/600.
    let d = translate_dist(&real, Action::RaiseTo(250), &abs, &cfg);
    let f = phm_lower(1.0 / 3.0, 0.5, 250.0 / 600.0);
    assert_eq!(d.first, (Action::RaiseTo(167), f));
    assert_eq!(d.second, Some((Action::RaiseTo(250), 1.0 - f)));
}

/// Condition 3 in real hands with other pots (and 20-200 bb stacks): every
/// size of the abstract node, computed in the real state by the rules of the
/// tree, maps to its own abstract action with probability 1. When two sizes
/// give the same real amount (both clamped to the real minimum raise) and
/// different abstract actions, it maps to one of them with probability 1.
/// Also condition 5's rule: a real all-in maps to the abstract all-in.
#[test]
fn exact_sizes_in_real_hands_map_with_probability_one() {
    let n = if cfg!(debug_assertions) {
        2_000
    } else {
        20_000
    };
    for (players, cfg) in games() {
        for unequal in [false, true] {
            let (mut checked, mut rounded, mut ties, mut all_ins) = (0u64, 0u64, 0u64, 0u64);
            for (real, abs) in real_pairs(players, &cfg, n, unequal, 51) {
                let rl = real.legal_actions().unwrap();
                let al = abs.state.legal_actions().unwrap();
                let anchors = anchors(&real, &abs, &cfg).unwrap();
                for &size in cfg.sizes(&abs.state, abs.raises_this_street as usize) {
                    let Some(r) = size_amount(size, &real, &rl, cfg.big_blind) else {
                        continue;
                    };
                    let own = match size_amount(size, &abs.state, &al, cfg.big_blind) {
                        Some(t) => Action::RaiseTo(t),
                        None => Action::AllIn,
                    };
                    let d = translate_dist(&real, Action::RaiseTo(r), &abs, &cfg);
                    assert!(d.second.is_none(), "{size:?} {r} {d:?}\n{real:?}\n{abs:?}");
                    assert_eq!(d.first.1, 1.0);
                    let group: Vec<Action> = anchors
                        .iter()
                        .filter(|a| a.real_to == r)
                        .map(|a| a.action)
                        .collect();
                    assert!(group.contains(&own));
                    if group.len() == 1 {
                        assert_eq!(d.first.0, own, "{size:?} {r}\n{real:?}\n{abs:?}");
                    } else {
                        assert!(group.contains(&d.first.0));
                        ties += 1;
                    }
                    let t = raise_to_of(&abs.state, own).unwrap();
                    rounded += ((pot_fraction(&real, r) - pot_fraction(&abs.state, t)).abs() > 1e-9)
                        as u64;
                    checked += 1;
                }
                let d = translate_dist(&real, Action::AllIn, &abs, &cfg);
                assert_eq!(d.first, (Action::AllIn, 1.0), "{real:?}\n{abs:?}");
                assert!(d.second.is_none());
                if real != abs.state {
                    all_ins += 1;
                }
            }
            eprintln!(
                "{} unequal={unequal}: sizes checked {checked}, other pot fraction than in the tree {rounded}, ties {ties}, all-ins in another state {all_ins}",
                cfg.name
            );
            assert!(rounded > n / 10 && all_ins > n / 10, "{rounded} {all_ins}");
        }
    }
}

/// Along the anchors the abstract actions never go down, so the translation
/// is monotone: a larger real bet never maps to a smaller abstract action.
/// Every size list is sorted.
#[test]
fn anchors_are_monotone() {
    for (_, cfg) in games() {
        let lists = cfg.multi.iter().chain(cfg.heads_up.iter());
        let all: Vec<&Vec<Size>> = lists
            .flat_map(|l| l.by_depth.iter())
            .chain(cfg.sb_open.iter())
            .collect();
        for sizes in all {
            let key = |s: &Size| match *s {
                Size::PotFrac { num, den } | Size::BbTo { num, den } => num as f64 / den as f64,
            };
            assert!(
                sizes.windows(2).all(|w| key(&w[0]) < key(&w[1])),
                "{sizes:?}"
            );
        }
    }
    let n = if cfg!(debug_assertions) {
        1_000
    } else {
        10_000
    };
    for (players, cfg) in games() {
        for unequal in [false, true] {
            for (real, abs) in real_pairs(players, &cfg, n, unequal, 52) {
                let a = anchors(&real, &abs, &cfg).unwrap();
                let amount = |x: Action| raise_to_of(&abs.state, x).unwrap();
                assert!(a
                    .windows(2)
                    .all(|w| w[0].real_to <= w[1].real_to
                        && amount(w[0].action) <= amount(w[1].action)));
                assert_eq!(a.last().unwrap().action, Action::AllIn);
                let p = real.to_act().unwrap();
                assert_eq!(
                    a.last().unwrap().real_to,
                    real.street_bet(p) + real.stack(p)
                );
            }
        }
    }
}

/// Condition 4 when the real pot differs from the tree: between neighbouring
/// anchors with different abstract actions, every legal real bet (at most
/// 10 000 per pair, evenly spread) is translated with the pseudo-harmonic
/// mapping of the anchors' pot fractions in the real hand; the clairvoyance
/// call frequency `f/(1+A) + (1-f)/(1+B)` equals `1/(1+x)` with an error
/// below 1e-9; `f` does not grow with `x`; the anchors themselves map with
/// probability 1.
#[test]
fn clairvoyance_in_another_pot() {
    let n = if cfg!(debug_assertions) { 100 } else { 1_000 };
    let (mut worst, mut pairs, mut points): (f64, u64, u64) = (0.0, 0, 0);
    for (players, cfg) in games() {
        for (real, abs) in real_pairs(players, &cfg, n, false, 53) {
            let a = anchors(&real, &abs, &cfg).unwrap();
            for w in a.windows(2) {
                let (lo, hi) = (w[0], w[1]);
                for end in [lo, hi] {
                    let d = translate_dist(&real, Action::RaiseTo(end.real_to), &abs, &cfg);
                    assert!(d.second.is_none());
                }
                if lo.action == hi.action || hi.real_to - lo.real_to < 2 {
                    continue;
                }
                let (fa, fb) = (
                    pot_fraction(&real, lo.real_to),
                    pot_fraction(&real, hi.real_to),
                );
                let span = (hi.real_to - lo.real_to - 1) as u64;
                let steps = span.min(GRID as u64);
                let mut prev = 1.0;
                pairs += 1;
                for i in 1..=steps {
                    let to = lo.real_to + (i * span / steps) as u32;
                    if to <= lo.real_to || to >= hi.real_to {
                        continue;
                    }
                    let x = pot_fraction(&real, to);
                    let d = translate_dist(&real, Action::RaiseTo(to), &abs, &cfg);
                    let (la, f) = d.first;
                    let (ha, g) = d.second.expect("two actions between anchors");
                    assert_eq!((la, ha), (lo.action, hi.action));
                    assert!((f + g - 1.0).abs() < 1e-12);
                    assert!(f <= prev, "not monotone at {to}");
                    prev = f;
                    assert_eq!(f, phm_lower(fa, fb, x));
                    let err = (f / (1.0 + fa) + g / (1.0 + fb) - 1.0 / (1.0 + x)).abs();
                    assert!(err < 1e-9, "error {err} at {to}");
                    worst = worst.max(err);
                    points += 1;
                }
            }
        }
    }
    eprintln!("{pairs} anchor pairs, {points} bets, worst error {worst:e}");
    assert!(pairs > 100);
}

/// `to_real` facing a bet: the fraction of the pot after calling in the tree
/// is applied to the real pot after calling (real `to_call`), rounded half up.
/// Tree: open 250, call; flop bet 250 into 500. Real: open 300, call; flop bet
/// 311 into 600. The bot (small blind) raises.
#[test]
fn to_real_facing_a_bet() {
    let start = State::new(&config_100bb(2));
    let mut abs = AbsNode::new(start);
    for a in [Action::RaiseTo(250), Action::Call, Action::RaiseTo(250)] {
        abs.apply(a).unwrap();
    }
    let mut real = start;
    for a in [Action::RaiseTo(300), Action::Call, Action::RaiseTo(311)] {
        real.apply(a).unwrap();
    }
    // Tree: pot 750, to call 250, pot after calling 1000. Real: pot 911, to
    // call 311, pot after calling 1222.
    assert_eq!(abs.state.legal_actions().unwrap().to_call, 250);
    assert_eq!(real.legal_actions().unwrap().to_call, 311);
    let cfg = BetConfig::heads_up_100bb();
    assert_eq!(
        abs.actions(&cfg),
        vec![
            Action::Fold,
            Action::Call,
            Action::RaiseTo(750),
            Action::RaiseTo(1000),
            Action::RaiseTo(1250),
            Action::RaiseTo(2250),
            Action::AllIn
        ]
    );
    // 1/2: 311 + 611 = 922. 3/4: 311 + 916.5 rounded up = 1228 (down: 1227).
    // 1: 311 + 1222 = 1533. 2: 311 + 2444 = 2755.
    for (t, want) in [(750, 922), (1000, 1228), (1250, 1533), (2250, 2755)] {
        assert_eq!(
            to_real(Action::RaiseTo(t), &abs, &real),
            Action::RaiseTo(want),
            "{t}"
        );
    }
    assert_eq!(to_real(Action::AllIn, &abs, &real), Action::AllIn);
    assert_eq!(to_real(Action::Call, &abs, &real), Action::Call);
    assert_eq!(to_real(Action::Fold, &abs, &real), Action::Fold);
}

/// Several sizes give the same real amount: the real pot (limped, 200) is
/// much smaller than the tree's (open 500, call: 1000), so 1/4, 1/3 and 1/2
/// all clamp to the real minimum bet 100, while the tree has 250, 333 and 500.
/// The real bet of 100 is 1/2 of the real pot and maps with probability 1 to
/// the abstract action nearest by pot fraction: 500 (1/2 of 1000).
#[test]
fn tied_sizes_take_the_nearest_fraction() {
    let cfg = BetConfig::heads_up_100bb();
    let start = State::new(&config_100bb(2));
    let mut abs = AbsNode::new(start);
    abs.apply(Action::RaiseTo(500)).unwrap();
    abs.apply(Action::Call).unwrap();
    let mut real = start;
    real.apply(Action::Call).unwrap();
    real.apply(Action::Check).unwrap();
    let a = anchors(&real, &abs, &cfg).unwrap();
    let at_min: Vec<Action> = a
        .iter()
        .filter(|x| x.real_to == 100)
        .map(|x| x.action)
        .collect();
    assert_eq!(
        at_min,
        vec![
            Action::RaiseTo(250),
            Action::RaiseTo(333),
            Action::RaiseTo(500)
        ]
    );
    let d = translate_dist(&real, Action::RaiseTo(100), &abs, &cfg);
    assert_eq!(d.first, (Action::RaiseTo(500), 1.0));
    assert!(d.second.is_none());
    // 133 = round(2/3 * 200) is the 2/3 size: abstract 667.
    let d = translate_dist(&real, Action::RaiseTo(133), &abs, &cfg);
    assert_eq!(d.first, (Action::RaiseTo(667), 1.0));
    // Between 100 and 133: pseudo-harmonic between 500 (largest of the tied
    // group) and 667.
    let d = translate_dist(&real, Action::RaiseTo(120), &abs, &cfg);
    assert_eq!(d.first.0, Action::RaiseTo(500));
    assert_eq!(d.second.unwrap().0, Action::RaiseTo(667));
}
