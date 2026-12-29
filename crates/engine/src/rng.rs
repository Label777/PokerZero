//! Small deterministic generator (xoshiro256++ seeded through SplitMix64).
//! Not cryptographic: for simulation only. The seed is always explicit.

use crate::card::Card;

#[derive(Clone, Debug)]
pub struct Rng {
    s: [u64; 4],
}

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut z = seed;
        let s = std::array::from_fn(|_| {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^ (x >> 31)
        });
        Rng { s }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let s = &mut self.s;
        let out = s[0].wrapping_add(s[3]).rotate_left(23).wrapping_add(s[0]);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        out
    }

    /// Uniform integer in `0..n` without modulo bias. Panics if `n == 0`.
    #[inline]
    pub fn below(&mut self, n: u32) -> u32 {
        assert!(n > 0);
        let threshold = n.wrapping_neg() % n;
        loop {
            let m = (self.next_u64() >> 32) * n as u64;
            if m as u32 >= threshold {
                return (m >> 32) as u32;
            }
        }
    }

    /// Uniform integer in `lo..=hi`.
    #[inline]
    pub fn range(&mut self, lo: u32, hi: u32) -> u32 {
        debug_assert!(lo <= hi && hi - lo < u32::MAX);
        lo + self.below(hi - lo + 1)
    }

    /// Moves `k` uniformly drawn cards to the front of `deck`. The deck may be
    /// in any order beforehand, so one buffer can be reused between deals.
    #[inline]
    pub fn draw(&mut self, deck: &mut [Card; 52], k: usize) {
        for i in 0..k {
            let j = i + self.below((52 - i) as u32) as usize;
            deck.swap(i, j);
        }
    }
}
