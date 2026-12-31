//! Weighted k-means (k-means++ start, Lloyd iterations) with squared Euclidean
//! distance.
//!
//! On vectors of sorted equal-mass quantiles this distance is the squared
//! 2-Wasserstein distance (an earth mover's distance) times the
//! vector length, and the mean vector is the exact barycentre, so every
//! Lloyd step lowers the objective.
//!
//! Results do not depend on the thread count: points are processed in a fixed
//! number of chunks and partial sums are added in chunk order.

use crate::par;
use pz_engine::Rng;

const CHUNKS: usize = 64;

pub struct KMeans {
    dim: usize,
    /// Centroids sorted by mean coordinate, flat.
    centers: Vec<f32>,
    means: Vec<f32>,
    /// Weighted mean squared distance after each iteration.
    pub history: Vec<f64>,
    /// How many times an empty cluster was given a new point.
    pub reseeded: usize,
}

/// Squared distance. The dimension is a multiple of 8; the fixed lane order
/// makes the result independent of how the compiler vectorises it.
#[inline]
fn dist(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 8];
    for (x, y) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for l in 0..8 {
            let d = x[l] - y[l];
            s[l] += d * d;
        }
    }
    (s[0] + s[4]) + (s[1] + s[5]) + ((s[2] + s[6]) + (s[3] + s[7]))
}

fn mean(a: &[f32]) -> f32 {
    (a.iter().map(|&x| x as f64).sum::<f64>() / a.len() as f64) as f32
}

impl KMeans {
    fn new(dim: usize, centers: &[f32]) -> KMeans {
        let mut order: Vec<&[f32]> = centers.chunks(dim).collect();
        order.sort_by(|a, b| mean(a).total_cmp(&mean(b)));
        let centers: Vec<f32> = order.concat();
        let means = centers.chunks(dim).map(mean).collect();
        KMeans {
            dim,
            centers,
            means,
            history: Vec::new(),
            reseeded: 0,
        }
    }

    pub fn k(&self) -> usize {
        self.means.len()
    }

    pub fn center(&self, k: usize) -> &[f32] {
        &self.centers[k * self.dim..(k + 1) * self.dim]
    }

    /// Nearest centroid and squared distance; ties go to the lower number.
    ///
    /// `|a - b|^2 >= dim * (mean a - mean b)^2`, so walking outwards from the
    /// closest mean can stop early on both sides. The 0.1% slack covers
    /// rounding; the answer equals the full scan ([`KMeans::nearest_full`]).
    pub fn nearest(&self, x: &[f32]) -> (usize, f32) {
        let m = mean(x);
        let start = self.means.partition_point(|&c| c < m);
        let mut best = (usize::MAX, f32::INFINITY);
        let bound = |c: usize| {
            let d = self.means[c] - m;
            d * d * self.dim as f32 * 0.999
        };
        let (mut up, mut down) = (start, start);
        loop {
            let hi = if up < self.k() {
                bound(up)
            } else {
                f32::INFINITY
            };
            let lo = if down > 0 {
                bound(down - 1)
            } else {
                f32::INFINITY
            };
            let near = hi.min(lo);
            if near == f32::INFINITY || near > best.1 + 1e-9 {
                return best;
            }
            let c = if hi <= lo {
                up += 1;
                up - 1
            } else {
                down -= 1;
                down
            };
            let d = dist(x, self.center(c));
            if d < best.1 || d == best.1 && c < best.0 {
                best = (c, d);
            }
        }
    }

    /// Reference version of [`KMeans::nearest`]: tries every centroid.
    pub fn nearest_full(&self, x: &[f32]) -> (usize, f32) {
        let mut best = (usize::MAX, f32::INFINITY);
        for c in 0..self.k() {
            let d = dist(x, self.center(c));
            if d < best.1 {
                best = (c, d);
            }
        }
        best
    }
}

