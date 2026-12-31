//! Deterministic parallel map on std threads: the work is cut into tasks that
//! do not depend on the thread count, and results come back in task order.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

pub fn map<T: Send>(tasks: usize, threads: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    map_progress(tasks, threads, None, f)
}

/// Same as [`map`]; with a label it reports progress to stderr about every 15 s.
pub fn map_progress<T: Send>(
    tasks: usize,
    threads: usize,
    label: Option<&str>,
    f: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let last = Mutex::new(0u64);
    let mut parts: Vec<(usize, T)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads.clamp(1, tasks.max(1)))
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= tasks {
                            return out;
                        }
                        out.push((i, f(i)));
                        let Some(name) = label else { continue };
                        let secs = start.elapsed().as_secs();
                        let mut l = last.lock().unwrap();
                        if secs >= *l + 15 {
                            *l = secs;
                            let done = (i + 1) as f64 / tasks as f64;
                            let left = secs as f64 * (1.0 - done) / done;
                            eprintln!(
                                "  {name}: {:.0}%, {secs} s, about {left:.0} s left",
                                done * 100.0
                            );
                        }
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("worker panicked"))
            .collect()
    });
    parts.sort_unstable_by_key(|p| p.0);
    parts.into_iter().map(|p| p.1).collect()
}
