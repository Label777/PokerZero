//! Trains the heads-up blueprint. See the README for the options.

use pz_abstraction::util::{default_threads, Args};
use pz_holdem::session::{self, Options};
use pz_holdem::{checkpoint, HoldemCards, Setup, Trainer};
use std::io::Write;
use std::path::PathBuf;

fn main() {
    if let Err(e) = run() {
        let _ = writeln!(std::io::stderr(), "error: {e}");
        std::process::exit(1);
    }
}

/// Like `println!`, which would panic if the console is closed.
fn say(s: String) {
    let _ = writeln!(std::io::stdout(), "{s}");
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let a = Args::parse(&[
        "tables",
        "out",
        "resume",
        "seed",
        "threads",
        "iters",
        "minutes",
        "log-every",
        "save-every",
        "retry",
        "stack",
    ])?;
    let positive = |name, default: f64| -> Result<f64, String> {
        let x: f64 = a.get(name, default)?;
        if x > 0.0 {
            Ok(x)
        } else {
            Err(format!("--{name} must be positive"))
        }
    };
    let tables = PathBuf::from(a.text("tables").ok_or("--tables DIR is required")?);
    let o = Options {
        out: PathBuf::from(a.text("out").ok_or("--out FILE is required")?),
        threads: a.get("threads", default_threads())?,
        iterations: a.get("iters", u64::MAX)?,
        minutes: positive("minutes", f64::INFINITY)?,
        log_every: positive("log-every", 60.0)?,
        save_every: positive("save-every", 1800.0)?,
        retry: positive("retry", 60.0)?,
    };
    if o.iterations == u64::MAX && o.minutes.is_infinite() {
        return Err("--iters (total) or --minutes (of this run) is required".into());
    }
    if o.threads == 0 {
        return Err("--threads must be positive".into());
    }
    if o.out.file_name().is_none() {
        return Err("--out must name a file".into());
    }

    let resume = a.get("resume", false)?;
    let cards = HoldemCards::load(&tables)?;
    let mut t = if resume {
        for name in ["seed", "stack"] {
            if a.text(name).is_some() {
                return Err(format!("--{name} comes from the checkpoint").into());
            }
        }
        let t = Trainer::resume(&o.out, cards)?;
        if checkpoint::peek(&o.out)?.code != checkpoint::CODE {
            say("warning: the checkpoint was written by another version of the code".into());
        }
        t
    } else {
        if o.out.exists() {
            let name = o.out.display();
            return Err(format!("{name} exists; use --resume true or another name").into());
        }
        let setup = Setup {
            stack: a.get("stack", Setup::standard().stack)?,
            ..Setup::standard()
        };
        Trainer::new(setup, cards, a.get("seed", 1)?)?
    };
    // Every save needs a second file next to the old one.
    let size = 2 * t.layout.bytes() as u64 + (1 << 16);
    let need = if resume { size } else { 2 * size };
    checkpoint::check_space(&o.out, need).map_err(|e| {
        format!(
            "cannot write {:.1} GB next to {}: {e}",
            need as f64 / 1e9,
            o.out.display()
        )
    })?;
    say(format!(
        "stack {} bb, menu {}, seed {}, threads {}, tables {:016x}, iteration {}",
        t.setup.stack as f64 / t.setup.big_blind as f64,
        t.setup.menu,
        t.seed,
        o.threads,
        t.header().cards,
        t.t
    ));
    say(format!(
        "{} betting sequences, {} numbers per table, {:.2} GB of memory for both",
        t.tree.decisions().iter().sum::<u32>(),
        t.layout.cells().iter().sum::<usize>(),
        2.0 * t.layout.bytes() as f64 / 1e9
    ));
    say(format!(
        "to stop and save, create the file {}",
        session::stop_file(&o.out).display()
    ));
    session::run(&mut t, &o, &mut std::io::stdout())?;
    Ok(())
}
