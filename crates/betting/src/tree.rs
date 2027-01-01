//! Size of the abstract betting tree and the memory of a table solver on it.
//!
//! Memory, in bytes, as in stage 3 condition 6: for every decision node
//! `groups(street) * actions * 4` (regrets, 4-byte integers), plus pre-flop
//! `169 * actions * 4` (average strategy) and 8 bytes of index per node.

use crate::abstraction::{street_index, AbsNode, BetConfig};
use std::collections::HashMap;

/// Card groups per street: pre-flop, flop, turn, river.
pub const GROUPS: [u64; 4] = [169, 200, 200, 200];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreetCount {
    /// Decision nodes (a player is to act).
    pub nodes: u64,
    /// Sum of the number of actions over those nodes.
    pub actions: u64,
    /// Bytes by the formula above.
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeCount {
    pub street: [StreetCount; 4],
    /// Terminal nodes (fold or showdown).
    pub terminals: u64,
    /// Largest number of actions in one node.
    pub max_actions: u64,
    /// `by_players[street][k]`: decision nodes with `k` players in the hand.
    pub by_players: [[u64; 10]; 4],
    /// `bytes_by_players[street][k]`: bytes of those nodes.
    pub bytes_by_players: [[u64; 10]; 4],
}

impl TreeCount {
    pub fn nodes(&self) -> u64 {
        self.street.iter().map(|s| s.nodes).sum()
    }

    pub fn actions(&self) -> u64 {
        self.street.iter().map(|s| s.actions).sum()
    }

    pub fn bytes(&self) -> u64 {
        self.street.iter().map(|s| s.bytes).sum()
    }

    fn add(&mut self, o: &TreeCount) {
        for i in 0..4 {
            self.street[i].nodes += o.street[i].nodes;
            self.street[i].actions += o.street[i].actions;
            self.street[i].bytes += o.street[i].bytes;
            for k in 0..10 {
                self.by_players[i][k] += o.by_players[i][k];
                self.bytes_by_players[i][k] += o.bytes_by_players[i][k];
            }
        }
        self.terminals += o.terminals;
        self.max_actions = self.max_actions.max(o.max_actions);
    }
}

/// Memory of one node with `actions` actions on street `st`.
pub fn node_bytes(st: usize, actions: u64) -> u64 {
    let mut b = GROUPS[st] * actions * 4 + 8;
    if st == 0 {
        b += 169 * actions * 4;
    }
    b
}

/// Direct enumeration of every node.
pub fn count_direct(root: AbsNode, cfg: &BetConfig) -> TreeCount {
    let mut out = TreeCount::default();
    walk(root, cfg, &mut out);
    out
}

fn walk(node: AbsNode, cfg: &BetConfig, out: &mut TreeCount) {
    if node.is_terminal() {
        out.terminals += 1;
        return;
    }
    let acts = node.actions(cfg);
    let st = street_index(node.state.street());
    let k = acts.len() as u64;
    out.street[st].nodes += 1;
    out.street[st].actions += k;
    out.street[st].bytes += node_bytes(st, k);
    out.max_actions = out.max_actions.max(k);
    let np = node.state.in_hand_mask().count_ones() as usize;
    out.by_players[st][np] += 1;
    out.bytes_by_players[st][np] += node_bytes(st, k);
    for a in acts {
        let mut child = node;
        child
            .apply(a)
            .expect("abstract action refused by the engine");
        walk(child, cfg, out);
    }
}

/// The same count with subtrees remembered by the full state (its `Debug`
/// text) and the raise counter. Returns the count and the number of distinct
/// subtrees.
pub fn count_memo(root: AbsNode, cfg: &BetConfig) -> (TreeCount, usize) {
    let mut memo: HashMap<String, TreeCount> = HashMap::new();
    let c = walk_memo(root, cfg, &mut memo);
    (c, memo.len())
}

fn walk_memo(node: AbsNode, cfg: &BetConfig, memo: &mut HashMap<String, TreeCount>) -> TreeCount {
    let mut out = TreeCount::default();
    if node.is_terminal() {
        out.terminals = 1;
        return out;
    }
    let key = format!("{:?}|{}", node.state, node.raises_this_street);
    if let Some(c) = memo.get(&key) {
        return *c;
    }
    let acts = node.actions(cfg);
    let st = street_index(node.state.street());
    let k = acts.len() as u64;
    out.street[st].nodes = 1;
    out.street[st].actions = k;
    out.street[st].bytes = node_bytes(st, k);
    out.max_actions = k;
    let np = node.state.in_hand_mask().count_ones() as usize;
    out.by_players[st][np] = 1;
    out.bytes_by_players[st][np] = node_bytes(st, k);
    for a in acts {
        let mut child = node;
        child
            .apply(a)
            .expect("abstract action refused by the engine");
        let c = walk_memo(child, cfg, memo);
        out.add(&c);
    }
    memo.insert(key, out);
    out
}
