//! One number per (street, bucket, decision, action), shared by all threads.
//!
//! Threads read and write with relaxed atomics and no locks. Two threads that
//! touch the same number at the same moment can lose one of the updates; no
//! other damage is possible. One thread never loses anything.
//!
//! Every number is an 8-byte float. Four bytes are not enough: iteration `t` adds
//! about `t` to a sum of about `n * t / 2` after `n` visits, that is a share of
//! `2 / n`. A 4-byte float keeps 24 bits, so after some millions of visits the
//! additions of rare actions are rounded away for good. On the small game the
//! exploitability then stopped falling after 3e8 iterations and rose again. With
//! 53 bits this would take more than 1e15 visits.

use crate::cards::STREETS;
use crate::tree::Tree;
use pz_engine::Street;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Where the block of a bucket begins; the streets follow each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    stride: [usize; 4],
    cells: [usize; 4],
    start: [usize; 4],
}

impl Layout {
    pub fn new(tree: &Tree, buckets: impl Fn(Street) -> usize) -> Layout {
        let stride = tree.stride().map(|x| x as usize);
        let cells: [usize; 4] = std::array::from_fn(|s| stride[s] * buckets(STREETS[s]));
        Layout {
            stride,
            cells,
            start: std::array::from_fn(|s| cells[..s].iter().sum()),
        }
    }

    #[inline]
    pub fn block(&self, street: usize, bucket: u32) -> usize {
        self.start[street] + bucket as usize * self.stride[street]
    }

    pub fn cells(&self) -> [usize; 4] {
        self.cells
    }

    /// Bytes of one table.
    pub fn bytes(&self) -> usize {
        self.cells.iter().sum::<usize>() * 8
    }
}

pub struct Table(Vec<AtomicU64>);

impl Table {
    pub fn zeros(layout: &Layout) -> Table {
        let n = layout.cells.iter().sum();
        Table((0..n).map(|_| AtomicU64::new(0)).collect())
    }

    #[inline]
    pub fn read(&self, at: usize, out: &mut [f32]) {
        let n = out.len();
        for (o, c) in out.iter_mut().zip(&self.0[at..at + n]) {
            *o = f64::from_bits(c.load(Relaxed)) as f32;
        }
    }

    #[inline]
    pub fn add(&self, at: usize, x: &[f32]) {
        for (x, c) in x.iter().zip(&self.0[at..at + x.len()]) {
            let sum = f64::from_bits(c.load(Relaxed)) + *x as f64;
            c.store(sum.to_bits(), Relaxed);
        }
    }

    /// The table as little-endian bytes, in pieces.
    pub fn write(&self, mut out: impl FnMut(&[u8]) -> std::io::Result<()>) -> std::io::Result<()> {
        let mut buf = Vec::with_capacity(PIECE * 8);
        for part in self.0.chunks(PIECE) {
            buf.clear();
            buf.extend(part.iter().flat_map(|c| c.load(Relaxed).to_le_bytes()));
            out(&buf)?;
        }
        Ok(())
    }

    /// Fills the table from the bytes that `write` gave.
    pub fn read_from(
        &mut self,
        mut fill: impl FnMut(&mut [u8]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let mut buf = vec![0; PIECE * 8];
        for part in self.0.chunks_mut(PIECE) {
            let b = &mut buf[..part.len() * 8];
            fill(b)?;
            for (c, b) in part.iter_mut().zip(b.as_chunks::<8>().0) {
                *c.get_mut() = u64::from_le_bytes(*b);
            }
        }
        Ok(())
    }
}

/// Numbers handled at once when a table is saved or loaded.
const PIECE: usize = 1 << 17;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::Setup;

    /// One decision per street, visited every 100th iteration up to 1.5e9 with
    /// weight `t`: an action of probability 0.01 must keep its share.
    #[test]
    fn small_additions_survive_long_training() {
        let layout = Layout::new(&Setup::short().tree().unwrap(), |_| 2);
        let table = Table::zeros(&layout);
        for s in 0..4 {
            let at = layout.block(s, 1);
            let (mut rare, mut all) = (0.0, 0.0);
            for t in (100..=1_500_000_000u64).step_by(100) {
                let w = t as f32;
                let x = [w * 0.99, w * 0.01];
                table.add(at, &x);
                rare += x[1] as f64;
                all += x[0] as f64 + x[1] as f64;
            }
            let mut sum = [0.0; 2];
            table.read(at, &mut sum);
            let share = sum[1] as f64 / (sum[0] as f64 + sum[1] as f64);
            assert!(
                (share / (rare / all) - 1.0).abs() < 1e-6,
                "street {s}: {share}"
            );
            assert!((share - 0.01).abs() < 1e-8, "street {s}: {share}");
        }
    }
}
