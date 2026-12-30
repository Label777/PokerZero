//! Replayer checks on made-up hands, and the published Pluribus hands if
//! `PZ_PLURIBUS_DIR` points to them.

use pz_engine::phh::{Hand, HandError};
use std::path::{Path, PathBuf};

fn file(blinds: &str, stacks: &str, actions: &str, end: &str) -> String {
    let zeros = vec!["0"; stacks.split(',').count()].join(", ");
    format!(
        "# comment\nvariant = \"NT\"\nante_trimming_status = true\nantes = [{zeros}]\n\
         blinds_or_straddles = [{blinds}]\nmin_bet = 100\nstarting_stacks = [{stacks}]\n\
         actions = [\n{actions}\n]\nhand = 1\nplayers = ['A', 'B#x']\nfinishing_stacks = [{end}]"
    )
}

const DEAL: &str = "'d dh p1 AhAd', 'd dh p2 7c2d', ";

fn heads_up(actions: &str) -> Result<Vec<u32>, HandError> {
    let text = file("50, 100", "1000, 1000", &format!("{DEAL}{actions}"), "0, 0");
    Hand::parse(&text)?.replay(1).map(|r| r.final_stacks)
}

#[test]
fn replays_a_heads_up_hand() {
    // Player 2 is the button and small blind and acts first pre-flop.
    let end = heads_up(
        "'p2 cc', # limp\n\n 'p1 cc', \"d db 7h7sKc\", 'p1 cbr 200', 'p2 cc', 'd db 3s',\n\
         'p1 cc', 'p2 cc', 'd db 4s', 'p1 cc', 'p2 cc', 'p1 sm', 'p2 sm 2d7c',",
    );
    assert_eq!(end.unwrap(), [700, 1300]);
    assert_eq!(heads_up("'p2 cbr 300', 'p1 f'").unwrap(), [900, 1100]);
}

/// Heads-up antes are listed in the same order as the blinds: the second one
/// belongs to player 1. Expected stacks were obtained with PokerKit 0.7.9.
#[test]
fn heads_up_antes_follow_the_blinds() {
    let run = |trimming: bool, antes: &str, actions: &str| {
        let text = file("50, 100", "1000, 2000", &format!("{DEAL}{actions}"), "0, 0")
            .replace("antes = [0, 0]", &format!("antes = [{antes}]"))
            .replace("status = true", &format!("status = {trimming}"));
        let hand = Hand::parse(&text).unwrap();
        hand.replay(1).unwrap().final_stacks
    };
    assert_eq!(run(false, "0, 100", "'p2 f'"), [1050, 1950]);
    assert_eq!(run(false, "100, 0", "'p2 f'"), [1150, 1850]);
    assert_eq!(run(true, "0, 100", "'p2 f'"), [1050, 1950]);
    let down = "'p2 cc', 'p1 cc', 'd db QsJh3s', 'p1 cc', 'p2 cc', 'd db 4s', 'p1 cc', 'p2 cc', \
                'd db 5d', 'p1 cc', 'p2 cc'";
    assert_eq!(run(false, "0, 100", down), [1100, 1900]);
}

#[test]
fn deeply_nested_arrays_are_an_error() {
    let nested = |n: usize| format!("a = {}{}\n", "[".repeat(n), "]".repeat(n));
    let deep = |text: &str| match Hand::parse(text) {
        Err(HandError::Parse(e)) => e.contains("nested deeper than 16 levels"),
        r => panic!("{r:?}"),
    };
    assert!(deep(&format!("a={}", "[".repeat(300_000))));
    assert!(deep(&nested(300_000)));
    assert!(deep(&nested(17)));
    // 16 levels are read; the file then fails for another reason.
    assert!(!deep(&nested(16)));
}

#[test]
fn reports_broken_hands() {
    let illegal = |a: &str| heads_up(a).unwrap_err().is_illegal_action();
    assert!(illegal("'p1 cc'")); // out of turn
    assert!(illegal("'p2 cbr 150'")); // below the minimum raise
    assert!(illegal("'p2 cbr 1001'"));
    assert!(illegal("'p2 f', 'p1 cc'")); // the hand is over
    assert_eq!(heads_up("'p2 cc'"), Err(HandError::Unfinished));
    let cards = |a: &str| matches!(heads_up(a), Err(HandError::Cards { .. }));
    assert!(cards("'d db 7h7sKc'")); // board before the betting is over
    assert!(cards("'p2 cc', 'p1 cc', 'p1 cc'")); // betting without a flop
    assert!(cards("'p2 cc', 'p1 cc', 'd db AhKsKc'")); // repeated card
    assert!(cards("'p2 cc', 'p1 cc', 'd db QhKs'"));
    assert!(cards("'p2 f', 'p2 sm 7c2d'"));
    assert!(matches!(
        heads_up("'p2 xx'"),
        Err(HandError::Unsupported(_))
    ));
    assert!(matches!(heads_up("'p3 f'"), Err(HandError::Parse(_))));
    assert!(matches!(
        Hand::parse("variant = 'PO'"),
        Err(HandError::Unsupported(_))
    ));
    assert!(matches!(
        Hand::parse("variant = 'NT'\nantes = [0"),
        Err(HandError::Parse(_))
    ));
}

#[test]
fn fractional_amounts() {
    let end = "687.50, 1312.5";
    let act = format!(
        "{DEAL}'p2 cbr 312.5', 'p1 cc', 'd db 7h7sKc', 'p1 cc', 'p2 cc', 'd db 3s', \
                       'p1 cc', 'p2 cc', 'd db 4s', 'p1 cc', 'p2 cc'"
    );
    let hand = Hand::parse(&file("50, 100", "1000, 1000", &act, end)).unwrap();
    // Never rounded silently.
    assert!(matches!(hand.replay(1), Err(HandError::FractionalInput(_))));
    let r = hand.replay(2).unwrap();
    assert_eq!(r.final_stacks, [1375, 2625]);
    let want = hand.finishing_stacks.unwrap();
    assert!(want
        .iter()
        .zip(&r.final_stacks)
        .all(|(w, &g)| w.equals_units(g, 2)));
    assert!(!want[0].equals_units(687, 1) && !want[0].equals_units(688, 1));
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).expect("PZ_PLURIBUS_DIR must be readable") {
        let p = e.unwrap().path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|x| x == "phh") {
            out.push(p);
        }
    }
}

/// Every hand must replay. Eight files split a pot into half chips, so the exact
/// comparison counts in half chips, for all files alike. In whole chips exactly
/// the files with fractional results may differ.
#[test]
fn pluribus_dataset() {
    let Ok(dir) = std::env::var("PZ_PLURIBUS_DIR") else {
        // Written directly so that the test harness does not capture it.
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "SKIPPED pluribus_dataset: set PZ_PLURIBUS_DIR to run it"
        );
        return;
    };
    let mut files = Vec::new();
    collect(Path::new(&dir), &mut files);
    assert_eq!(files.len(), 10_000);
    let mut fractional = 0;
    for f in &files {
        let hand = Hand::parse(&std::fs::read_to_string(f).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        let want = hand.finishing_stacks.as_ref().expect("finishing_stacks");
        let same = |units: u32| {
            let r = hand
                .replay(units)
                .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
            want.iter()
                .zip(&r.final_stacks)
                .all(|(w, &g)| w.equals_units(g, units))
        };
        assert!(same(2), "{}", f.display());
        let whole = want.iter().all(|a| a.is_whole());
        assert_eq!(same(1), whole, "{}", f.display());
        fractional += !whole as u32;
    }
    assert_eq!(fractional, 8);
}