/// Fits `k` clusters to `weight.len()` points of `dim` coordinates. If there
/// are fewer than `k` distinct points, some centroids coincide.
pub fn fit(
    data: &[f32],
    weight: &[f32],
    dim: usize,
    k: usize,
    max_iter: usize,
    seed: u64,
    threads: usize,
) -> KMeans {
    let n = weight.len();
    assert!(dim.is_multiple_of(8) && data.len() == n * dim && k > 0 && n >= k);
    let point = |i: usize| &data[i * dim..(i + 1) * dim];
    let size = n.div_ceil(CHUNKS);
    let range = |t: usize| (t * size).min(n)..((t + 1) * size).min(n);
    let mut rng = Rng::new(seed);

    // k-means++: each next centre is drawn with probability ~ weight * dist^2.
    let mut near = vec![f32::INFINITY; n];
    let mut centers = Vec::with_capacity(k * dim);
    for c in 0..k {
        let mass = |i: usize| weight[i] as f64 * if c == 0 { 1.0 } else { near[i] as f64 };
        let sums = par::map(CHUNKS, threads, |t| range(t).map(mass).sum::<f64>());
        let total: f64 = sums.iter().sum();
        let mut x = (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64 * total;
        let mut t = 0;
        while t + 1 < CHUNKS && x >= sums[t] {
            x -= sums[t];
            t += 1;
        }
        let mut pick = range(t).start.min(n - 1);
        for i in range(t) {
            let w = mass(i);
            if w > 0.0 {
                pick = i;
                if x < w {
                    break;
                }
            }
            x -= w;
        }
        centers.extend_from_slice(point(pick));
        let new = point(pick);
        let parts = par::map(CHUNKS, threads, |t| {
            range(t)
                .map(|i| near[i].min(dist(point(i), new)))
                .collect::<Vec<_>>()
        });
        near = parts.concat();
    }

    let mut km = KMeans::new(dim, &centers);
    let total: f64 = weight.iter().map(|&w| w as f64).sum();
    let (mut history, mut reseeded) = (Vec::new(), 0);
    for _ in 0..max_iter {
        let parts = par::map(CHUNKS, threads, |t| {
            let mut sum = vec![0f64; k * dim];
            let mut mass = vec![0f64; k];
            let mut who = Vec::with_capacity(size);
            let mut cost = 0f64;
            for i in range(t) {
                let (c, d) = km.nearest(point(i));
                let w = weight[i] as f64;
                who.push((c as u32, d));
                cost += w * d as f64;
                mass[c] += w;
                for (s, &x) in sum[c * dim..].iter_mut().zip(point(i)) {
                    *s += w * x as f64;
                }
            }
            (sum, mass, who, cost)
        });
        let (mut sum, mut mass, mut cost) = (vec![0f64; k * dim], vec![0f64; k], 0.0);
        let mut far = Vec::with_capacity(n);
        for (s, m, w, c) in parts {
            sum.iter_mut().zip(s).for_each(|(a, b)| *a += b);
            mass.iter_mut().zip(m).for_each(|(a, b)| *a += b);
            far.extend(w);
            cost += c;
        }
        history.push(cost / total);
        let empty: Vec<usize> = (0..k).filter(|&c| mass[c] == 0.0).collect();
        // Stop when an iteration improves the objective by less than 0.02%.
        let slow = matches!(history[..], [.., a, b] if a - b <= a * 2e-4);
        if slow && empty.is_empty() {
            break;
        }
        let mut next: Vec<f32> = (0..k * dim)
            .map(|j| (sum[j] / mass[j / dim].max(1e-300)) as f32)
            .collect();
        if !empty.is_empty() {
            // An empty cluster restarts from the worst represented points.
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by(|&a, &b| far[b].1.total_cmp(&far[a].1).then(a.cmp(&b)));
            let mut used: Vec<&[f32]> = Vec::new();
            let mut it = order.into_iter();
            for &c in &empty {
                let p = it.by_ref().map(point).find(|p| !used.contains(p));
                let p = p.unwrap_or(point(0));
                used.push(p);
                next[c * dim..(c + 1) * dim].copy_from_slice(p);
                reseeded += 1;
            }
        }
        km = KMeans::new(dim, &next);
    }
    KMeans {
        history,
        reseeded,
        ..km
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cloud(n: usize, seed: u64) -> Vec<f32> {
        let mut r = Rng::new(seed);
        (0..n * 8).map(|_| r.below(1000) as f32 / 1000.0).collect()
    }

    #[test]
    fn pruned_search_equals_full_scan() {
        let data = cloud(3000, 1);
        let km = fit(&data, &vec![1.0; 3000], 8, 50, 20, 7, 2);
        for x in cloud(20_000, 2).chunks(8).chain(data.chunks(8)) {
            assert_eq!(km.nearest(x), km.nearest_full(x));
        }
    }

    #[test]
    fn objective_falls_and_threads_do_not_matter() {
        let data = cloud(5000, 3);
        let w: Vec<f32> = (0..5000).map(|i| (i % 5 + 1) as f32).collect();
        let a = fit(&data, &w, 8, 40, 30, 9, 1);
        let b = fit(&data, &w, 8, 40, 30, 9, 3);
        assert_eq!(a.centers, b.centers);
        assert_eq!(a.history, b.history);
        if a.reseeded == 0 {
            assert!(a.history.windows(2).all(|h| h[1] <= h[0] * (1.0 + 1e-6)));
        }
        assert_ne!(a.centers, fit(&data, &w, 8, 40, 30, 10, 1).centers);
    }

    #[test]
    fn survives_empty_clusters() {
        // Three distinct points, five clusters: two must be empty.
        let mut data = Vec::new();
        for i in 0..90 {
            data.extend([(i % 3) as f32; 8]);
        }
        let km = fit(&data, &[1.0; 90], 8, 5, 20, 1, 2);
        assert_eq!(km.k(), 5);
        assert!(km.centers.iter().all(|x| x.is_finite()));
        assert!(km.reseeded > 0);
        assert_eq!(*km.history.last().unwrap(), 0.0);
        // An outlier far away gets its own cluster.
        let mut data = cloud(200, 5);
        data.extend([100.0; 8]);
        let km = fit(&data, &[1.0; 201], 8, 4, 50, 2, 1);
        assert_eq!(km.nearest(&[100.0; 8]).1, 0.0);
    }
}
