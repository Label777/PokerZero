//! Random hands for conditions 1, 2 and 5. The tests run them on fewer hands,
//! the `translate_sim` binary on 1 000 000.

use crate::abstraction::{chips_of, AbsNode, BetConfig};
use crate::translate::{translate_dist, Sync};
use pz_engine::{Action, Chips, Config, Rng, State};

/// 100 bb game: stacks 10 000, blinds 50/100, no ante.
pub fn config_100bb(players: usize) -> Config {
    Config::new(&vec![10_000; players], 50, 100).expect("valid config")
}

/// Counts of the walk through the abstract tree (conditions 1 and 2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LegalityStats {
    pub hands: u64,
    pub nodes: u64,
    /// Every action of every visited node was tried on a copy.
    pub actions_tried: u64,
    pub refused: u64,
    /// Engine allows fold / check / call / all-in but the set lacks it.
    pub missing_basic: u64,
    /// Two actions of one node put in the same chips.
    pub duplicate_amounts: u64,
    /// Hash of all chosen actions, to compare runs.
    pub digest: u64,
}

fn mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x0000_0100_0000_01B3).rotate_left(5)
}

fn action_code(a: Action) -> u64 {
    match a {
        Action::Fold => 1,
        Action::Check => 2,
        Action::Call => 3,
        Action::AllIn => 4,
        Action::RaiseTo(t) => 5 + ((t as u64) << 8),
    }
}

/// Checks one node; adds to the counters.
pub fn check_node(node: &AbsNode, cfg: &BetConfig, st: &mut LegalityStats) -> Vec<Action> {
    let acts = node.actions(cfg);
    let legal = node.state.legal_actions().expect("decision node");
    st.nodes += 1;
    let has = |a: Action| acts.contains(&a);
    if legal.can_fold() && !(has(Action::Fold) && has(Action::Call)) {
        st.missing_basic += 1;
    }
    if legal.can_check() && !has(Action::Check) {
        st.missing_basic += 1;
    }
    if legal.raise_to.is_some() && !has(Action::AllIn) {
        st.missing_basic += 1;
    }
    let mut amounts: Vec<Chips> = acts
        .iter()
        .filter(|&&a| a != Action::Fold)
        .map(|&a| chips_of(&node.state, a).unwrap())
        .collect();
    let n = amounts.len();
    amounts.sort_unstable();
    amounts.dedup();
    if amounts.len() != n {
        st.duplicate_amounts += 1;
    }
    for &a in &acts {
        st.actions_tried += 1;
        let mut c = node.state;
        if c.apply(a).is_err() {
            st.refused += 1;
        }
    }
    acts
}

/// Checks every node of the whole abstract tree from `root` (conditions 1
/// and 2 on the full tree instead of random hands).
pub fn audit_tree(root: AbsNode, cfg: &BetConfig) -> LegalityStats {
    fn rec(node: AbsNode, cfg: &BetConfig, st: &mut LegalityStats) {
        if node.is_terminal() {
            return;
        }
        for a in check_node(&node, cfg, st) {
            let mut c = node;
            if c.apply(a).is_ok() {
                rec(c, cfg, st);
            }
        }
    }
    let mut st = LegalityStats::default();
    rec(root, cfg, &mut st);
    st
}

/// Random walks through the abstract tree.
pub fn legality(players: usize, cfg: &BetConfig, hands: u64, seed: u64) -> LegalityStats {
    let mut rng = Rng::new(seed);
    let start = State::new(&config_100bb(players));
    let mut st = LegalityStats::default();
    let mut digest = 0u64;
    for _ in 0..hands {
        st.hands += 1;
        let mut node = AbsNode::new(start);
        while !node.is_terminal() {
            let acts = check_node(&node, cfg, &mut st);
            let a = acts[rng.below(acts.len() as u32) as usize];
            digest = mix(digest, action_code(a));
            if node.apply(a).is_err() {
                break; // already counted as refused
            }
        }
    }
    st.digest = digest;
    st
}

/// Counts of the real-hand simulation (condition 5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimStats {
    pub hands: u64,
    pub opponent_actions: u64,
    pub off_tree_raises: u64,
    pub bot_actions: u64,
    pub passive_after_divergence: u64,
    /// Engine refused an abstract action (translated opponent action or the
    /// bot's choice) in the abstract node.
    pub refused_abstract: u64,
    /// Engine refused the bot's action in the real hand.
    pub refused_bot_real: u64,
    /// Engine refused a random opponent action (a bug of the simulator).
    pub refused_opponent_real: u64,
    pub diverged_hands: u64,
    pub diverged_without_asym_all_in: u64,
    pub diverged_without_any_all_in: u64,
    /// Divergences by the street of the real hand at the divergence.
    pub diverged_by_street: [u64; 4],
    /// Divergences with 3+ players in the real hand at the divergence.
    pub diverged_multiway: u64,
    /// Opponent raises by a size of the set computed in the real state (before
    /// the divergence, the abstract node can raise).
    pub sized_raises: u64,
    /// Of those, translated with a probability below 1 (condition 3).
    pub sized_not_certain: u64,
    /// Real all-ins of opponents before the divergence where the abstract node
    /// can raise.
    pub real_all_ins: u64,
    /// Of those, not translated into the abstract all-in with probability 1.
    pub real_all_in_not_all_in: u64,
    pub digest: u64,
}

/// How often random opponents raise, in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opponents {
    /// Facing a bet: fold 25 %, raise this, call the rest.
    pub raise_facing_bet: u32,
    /// With nothing to call: bet this, check the rest.
    pub bet_unopened: u32,
}

