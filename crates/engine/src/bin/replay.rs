//! Replays every `.phh` file under a path and compares the final stacks.

use pz_engine::phh::{Hand, HandError};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "usage: replay <directory or file> [--units-per-chip N]";

fn collect(path: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if path.is_dir() {
        for e in std::fs::read_dir(path)? {
            collect(&e?.path(), out)?;
        }
    } else if path.extension().is_some_and(|e| e == "phh") {
        out.push(path.to_path_buf());
    }
    Ok(())
}

fn args() -> Option<(PathBuf, u32)> {
    let mut path = None;
    let mut units = 1;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--units-per-chip" {
            units = it.next()?.parse().ok().filter(|&u| u > 0)?;
        } else if a.starts_with('-') || path.is_some() {
            return None;
        } else {
            path = Some(PathBuf::from(a));
        }
    }
    Some((path?, units))
}

fn main() -> ExitCode {
    let Some((root, units)) = args() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let mut files = Vec::new();
    if let Err(e) = collect(&root, &mut files) {
        eprintln!("{}: {e}", root.display());
        return ExitCode::from(2);
    }
    files.sort();

    let started = Instant::now();
    let (mut replayed, mut exact, mut no_result, mut showdowns) = (0, 0, 0, 0);
    let (mut illegal, mut other, mut mismatch) = (Vec::new(), Vec::new(), Vec::new());
    let (mut fractional, mut unbalanced, mut mucked) = (Vec::new(), Vec::new(), Vec::new());
    let mut actions = 0;
    for f in &files {
        let name = match f.strip_prefix(&root) {
            Ok(p) if p != Path::new("") => p,
            _ => f.as_path(),
        };
        let name = name.display().to_string();
        let hand = std::fs::read_to_string(f)
            .map_err(|e| HandError::Parse(e.to_string()))
            .and_then(|t| Hand::parse(&t));
        let hand = match hand {
            Ok(h) => h,
            Err(e) => {
                other.push(format!("{name}: {e}"));
                continue;
            }
        };
        actions += hand.actions.len();
        // Problems of the file itself, independent of the engine.
        if let Some(end) = &hand.finishing_stacks {
            if end.iter().any(|a| !a.is_whole()) {
                fractional.push(name.clone());
            }
            let sum = |v: &[pz_engine::phh::Amount]| v.iter().map(|a| a.raw()).sum::<i64>();
            if sum(end) != sum(&hand.starting_stacks) {
                unbalanced.push(name.clone());
            }
        }
        let r = match hand.replay(units) {
            Ok(r) => r,
            Err(e) if e.is_illegal_action() => {
                illegal.push(format!("{name}: {e}"));
                continue;
            }
            Err(e) => {
                other.push(format!("{name}: {e}"));
                continue;
            }
        };
        replayed += 1;
        showdowns += (r.state.phase() == pz_engine::Phase::Showdown) as u32;
        if r.winner_mucked {
            mucked.push(name.clone());
        }
        let Some(want) = &hand.finishing_stacks else {
            no_result += 1;
            println!(
                "no finishing_stacks in {name}, engine units: {:?}",
                r.final_stacks
            );
            continue;
        };
        if want
            .iter()
            .zip(&r.final_stacks)
            .all(|(w, &g)| w.equals_units(g, units))
        {
            exact += 1;
        } else {
            let want: Vec<String> = want.iter().map(|w| w.to_string()).collect();
            mismatch.push(format!(
                "{name}: file [{}], engine {:?} (in 1/{units} chip)",
                want.join(", "),
                r.final_stacks
            ));
        }
    }

    println!("units per chip:             {units}");
    println!("hands total:                {}", files.len());
    println!("replayed to the end:        {replayed} ({showdowns} showdowns)");
    println!("exact finishing stacks:     {exact}");
    println!("finishing-stack mismatches: {}", mismatch.len());
    println!("illegal actions:            {}", illegal.len());
    println!("other errors:               {}", other.len());
    println!("without finishing_stacks:   {no_result}");
    println!("file: fractional results:   {}", fractional.len());
    println!("file: chips not conserved:  {}", unbalanced.len());
    println!("winner mucked:              {}", mucked.len());
    println!("action entries read:        {actions}");
    println!(
        "time:                       {:.3} s",
        started.elapsed().as_secs_f64()
    );
    for (title, list) in [
        ("MISMATCH", &mismatch),
        ("ILLEGAL", &illegal),
        ("ERROR", &other),
        ("FRACTIONAL IN FILE", &fractional),
        ("CHIPS NOT CONSERVED IN FILE", &unbalanced),
        ("WINNER MUCKED", &mucked),
    ] {
        for line in list {
            println!("{title} {line}");
        }
    }
    if mismatch.is_empty() && illegal.is_empty() && other.is_empty() && !files.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
