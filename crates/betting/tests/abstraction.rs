//! Conditions 1 and 2: legality and distinct amounts; exact sizes.

use pz_betting::sim::{audit_tree, config_100bb, legality};
use pz_betting::{AbsNode, BetConfig};
use pz_engine::{Action, Config, State};

/// Fewer hands in debug builds; the full 1 000 000 runs in `translate_sim`.
fn hands() -> u64 {
    if cfg!(debug_assertions) {
        20_000
    } else {
        200_000
    }
}

fn root(players: usize) -> AbsNode {
    AbsNode::new(State::new(&config_100bb(players)))
}

fn play(node: &mut AbsNode, actions: &[Action]) {
    for &a in actions {
        node.apply(a).unwrap_or_else(|e| panic!("{a:?}: {e}"));
    }
}

fn raises(node: &AbsNode, cfg: &BetConfig) -> Vec<u32> {
    node.actions(cfg)
        .into_iter()
        .filter_map(|a| match a {
            Action::RaiseTo(t) => Some(t),
            _ => None,
        })
        .collect()
}

#[test]
fn random_hands_are_legal_six_max() {
    let st = legality(6, &BetConfig::six_max_100bb(), hands(), 11);
    assert!(st.nodes > hands());
    assert_eq!(st.refused, 0, "{st:?}");
    assert_eq!(st.missing_basic, 0, "{st:?}");
    assert_eq!(st.duplicate_amounts, 0, "{st:?}");
}

#[test]
fn random_hands_are_legal_heads_up() {
    let st = legality(2, &BetConfig::heads_up_100bb(), hands(), 12);
    assert!(st.nodes > hands());
    assert_eq!(st.refused, 0, "{st:?}");
    assert_eq!(st.missing_basic, 0, "{st:?}");
    assert_eq!(st.duplicate_amounts, 0, "{st:?}");
}

/// Every node of the whole tree; in debug on shorter stacks to stay fast.
#[test]
fn whole_tree_is_legal() {
    let bb = if cfg!(debug_assertions) { 15 } else { 100 };
    for (players, cfg) in [
        (2, BetConfig::heads_up_100bb()),
        (6, BetConfig::six_max_100bb()),
    ] {
        let r = AbsNode::new(State::new(
            &Config::new(&vec![bb * 100; players], 50, 100).unwrap(),
        ));
        let st = audit_tree(r, &cfg);
        assert!(st.nodes > 1000, "{st:?}");
        assert_eq!(st.refused, 0, "{st:?}");
        assert_eq!(st.missing_basic, 0, "{st:?}");
        assert_eq!(st.duplicate_amounts, 0, "{st:?}");
    }
}

#[test]
fn heads_up_exact_sizes() {
    let cfg = BetConfig::heads_up_100bb();
    let r = root(2);
    // Small blind (seat 1) opens: 2, 2.25, 2.5, 3, 3.5, 4, 5 bb.
    assert_eq!(r.state.to_act(), Some(1));
    assert_eq!(
        r.actions(&cfg),
        vec![
            Action::Fold,
            Action::Call,
            Action::RaiseTo(200),
            Action::RaiseTo(225),
            Action::RaiseTo(250),
            Action::RaiseTo(300),
            Action::RaiseTo(350),
            Action::RaiseTo(400),
            Action::RaiseTo(500),
            Action::AllIn
        ]
    );
    // 3-bet after an open to 250: pot after calling 500.
    let mut n = r;
    play(&mut n, &[Action::RaiseTo(250)]);
    assert_eq!(raises(&n, &cfg), vec![500, 583, 625, 750, 875, 1000, 1250]);
    // Big blind after a limp: 2.5, 3, 4, 5, 6 bb.
    let mut n = r;
    play(&mut n, &[Action::Call]);
    assert_eq!(n.actions(&cfg)[0], Action::Check);
    assert_eq!(raises(&n, &cfg), vec![250, 300, 400, 500, 600]);
    // Flop of a limped pot (pot 200): 1/4 and 1/3 clamp to the minimum bet 100
    // and merge with 1/2.
    play(&mut n, &[Action::Check]);
    assert_eq!(n.state.street(), pz_engine::Street::Flop);
    assert_eq!(n.raises_this_street, 0);
    assert_eq!(raises(&n, &cfg), vec![100, 133, 150, 200, 300, 400]);
    // Raise counter is reset on the new street: after open, 3-bet, call the
    // flop starts with the first-bet sizes again (pot 1500).
    let mut n = r;
    play(
        &mut n,
        &[Action::RaiseTo(250), Action::RaiseTo(750), Action::Call],
    );
    assert_eq!(n.raises_this_street, 0);
    assert_eq!(
        raises(&n, &cfg),
        vec![375, 500, 750, 1000, 1125, 1500, 2250, 3000]
    );
    // A bet of 750 into 1500 is depth 1: raises 1/2, 3/4, 1, 2 of the pot
    // after calling (3000): 750 + 1500, 750 + 2250, 750 + 3000, 750 + 6000.
    play(&mut n, &[Action::RaiseTo(750)]);
    assert_eq!(n.raises_this_street, 1);
    assert_eq!(raises(&n, &cfg), vec![2250, 3000, 3750, 6750]);
}

