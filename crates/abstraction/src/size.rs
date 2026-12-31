//! Size of the abstract game: betting sequences times buckets.

use crate::actions::{BetMenu, Node};
use pz_engine::Config;

/// Counts for one street.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreetCount {
    /// Betting sequences where somebody has to act.
    pub decisions: u64,
    /// Sum of the number of actions over those sequences.
    pub actions: u64,
    /// Sequences that end the hand on this street.
    pub ends: u64,
}

/// Walks the whole abstract betting tree. `None` if it has more than `limit`
/// decision points.
pub fn count(cfg: &Config, menu: &BetMenu, limit: u64) -> Option<[StreetCount; 4]> {
    fn walk(n: &Node, menu: &BetMenu, left: &mut u64, out: &mut [StreetCount; 4]) -> Option<()> {
        let c = &mut out[n.state.street() as usize];
        if n.state.is_terminal() {
            c.ends += 1;
            return Some(());
        }
        *left = left.checked_sub(1)?;
        let list = menu.actions(n);
        c.decisions += 1;
        c.actions += list.len() as u64;
        for &a in list.iter() {
            let mut next = *n;
            next.apply(a).expect("the menu gives legal actions");
            walk(&next, menu, left, out)?;
        }
        Some(())
    }
    let mut out = [StreetCount::default(); 4];
    let mut left = limit;
    walk(&Node::new(cfg), menu, &mut left, &mut out)?;
    Some(out)
}

/// Bytes for one regret and one average-strategy number per action of every
/// (betting sequence, bucket).
pub fn bytes(c: &[StreetCount; 4], buckets: [u64; 4], bytes_per_action: u64) -> u64 {
    c.iter()
        .zip(buckets)
        .map(|(c, b)| c.actions * b * bytes_per_action)
        .sum()
}
