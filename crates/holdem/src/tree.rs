//! The betting tree, flattened. It knows nothing about cards.
//!
//! Numbers of one (street, bucket) lie together, and inside that block in the
//! order in which the tree is walked. A deal has one bucket per player and
//! street, so a traversal reads a few blocks almost in sequence.

use pz_abstraction::util::mix;
use pz_abstraction::{BetMenu, Node};
use pz_engine::{Action, Config, HandRank, Phase, MAX_PLAYERS};

/// Most actions at one decision (the menu gives at most 17).
pub const MAX_ACTIONS: usize = 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Act {
        /// Children are `first..first + actions`, in menu order.
        first: u32,
        /// Position of the first action inside the block of a bucket.
        local: u32,
        actions: u8,
        seat: u8,
        street: u8,
    },
    /// Somebody folded; the net result of seat 0.
    Fold { seat0: i32 },
    /// The better hand wins this many chips net, a tie pays 0.
    Showdown { stake: i32 },
}

pub struct Tree {
    nodes: Vec<Kind>,
    /// Action that leads to each node (unused for the root).
    via: Vec<Action>,
    /// Decisions and actions per street.
    decisions: [u32; 4],
    stride: [u32; 4],
}

impl Tree {
    /// Two players without dead antes only.
    pub fn build(cfg: &Config, menu: &BetMenu) -> Result<Tree, String> {
        let root = Node::new(cfg);
        if root.state.players() != 2 {
            return Err("the trainer supports exactly two players".into());
        }
        let mut t = Tree {
            nodes: vec![Kind::Fold { seat0: 0 }],
            via: vec![Action::Fold],
            decisions: [0; 4],
            stride: [0; 4],
        };
        t.fill(0, &root, menu)?;
        Ok(t)
    }

    fn fill(&mut self, id: usize, n: &Node, menu: &BetMenu) -> Result<(), String> {
        let s = &n.state;
        self.nodes[id] = match s.phase() {
            Phase::Folded => Kind::Fold {
                seat0: s.payoffs(&[HandRank::NONE; MAX_PLAYERS])[0],
            },
            Phase::Showdown => {
                let result = |a: u32, b: u32| {
                    let mut r = [HandRank::NONE; MAX_PLAYERS];
                    (r[0], r[1]) = (HandRank(a), HandRank(b));
                    s.payoffs(&r)[0]
                };
                let stake = result(2, 1);
                if result(1, 2) != -stake || result(1, 1) != 0 {
                    return Err("the showdown is not symmetric (dead antes?)".into());
                }
                Kind::Showdown { stake }
            }
            Phase::Betting => {
                let list = menu.actions(n);
                let street = s.street() as usize;
                let first = self.nodes.len();
                let local = self.stride[street];
                self.decisions[street] += 1;
                self.stride[street] += list.len() as u32;
                self.nodes
                    .resize(first + list.len(), Kind::Fold { seat0: 0 });
                self.via.extend_from_slice(&list);
                for (i, &a) in list.iter().enumerate() {
                    let mut next = *n;
                    next.apply(a)
                        .map_err(|e| format!("menu action {a:?}: {e}"))?;
                    self.fill(first + i, &next, menu)?;
                }
                Kind::Act {
                    first: u32::try_from(first).map_err(|_| "the tree is too large")?,
                    local,
                    actions: list.len() as u8,
                    seat: s.to_act().expect("betting") as u8,
                    street: street as u8,
                }
            }
        };
        Ok(())
    }

    #[inline]
    pub fn kind(&self, id: u32) -> Kind {
        self.nodes[id as usize]
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Actions of a decision, empty at the end of a hand.
    pub fn actions(&self, id: u32) -> &[Action] {
        match self.kind(id) {
            Kind::Act { first, actions, .. } => {
                &self.via[first as usize..first as usize + actions as usize]
            }
            _ => &[],
        }
    }

    /// Node after action number `i`.
    pub fn child(&self, id: u32, i: usize) -> Option<u32> {
        match self.kind(id) {
            Kind::Act { first, actions, .. } if i < actions as usize => Some(first + i as u32),
            _ => None,
        }
    }

    pub fn decisions(&self) -> [u32; 4] {
        self.decisions
    }

    /// Actions over all decisions of each street.
    pub fn stride(&self) -> [u32; 4] {
        self.stride
    }

    /// Identifies the shape of the tree, bet sizes and payoffs.
    pub fn fingerprint(&self) -> u64 {
        let mut h = 0u64;
        let mut add = |x: u64| h = mix(h ^ x);
        for (k, a) in self.nodes.iter().zip(&self.via) {
            match *k {
                Kind::Act {
                    first,
                    local,
                    actions,
                    seat,
                    street,
                } => {
                    add((first as u64) << 32 | local as u64);
                    add(u32::from_le_bytes([1, actions, seat, street]) as u64);
                }
                Kind::Fold { seat0 } => add(2 << 32 | seat0 as u32 as u64),
                Kind::Showdown { stake } => add(3 << 32 | stake as u32 as u64),
            }
            add(match *a {
                Action::Fold => 0,
                Action::Check => 1,
                Action::Call => 2,
                Action::AllIn => 3,
                Action::RaiseTo(x) => 4 << 32 | x as u64,
            });
        }
        h
    }
}

#[cfg(test)]
mod tests {
    use crate::setup::Setup;
    use crate::tree::Kind;

    /// One chip more in a single payoff changes the fingerprint, whether the
    /// hand ends by a fold or by a showdown.
    #[test]
    fn fingerprint_covers_every_kind_of_payoff() {
        let mut t = Setup::short().tree().unwrap();
        let old = t.fingerprint();
        let (mut folds, mut showdowns) = (0, 0);
        for id in 0..t.nodes.len() {
            let kind = t.nodes[id];
            t.nodes[id] = match kind {
                Kind::Act { .. } => continue,
                Kind::Fold { seat0 } => {
                    folds += 1;
                    Kind::Fold { seat0: seat0 + 1 }
                }
                Kind::Showdown { stake } => {
                    showdowns += 1;
                    Kind::Showdown { stake: stake + 1 }
                }
            };
            assert_ne!(t.fingerprint(), old, "node {id}: {kind:?}");
            t.nodes[id] = kind;
        }
        assert!(folds > 10 && showdowns > 10);
        assert_eq!(t.fingerprint(), old);
    }
}