#[test]
fn six_max_exact_sizes() {
    let cfg = BetConfig::six_max_100bb();
    let r = root(6);
    assert_eq!(r.state.to_act(), Some(2));
    assert_eq!(
        r.actions(&cfg),
        vec![
            Action::Fold,
            Action::Call,
            Action::RaiseTo(200),
            Action::RaiseTo(300),
            Action::AllIn
        ]
    );
    // Folded to the small blind: 2, 3, 4 bb.
    let mut n = r;
    play(&mut n, &[Action::Fold; 4]);
    assert_eq!(n.state.to_act(), Some(0));
    assert_eq!(raises(&n, &cfg), vec![200, 300, 400]);
    // Open 200, 3-bet in a pot with 6 players: pot after call 550,
    // 3/4 -> 200 + 413, 5/4 -> 200 + 688.
    let mut n = r;
    play(&mut n, &[Action::RaiseTo(200)]);
    assert_eq!(raises(&n, &cfg), vec![613, 888]);
    // 4-bet with 3+ players in the hand: only all-in.
    play(&mut n, &[Action::RaiseTo(613)]);
    assert!(raises(&n, &cfg).is_empty());
    assert_eq!(*n.actions(&cfg).last().unwrap(), Action::AllIn);
    // Heads-up flop in 6-max: open 200, folds, big blind calls; pot 450.
    let mut n = r;
    play(
        &mut n,
        &[
            Action::RaiseTo(200),
            Action::Fold,
            Action::Fold,
            Action::Fold,
            Action::Fold,
            Action::Call,
        ],
    );
    assert_eq!(n.state.street(), pz_engine::Street::Flop);
    assert_eq!(n.state.to_act(), Some(1));
    assert_eq!(raises(&n, &cfg), vec![150, 338]);
    // Three players on the flop: only check and all-in.
    let mut n = r;
    play(
        &mut n,
        &[
            Action::Call,
            Action::Fold,
            Action::Fold,
            Action::Fold,
            Action::Call,
            Action::Check,
        ],
    );
    assert_eq!(n.state.street(), pz_engine::Street::Flop);
    assert_eq!(n.actions(&cfg), vec![Action::Check, Action::AllIn]);
}

#[test]
fn all_in_call_is_a_call_and_no_all_in_without_raise() {
    // Heads-up, big blind has 300: after a raise to 400 calling is all-in.
    let cfg = BetConfig::heads_up_100bb();
    let s = State::new(&Config::new(&[300, 10_000], 50, 100).unwrap());
    let mut n = AbsNode::new(s);
    play(&mut n, &[Action::RaiseTo(400)]);
    assert_eq!(n.actions(&cfg), vec![Action::Fold, Action::Call]);
}