impl Opponents {
    /// The default of `translate_sim`: fold 25 %, call 45 %, raise 30 %;
    /// check 60 %, bet 40 %.
    pub const AGGRESSIVE: Opponents = Opponents {
        raise_facing_bet: 30,
        bet_unopened: 40,
    };
    /// Fold 25 %, call 65 %, raise 10 %; check 85 %, bet 15 %.
    pub const PASSIVE: Opponents = Opponents {
        raise_facing_bet: 10,
        bet_unopened: 15,
    };
}

/// Random legal action of an opponent in the real hand. Raise sizes:
/// log-uniform in the legal range, sometimes a size of the set, sometimes
/// all-in.
pub fn random_opponent_action(
    real: &State,
    abs: &AbsNode,
    cfg: &BetConfig,
    opp: Opponents,
    rng: &mut Rng,
) -> (Action, bool) {
    let legal = real.legal_actions().expect("decision node");
    let r = rng.below(100);
    let want_raise = if legal.can_fold() {
        if r < 25 {
            return (Action::Fold, false);
        }
        r >= 100 - opp.raise_facing_bet
    } else {
        r >= 100 - opp.bet_unopened
    };
    let Some((min, max)) = legal.raise_to.filter(|_| want_raise) else {
        let a = if legal.can_check() {
            Action::Check
        } else {
            Action::Call
        };
        return (a, false);
    };
    let k = rng.below(100);
    if k < 10 {
        return (Action::AllIn, false);
    }
    if k < 40 {
        // A size of the set, computed for the real state with the abstract
        // raise counter.
        let mut probe = *abs;
        probe.state = *real;
        let sized: Vec<Action> = probe
            .actions(cfg)
            .into_iter()
            .filter(|a| matches!(a, Action::RaiseTo(_)))
            .collect();
        if !sized.is_empty() {
            return (sized[rng.below(sized.len() as u32) as usize], false);
        }
    }
    let to = if min == max {
        min
    } else {
        let u = crate::translate::unit(rng);
        let v = (min as f64).ln() + u * ((max as f64).ln() - (min as f64).ln());
        (v.exp().round() as Chips).clamp(min, max)
    };
    (Action::RaiseTo(to), true)
}

/// Simulated hands: `players` seats, one of them (rotating) is the bot.
pub fn translate_sim(players: usize, cfg: &BetConfig, hands: u64, seed: u64) -> SimStats {
    translate_sim_with(players, cfg, hands, seed, Opponents::AGGRESSIVE)
}

/// [`translate_sim`] with another opponent model.
pub fn translate_sim_with(
    players: usize,
    cfg: &BetConfig,
    hands: u64,
    seed: u64,
    opp: Opponents,
) -> SimStats {
    let mut rng = Rng::new(seed);
    let start = State::new(&config_100bb(players));
    let mut st = SimStats::default();
    let mut digest = 0u64;
    for h in 0..hands {
        st.hands += 1;
        let bot = (h % players as u64) as usize;
        let mut sync = Sync::new(start);
        while let Some(p) = sync.real.to_act() {
            if p == bot {
                if sync.diverged() {
                    st.passive_after_divergence += 1;
                    match sync.act_passive() {
                        Ok(a) => digest = mix(digest, action_code(a)),
                        Err(_) => {
                            st.refused_bot_real += 1;
                            break;
                        }
                    }
                    continue;
                }
                let acts = sync.abs.actions(cfg);
                let a = acts[rng.below(acts.len() as u32) as usize];
                st.bot_actions += 1;
                match sync.act(a) {
                    Ok(r) => digest = mix(digest, action_code(r)),
                    Err(crate::translate::SyncError::Abstract(_)) => {
                        st.refused_abstract += 1;
                        break;
                    }
                    Err(crate::translate::SyncError::Real(_)) => {
                        st.refused_bot_real += 1;
                        break;
                    }
                }
            } else {
                let (a, off) = random_opponent_action(&sync.real, &sync.abs, cfg, opp, &mut rng);
                st.opponent_actions += 1;
                let abs_can_raise = !sync.diverged()
                    && sync
                        .abs
                        .state
                        .legal_actions()
                        .is_some_and(|l| l.raise_to.is_some());
                if abs_can_raise && !off && matches!(a, Action::RaiseTo(_) | Action::AllIn) {
                    let d = translate_dist(&sync.real, a, &sync.abs, cfg);
                    if a == Action::AllIn {
                        st.real_all_ins += 1;
                        st.real_all_in_not_all_in += (d.first != (Action::AllIn, 1.0)) as u64;
                    } else {
                        st.sized_raises += 1;
                        st.sized_not_certain += d.second.is_some() as u64;
                    }
                }
                st.off_tree_raises += off as u64;
                digest = mix(digest, action_code(a));
                match sync.observe(a, cfg, &mut rng) {
                    Ok(Some(t)) => digest = mix(digest, action_code(t)),
                    Ok(None) => {}
                    Err(crate::translate::SyncError::Abstract(_)) => {
                        st.refused_abstract += 1;
                        break;
                    }
                    Err(crate::translate::SyncError::Real(_)) => {
                        st.refused_opponent_real += 1;
                        break;
                    }
                }
            }
        }
        if let Some(d) = sync.divergence {
            st.diverged_hands += 1;
            st.diverged_without_asym_all_in += !d.after_asymmetric_all_in as u64;
            st.diverged_without_any_all_in += !d.after_any_all_in as u64;
            st.diverged_by_street[crate::abstraction::street_index(d.real_street)] += 1;
            st.diverged_multiway += (d.real_in_hand >= 3) as u64;
        }
    }
    st.digest = digest;
    st
}
