//! Condition 6: size of the abstract tree and memory. The exact numbers of the
//! full trees were taken from `bet_tree --memo` (direct enumeration and the
//! memoised count agree, and the audit checks every node with the engine);
//! the small tree is counted by hand below.

use pz_betting::sim::config_100bb;
use pz_betting::tree::{count_direct, count_memo, node_bytes, StreetCount, TreeCount, GROUPS};
use pz_betting::{AbsNode, BetConfig, StreetSizes};
use pz_engine::{Config, State};

fn sc(nodes: u64, actions: u64, bytes: u64) -> StreetCount {
    StreetCount {
        nodes,
        actions,
        bytes,
    }
}

/// No sizes at all: only fold, check, call and all-in.
fn no_sizes() -> BetConfig {
    let empty = || StreetSizes::new(vec![]);
    BetConfig {
        name: "no_sizes",
        big_blind: 100,
        multi: [empty(), empty(), empty(), empty()],
        heads_up: [empty(), empty(), empty(), empty()],
        sb_open: None,
    }
}

#[test]
fn groups_and_node_bytes() {
    assert_eq!(GROUPS, [169, 200, 200, 200]);
    // Pre-flop: regrets 169 * 4 and average strategy 169 * 4 per action.
    assert_eq!(node_bytes(0, 3), 169 * 3 * 4 + 169 * 3 * 4 + 8);
    for st in 1..4 {
        // After the flop: regrets only, 200 groups.
        assert_eq!(node_bytes(st, 3), 200 * 3 * 4 + 8);
    }
}

/// Heads-up, both stacks 2 bb (200 chips), blinds 50/100, no sizes. Counted by
/// hand. Seat 1 is the small blind and acts first pre-flop; seat 0 (big
/// blind) acts first after the flop.
///
/// Pre-flop, 4 nodes, 9 actions:
/// - SB: fold, call, all-in (min raise to 200 = all-in): 3.
/// - BB after the limp: check, all-in: 2.
/// - SB after the BB's all-in: fold, call: 2.
/// - BB after the SB's all-in: fold, call: 2.
///
/// Each of flop, turn, river after check-check, 4 nodes, 8 actions: BB check
/// or all-in (bet 100 = all-in); SB after the check: check or all-in; SB after
/// the BB's all-in: fold or call; BB after the SB's all-in: fold or call.
///
/// Terminal nodes: pre-flop 5 (SB folds; fold or call of the two all-ins), 4
/// on each later street, 1 showdown after the river checks: 18.
///
/// Bytes: pre-flop 9 * (169 * 4 + 169 * 4) + 4 * 8 = 12 200; each later
/// street 8 * 200 * 4 + 4 * 8 = 6 432; total 31 496.
#[test]
fn small_tree_counted_by_hand() {
    let cfg = no_sizes();
    let root = AbsNode::new(State::new(&Config::new(&[200, 200], 50, 100).unwrap()));
    let mut want = TreeCount {
        street: [
            sc(4, 9, 12_200),
            sc(4, 8, 6_432),
            sc(4, 8, 6_432),
            sc(4, 8, 6_432),
        ],
        terminals: 18,
        max_actions: 3,
        ..Default::default()
    };
    for st in 0..4 {
        want.by_players[st][2] = 4;
        want.bytes_by_players[st][2] = want.street[st].bytes;
    }
    let direct = count_direct(root, &cfg);
    assert_eq!(direct, want);
    assert_eq!(direct.nodes(), 16);
    assert_eq!(direct.actions(), 33);
    assert_eq!(direct.bytes(), 31_496);
    let (memo, distinct) = count_memo(root, &cfg);
    assert_eq!(memo, want);
    assert!(distinct > 0);
}

fn check_full(players: usize, cfg: &BetConfig, street: [StreetCount; 4], bytes: u64) {
    let root = AbsNode::new(State::new(&config_100bb(players)));
    let c = count_direct(root, cfg);
    assert_eq!(c.street, street, "{}", cfg.name);
    assert_eq!(c.bytes(), bytes, "{}", cfg.name);
    assert!(c.bytes() <= 10_000_000_000);
    // Bytes again from nodes and actions by the formula of condition 6.
    for (st, s) in c.street.iter().enumerate() {
        let avg = if st == 0 { 169 } else { 0 };
        assert_eq!(s.bytes, (GROUPS[st] + avg) * 4 * s.actions + 8 * s.nodes);
    }
    for st in 0..4 {
        assert_eq!(c.by_players[st].iter().sum::<u64>(), c.street[st].nodes);
        assert_eq!(
            c.bytes_by_players[st].iter().sum::<u64>(),
            c.street[st].bytes
        );
    }
}

#[test]
fn heads_up_tree_exact() {
    check_full(
        2,
        &BetConfig::heads_up_100bb(),
        [
            sc(1_842, 5_523, 7_481_832),
            sc(42_888, 124_984, 100_330_304),
            sc(430_292, 1_208_780, 970_466_336),
            sc(2_806_004, 7_639_524, 6_134_067_232),
        ],
        7_212_345_704,
    );
}

#[test]
fn six_max_tree_exact() {
    check_full(
        6,
        &BetConfig::six_max_100bb(),
        [
            sc(182_194, 405_429, 549_597_560),
            sc(630_044, 1_476_684, 1_186_387_552),
            sc(1_296_668, 3_043_364, 2_445_064_544),
            sc(2_736_108, 6_461_628, 5_191_191_264),
        ],
        9_372_240_920,
    );
}

/// Memoised count equals direct enumeration. The key of the memo must hold the
/// raise counter: the same engine state can be reached with different counts
/// (the heads-up tree at 100 bb shows it). Release: both full trees; debug:
/// the full heads-up tree and 6-max on 20 bb stacks (the 6-max memo count at
/// 100 bb takes about 14 s in release).
#[test]
fn memo_equals_direct() {
    let six_max_bb = if cfg!(debug_assertions) { 20 } else { 100 };
    for (players, cfg, bb) in [
        (2, BetConfig::heads_up_100bb(), 100),
        (6, BetConfig::six_max_100bb(), six_max_bb),
    ] {
        let root = AbsNode::new(State::new(
            &Config::new(&vec![bb * 100; players], 50, 100).unwrap(),
        ));
        let direct = count_direct(root, &cfg);
        let (memo, distinct) = count_memo(root, &cfg);
        assert_eq!(memo, direct, "{} at {bb} bb", cfg.name);
        assert!((distinct as u64) < direct.nodes());
    }
}
