//! Builds the bucket tables. A finished street is kept: if the run is stopped,
//! the next one with the same parameters continues from the missing streets.

use pz_abstraction::builder::{build_street, feature_kind, river_groups, Params};
use pz_abstraction::table::{file_name, Table};
use pz_abstraction::util::{default_threads, peak_rss_mib, Args};
use pz_engine::Street;
use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a = Args::parse(&[
        "out", "buckets", "seed", "points", "iter", "threads", "force",
    ])?;
    let d = Params::default();
    let p = Params {
        buckets: a.get("buckets", d.buckets)?,
        seed: a.get("seed", d.seed)?,
        points: a.get("points", d.points)?,
        max_iter: a.get("iter", d.max_iter)?,
        threads: a.get("threads", default_threads())?,
    };
    let force: bool = a.get("force", false)?;
    let out = PathBuf::from(a.text("out").ok_or("--out DIR is required")?);
    if !(1..=254).contains(&p.buckets) || p.points < 100 * p.buckets || p.max_iter == 0 {
        return Err(
            "need 1..=254 buckets, at least 100 points per bucket and one iteration".into(),
        );
    }
    std::fs::create_dir_all(&out)?;
    println!("{p:?}, out {}", out.display());
    let start = Instant::now();
    let mut groups = None;
    for street in [Street::River, Street::Turn, Street::Flop] {
        let path = out.join(file_name(street));
        if let (false, Ok(t)) = (force, Table::load(&path)) {
            let m = t.meta();
            // The number of points is rounded up to whole boards.
            let same = m.points >= p.points as u64 && m.points < p.points as u64 * 5 / 4;
            if m.feature == feature_kind(street)
                && m.seed == p.seed
                && m.buckets as usize == p.buckets
                && m.max_iter as usize == p.max_iter
                && same
            {
                println!("{street:?}: already built, skipped");
                continue;
            }
        }
        let t0 = Instant::now();
        let ranges = groups.get_or_insert_with(|| {
            let (g, r) = river_groups(&p);
            println!(
                "opponent groups in {:.1} s, sizes {:?}",
                t0.elapsed().as_secs_f64(),
                (0..8)
                    .map(|x| g.iter().filter(|&&y| y == x).count())
                    .collect::<Vec<_>>()
            );
            r
        });
        let table = build_street(street, ranges, &p);
        table.save(&path)?;
        let mut size = vec![0u32; p.buckets];
        table.data().iter().for_each(|&b| size[b as usize] += 1);
        println!(
            "{street:?}: {} classes, bucket sizes {}..{}, empty {}, {:.1} s, peak memory {:.0} MiB",
            table.data().len(),
            size.iter().min().unwrap(),
            size.iter().max().unwrap(),
            size.iter().filter(|&&s| s == 0).count(),
            t0.elapsed().as_secs_f64(),
            peak_rss_mib().unwrap_or(f64::NAN)
        );
    }
    println!("total {:.1} s", start.elapsed().as_secs_f64());
    Ok(())
}
