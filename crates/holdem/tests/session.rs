//! The training loop: nothing outside the computation may end it.

use pz_holdem::metrics::mean_positive_regret;
use pz_holdem::session::{log_file, run, stop_file, End, Options};
use pz_holdem::small::SmallCards;
use pz_holdem::{checkpoint, Setup, Trainer};
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;

fn trainer() -> Trainer<SmallCards> {
    Trainer::new(Setup::short(), SmallCards::seven(), 1).unwrap()
}

/// A fresh folder per test.
fn options(name: &str, iterations: u64) -> Options {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("pz-session-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    Options {
        out: dir.join("bp.pzh"),
        threads: 1,
        iterations,
        minutes: f64::INFINITY,
        log_every: 1e-9,
        save_every: 1e-9,
        retry: 0.01,
    }
}

fn clean(o: &Options) {
    std::fs::remove_dir_all(o.out.parent().unwrap()).unwrap();
}

/// Waits for a text in the log, but not for ever: then the test must fail.
fn wait(o: &Options, text: &str) {
    for _ in 0..4_000 {
        std::thread::sleep(Duration::from_millis(5));
        if std::fs::read_to_string(log_file(&o.out)).is_ok_and(|log| log.contains(text)) {
            return;
        }
    }
}

/// A console that was closed.
struct Closed;

impl Write for Closed {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn closed_console_does_not_stop_training() {
    let o = options("closed", 20_000);
    let mut t = trainer();
    assert_eq!(run(&mut t, &o, &mut Closed), Ok(End::Limit));
    assert_eq!(checkpoint::peek(&o.out).unwrap().t, 20_000);
    clean(&o);
}

/// The folder `*.tmp` makes every save fail until it is removed.
#[test]
fn failed_saves_are_repeated() {
    let o = options("retry", 100_000);
    let mut t = trainer();
    t.run(10, 1);
    t.save(&o.out).unwrap();
    let old = std::fs::read(&o.out).unwrap();
    let block = checkpoint::beside(&o.out, ".tmp");
    std::fs::create_dir(&block).unwrap();
    let mut text = vec![];
    std::thread::scope(|s| {
        s.spawn(|| {
            // When the log shows the end of training, make room.
            wait(&o, "\n100000\t");
            assert!(std::fs::read(&o.out).unwrap() == old);
            std::fs::remove_dir(&block).unwrap();
        });
        assert_eq!(run(&mut t, &o, &mut text), Ok(End::Limit));
    });
    let text = String::from_utf8(text).unwrap();
    assert!(text.contains("training goes on"), "{text}");
    assert_eq!(checkpoint::peek(&o.out).unwrap().t, 100_000);
    clean(&o);
}

#[test]
fn a_disk_that_never_recovers_is_an_error_at_the_end() {
    let o = options("never", 5_000);
    std::fs::create_dir(checkpoint::beside(&o.out, ".tmp")).unwrap();
    let mut t = trainer();
    assert!(run(&mut t, &o, &mut vec![]).is_err());
    assert_eq!(t.t, 5_000);
    clean(&o);
}

#[test]
fn stop_file_saves_and_stops() {
    let mut o = options("stop", 20_000_000);
    o.save_every = 1e9;
    // Left from before: must not stop the new run at once.
    std::fs::write(stop_file(&o.out), "").unwrap();
    let mut t = trainer();
    std::thread::scope(|s| {
        s.spawn(|| {
            wait(&o, "\n");
            std::fs::write(stop_file(&o.out), "").unwrap();
        });
        assert_eq!(run(&mut t, &o, &mut vec![]), Ok(End::Stopped));
    });
    assert!(t.t > 0 && !stop_file(&o.out).exists());
    assert_eq!(checkpoint::peek(&o.out).unwrap().t, t.t);
    clean(&o);
}

/// After going back to a checkpoint the log has every iteration once.
#[test]
fn log_drops_lines_after_the_checkpoint() {
    let mut o = options("log", 30_000);
    let mut t = trainer();
    run(&mut t, &o, &mut vec![]).unwrap();
    let whole = std::fs::read_to_string(log_file(&o.out)).unwrap();
    // The checkpoint is older than the log, and the last line is cut short.
    let mut old = trainer();
    old.run(10_000, 1);
    old.save(&o.out).unwrap();
    std::fs::write(log_file(&o.out), format!("{whole}123\t4")).unwrap();
    o.iterations = 40_000;
    let mut t = Trainer::resume(&o.out, SmallCards::seven()).unwrap();
    run(&mut t, &o, &mut vec![]).unwrap();
    let log = std::fs::read_to_string(log_file(&o.out)).unwrap();
    let mut lines = log.lines();
    assert!(lines.next().unwrap().starts_with("iterations\t"));
    let rows: Vec<Vec<&str>> = lines.map(|l| l.split('\t').collect()).collect();
    let at: Vec<u64> = rows.iter().map(|r| r[0].parse().unwrap()).collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
    assert!(at[0] <= 10_000 && at.last() == Some(&40_000), "{at:?}");
    // The regret columns are bb per 100 hands.
    let r = mean_positive_regret(&t).map(|x| format!("{:.2}", x * 100.0));
    assert_eq!(rows.last().unwrap()[5..7], r);
    clean(&o);
}

#[test]
fn space_check_leaves_nothing_behind() {
    let o = options("space", 1);
    checkpoint::check_space(&o.out, 3_000_001).unwrap();
    assert_eq!(
        std::fs::read_dir(o.out.parent().unwrap()).unwrap().count(),
        0
    );
    let missing = o.out.parent().unwrap().join("none").join("bp.pzh");
    assert!(checkpoint::check_space(&missing, 1).is_err());
    clean(&o);
}
