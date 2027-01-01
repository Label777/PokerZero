//! The training loop: time limits, log, checkpoints, stop file.
//!
//! Nothing outside the computation may end it. A checkpoint that cannot be
//! written is reported and tried again later, while the old one stays; a closed
//! console or a full disk under the log only lose messages.

use crate::cards::Cards;
use crate::checkpoint::beside;
use crate::metrics::{mean_positive_regret, preflop_frequencies, show};
use crate::trainer::Trainer;
use pz_abstraction::util::peak_rss_mib;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const COLUMNS: &str = "iterations\tseconds\titerations_per_s\tnodes_per_s\tpeak_mib\t\
                       regret_bb100_blind\tregret_bb100_button\tbutton_open\tblind_vs_limp";
/// Attempts to write the last checkpoint before giving up.
const LAST_ATTEMPTS: u32 = 20;

pub struct Options {
    pub out: PathBuf,
    pub threads: usize,
    /// Total iterations and minutes of this session, whichever comes first.
    pub iterations: u64,
    pub minutes: f64,
    /// Seconds.
    pub log_every: f64,
    pub save_every: f64,
    /// Pause before a failed save is tried again.
    pub retry: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Limit,
    /// The stop file appeared.
    Stopped,
}

/// Create this file to stop: `bp.pzh.stop` for `bp.pzh`.
pub fn stop_file(out: &Path) -> PathBuf {
    beside(out, ".stop")
}

pub fn log_file(out: &Path) -> PathBuf {
    beside(out, ".log.tsv")
}

/// Trains until a limit or the stop file, then saves. An error means only that
/// the last checkpoint could not be written in many attempts.
pub fn run<C: Cards>(
    t: &mut Trainer<C>,
    o: &Options,
    console: &mut dyn Write,
) -> Result<End, String> {
    // A console that is gone is no reason to stop.
    let mut say = |s: &str| {
        let _ = writeln!(console, "{s}").and_then(|()| console.flush());
    };
    let (stop, log) = (stop_file(&o.out), log_file(&o.out));
    if std::fs::remove_file(&stop).is_ok() {
        say("removed an old stop file");
    }
    if let Err(e) = trim_log(&log, t.t) {
        say(&format!("warning: {}: {e}", log.display()));
    }
    say(COLUMNS);

    let combos = t.cards.combos();
    let start = Instant::now();
    let mut next_save = o.save_every;
    let (mut seen, mut nodes, mut seconds) = (t.t, t.nodes, t.seconds);
    let mut step = 2_000;
    let end = loop {
        let end = if stop.exists() {
            Some(End::Stopped)
        } else if t.t >= o.iterations || start.elapsed().as_secs_f64() >= o.minutes * 60.0 {
            Some(End::Limit)
        } else {
            None
        };
        let time = t.seconds - seconds;
        if t.t > seen && (time >= o.log_every || end.is_some()) {
            let line = row(t, &combos, t.t - seen, t.nodes - nodes, time);
            say(&line);
            if let Err(e) = append(&log, &line) {
                say(&format!("warning: {}: {e}", log.display()));
            }
            (seen, nodes, seconds) = (t.t, t.nodes, t.seconds);
        }
        if let Some(end) = end {
            break end;
        }
        if start.elapsed().as_secs_f64() >= next_save {
            let pause = match save(t, &o.out) {
                Ok(s) => {
                    say(&s);
                    o.save_every
                }
                Err(e) => {
                    say(&format!(
                        "warning: not saved: {e}; training goes on, next attempt in {:.0} s",
                        o.retry
                    ));
                    o.retry
                }
            };
            next_save = start.elapsed().as_secs_f64() + pause;
        }
        let before = (t.t, t.seconds);
        t.run(step.min(o.iterations - t.t), o.threads);
        // Steps of about a second keep the time limits accurate.
        let speed = (t.t - before.0) as f64 / (t.seconds - before.1).max(1e-3);
        step = speed.clamp(2_000.0, 1e7) as u64;
    };

    for attempt in 1.. {
        match save(t, &o.out) {
            Ok(s) => {
                say(&s);
                break;
            }
            Err(e) if attempt == LAST_ATTEMPTS => {
                return Err(format!("the last checkpoint was not saved: {e}"));
            }
            Err(e) => {
                say(&format!(
                    "warning: not saved: {e}; next attempt in {:.0} s",
                    o.retry
                ));
                std::thread::sleep(Duration::from_secs_f64(o.retry));
            }
        }
    }
    if end == End::Stopped {
        let _ = std::fs::remove_file(&stop);
        say("stopped by the stop file");
    }
    Ok(end)
}

fn save<C: Cards>(t: &Trainer<C>, out: &Path) -> Result<String, String> {
    let start = Instant::now();
    t.save(out).map_err(|e| e.to_string())?;
    Ok(format!(
        "saved {} at iteration {} in {:.1} s",
        out.display(),
        t.t,
        start.elapsed().as_secs_f64()
    ))
}

fn row<C: Cards>(t: &Trainer<C>, combos: &[u32], iterations: u64, nodes: u64, time: f64) -> String {
    let r = mean_positive_regret(t).map(|x| x * 100.0);
    let frequencies = |node| {
        let f = preflop_frequencies(&t.tree, &t.layout, &t.average, combos, node);
        show(&f, t.setup.big_blind)
    };
    let limp = t.tree.child(0, 1).expect("the button can call");
    format!(
        "{}\t{:.0}\t{:.0}\t{:.3e}\t{}\t{:.2}\t{:.2}\t{}\t{}",
        t.t,
        t.seconds,
        iterations as f64 / time.max(1e-9),
        nodes as f64 / time.max(1e-9),
        // Known on Linux only.
        peak_rss_mib().map_or("-".into(), |x| format!("{x:.0}")),
        r[0],
        r[1],
        frequencies(0),
        frequencies(limp),
    )
}

fn append(log: &Path, line: &str) -> io::Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(log)?;
    if f.metadata()?.len() == 0 {
        writeln!(f, "{COLUMNS}")?;
    }
    writeln!(f, "{line}")
}

/// Drops the lines of work that the checkpoint does not contain: it is about to
/// be done again. A line cut short by a crash goes as well.
fn trim_log(log: &Path, t: u64) -> io::Result<()> {
    let old = match std::fs::read_to_string(log) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        x => x?,
    };
    let columns = COLUMNS.split('\t').count();
    let mut new = String::new();
    for line in old.split_inclusive('\n') {
        let first = line.split('\t').next().unwrap_or("");
        let keep = first == "iterations" || first.parse::<u64>().is_ok_and(|i| i <= t);
        if keep && line.ends_with('\n') && line.split('\t').count() == columns {
            new.push_str(line);
        }
    }
    if new == old {
        return Ok(());
    }
    let tmp = beside(log, ".tmp");
    std::fs::write(&tmp, new)?;
    std::fs::rename(tmp, log)
}
