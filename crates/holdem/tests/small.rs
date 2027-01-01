//! Training against exact answers on the small game.

use pz_abstraction::size::count;
use pz_abstraction::{BetMenu, Level, Node};
use pz_cfr::cfr::{CfrSolver, Weighting};
use pz_engine::{Action, AnteMode, Card, CardSet, Config, HandRank, Phase, Street, MAX_PLAYERS};
use pz_holdem::cards::STREETS;
use pz_holdem::metrics::mean_positive_regret;
use pz_holdem::play::probabilities;
use pz_holdem::small::{SmallCards, SmallGame};
use pz_holdem::{
    checkpoint, Cards, CheckpointError, Kind, PlayError, Setup, Strategy, Trainer, Tree,
};
use std::path::PathBuf;

fn trainer(seed: u64) -> Trainer<SmallCards> {
    Trainer::new(Setup::short(), SmallCards::seven(), seed).unwrap()
}

fn file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("pz-holdem-{}-{name}", std::process::id()))
}

/// Both tables as bytes.
fn bytes(t: &Trainer<SmallCards>) -> Vec<u8> {
    let mut out = vec![];
    for table in [&t.regrets, &t.average] {
        table
            .write(|b| {
                out.extend_from_slice(b);
                Ok(())
            })
            .unwrap();
    }
    out
}

/// The flattened tree against the engine: seats, streets, actions, payoffs, and
/// every number of a bucket block used exactly once.
#[test]
fn tree_agrees_with_the_engine() {
    fn walk(t: &Tree, id: u32, n: &Node, menu: &BetMenu, used: &mut [Vec<bool>; 4]) {
        let s = &n.state;
        let ranks = |a, b| {
            let mut r = [HandRank::NONE; MAX_PLAYERS];
            (r[0], r[1]) = (HandRank(a), HandRank(b));
            r
        };
        match t.kind(id) {
            Kind::Fold { seat0 } => {
                assert_eq!(s.phase(), Phase::Folded);
                assert_eq!(s.payoffs(&ranks(0, 0))[..2], [seat0, -seat0]);
            }
            Kind::Showdown { stake } => {
                assert_eq!(s.phase(), Phase::Showdown);
                assert_eq!(s.payoffs(&ranks(2, 1))[..2], [stake, -stake]);
                assert_eq!(s.payoffs(&ranks(1, 2))[..2], [-stake, stake]);
                assert_eq!(s.payoffs(&ranks(1, 1))[..2], [0, 0]);
            }
            Kind::Act {
                local,
                actions,
                seat,
                street,
                ..
            } => {
                assert_eq!(s.to_act(), Some(seat as usize));
                assert_eq!(s.street() as u8, street);
                let list = menu.actions(n);
                assert_eq!(&*list, t.actions(id));
                assert_eq!(list.len(), actions as usize);
                for (i, &a) in list.iter().enumerate() {
                    let cell = &mut used[street as usize][local as usize + i];
                    assert!(!std::mem::replace(cell, true));
                    let mut next = *n;
                    next.apply(a).unwrap();
                    walk(t, t.child(id, i).unwrap(), &next, menu, used);
                }
            }
        }
    }
    for setup in [Setup::short(), Setup::standard()] {
        let (cfg, menu) = (setup.config().unwrap(), setup.menu().unwrap());
        let t = setup.tree().unwrap();
        let mut used = t.stride().map(|n| vec![false; n as usize]);
        walk(&t, 0, &Node::new(&cfg), &menu, &mut used);
        assert!(used.iter().flatten().all(|&x| x));
        let c = count(&cfg, &menu, 1 << 40).unwrap();
        assert_eq!(t.decisions(), c.map(|x| x.decisions as u32));
        assert_eq!(t.stride(), c.map(|x| x.actions as u32));
    }
}

#[test]
fn converges_to_the_answer_of_pz_cfr() {
    let game = SmallGame::new(&Setup::short(), SmallCards::seven()).unwrap();
    let tree = pz_cfr::tree::Tree::build(&game);
    let mut exact = CfrSolver::new(&tree, Weighting::Linear);
    exact.run(300);
    let s = exact.average_strategy();
    let bound = tree.exploitability(&s);
    let value = tree.expected_values(&s)[0];
    assert!(bound < 0.02, "{bound}");
    // One and two threads: big blinds per hand.
    for threads in [1, 2] {
        let mut t = trainer(5);
        let mut last = f64::INFINITY;
        for (until, limit) in [(30_000, 0.5), (300_000, 0.12), (3_000_000, 0.03)] {
            t.run(until - t.t, threads);
            let s = game.strategy(&tree, &t);
            let e = tree.exploitability(&s);
            assert!(
                e < limit && e < last / 2.0,
                "{threads} threads, {until}: {e}"
            );
            last = e;
            // Two strategies this close to equilibrium cannot differ more.
            let v = tree.expected_values(&s)[0];
            assert!((v - value).abs() <= 2.0 * (e + bound), "{v} {value}");
        }
    }
}

#[test]
fn seeds_and_stops() {
    let run = |seed, parts: &[u64]| {
        let mut t = trainer(seed);
        parts.iter().for_each(|&n| t.run(n, 1));
        (bytes(&t), t.nodes)
    };
    let whole = run(1, &[5_000]);
    assert!(whole == run(1, &[5_000]));
    assert!(whole == run(1, &[1, 63, 64, 1_000, 3_872]));
    assert!(whole.0 != run(2, &[5_000]).0);
    // Every iteration deals anew.
    assert!(run(1, &[1]).0 != run(1, &[2]).0);
}

#[test]
fn resumed_training_is_identical() {
    let path = file("resume");
    let mut whole = trainer(3);
    whole.run(20_000, 1);
    let mut t = trainer(3);
    for part in [7_001, 1, 12_998] {
        t.run(part, 1);
        t.save(&path).unwrap();
        t = Trainer::resume(&path, SmallCards::seven()).unwrap();
    }
    std::fs::remove_file(&path).unwrap();
    assert!(bytes(&t) == bytes(&whole));
    assert_eq!((t.t, t.nodes, t.seed), (whole.t, whole.nodes, whole.seed));
    assert_eq!(t.setup, whole.setup);
}

#[test]
fn damaged_or_foreign_checkpoints_are_refused() {
    let path = file("damage");
    let mut t = trainer(1);
    t.run(2_000, 1);
    t.save(&path).unwrap();
    assert!(!path
        .with_file_name(format!(
            "{}.tmp",
            path.file_name().unwrap().to_str().unwrap()
        ))
        .exists());
    let good = std::fs::read(&path).unwrap();
    let load = |b: &[u8]| {
        std::fs::write(&path, b).unwrap();
        Trainer::resume(&path, SmallCards::seven()).map(|t| t.t)
    };
    assert_eq!(load(&good).unwrap(), 2_000);
    // One wrong bit anywhere: in the header, in both tables, in the checksum.
    let n = good.len();
    for at in [0, 9, 20, 40, n / 3, n / 2, 3 * n / 4, n - 9, n - 1] {
        let mut b = good.clone();
        b[at] ^= 4;
        assert!(load(&b).is_err(), "byte {at}");
    }
    for cut in [0, 10, 100, n / 2, n - 1] {
        assert!(load(&good[..cut]).is_err(), "cut at {cut}");
    }
    assert!(load(&[&good[..], &[0]].concat()).is_err());
    // Other buckets.
    let mut other = SmallCards::seven();
    other.deck[6] = "3d".parse().unwrap();
    std::fs::write(&path, &good).unwrap();
    assert!(matches!(
        Trainer::resume(&path, other).err(),
        Some(CheckpointError::OtherCards { .. })
    ));
    assert_eq!(checkpoint::peek(&path).unwrap(), t.header());
    std::fs::remove_file(&path).unwrap();
}

/// A save that cannot finish leaves the old file alone.
#[test]
fn failed_save_keeps_the_old_checkpoint() {
    let path = file("atomic");
    let mut t = trainer(1);
    t.run(100, 1);
    t.save(&path).unwrap();
    let old = std::fs::read(&path).unwrap();
    // The temporary name is taken by a folder.
    let tmp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name().unwrap().to_str().unwrap()
    ));
    std::fs::create_dir(&tmp).unwrap();
    t.run(100, 1);
    assert!(t.save(&path).is_err());
    assert!(std::fs::read(&path).unwrap() == old);
    std::fs::remove_dir(&tmp).unwrap();
    std::fs::remove_file(&path).unwrap();
}

/// Huge iteration numbers: the strategy still learns.
#[test]
fn large_weights_do_not_overflow() {
    let mut t = trainer(1);
    t.t = 1_000_000_000_000;
    t.run(50_000, 1);
    let numbers = bytes(&t);
    assert_eq!(numbers.len(), 2 * t.layout.bytes());
    assert!(numbers
        .as_chunks::<8>()
        .0
        .iter()
        .all(|b| f64::from_le_bytes(*b).is_finite()));
    let game = SmallGame::new(&Setup::short(), SmallCards::seven()).unwrap();
    let tree = pz_cfr::tree::Tree::build(&game);
    assert!(tree.exploitability(&game.strategy(&tree, &t)) < 0.4);
}

/// A loaded strategy plays the average strategy, not the last one from the
/// regrets.
#[test]
fn loaded_strategy_is_the_average() {
    let path = file("average");
    let mut t = trainer(2);
    t.run(50_000, 1);
    t.save(&path).unwrap();
    let s = Strategy::load(&path, SmallCards::seven()).unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut other = 0;
    for d in t.cards.all().iter().step_by(37) {
        for id in 0..t.tree.len() as u32 {
            let Kind::Act { seat, street, .. } = t.tree.kind(id) else {
                continue;
            };
            let street = STREETS[street as usize];
            let (hole, open) = (d.holes[seat as usize], &d.board[..street.board_len()]);
            let got: Vec<f64> = s
                .decide(id, hole, open)
                .unwrap()
                .iter()
                .map(|x| x.1)
                .collect();
            let b = t.cards.bucket(street, hole, open);
            assert_eq!(got, probabilities(&t.tree, &t.layout, &t.average, id, b));
            other += usize::from(got != probabilities(&t.tree, &t.layout, &t.regrets, id, b));
        }
    }
    assert!(other > 1_000, "{other}");
}

#[test]
fn old_format_is_refused_with_a_reason() {
    let path = file("version");
    trainer(1).save(&path).unwrap();
    let mut b = std::fs::read(&path).unwrap();
    b[8] = 1;
    std::fs::write(&path, b).unwrap();
    let e = Trainer::resume(&path, SmallCards::seven()).err().unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(e, CheckpointError::Version(1)));
    assert!(e.to_string().contains("start a new file"));
}

/// Same betting, other payoffs: an ante that the stacks make up for.
#[test]
fn fingerprint_covers_payoffs() {
    let shove = || vec![Level::new(&[], true)];
    let menu = BetMenu::new([shove(), shove(), shove(), shove()]).unwrap();
    let plain = Config::new(&[500; 2], 50, 100).unwrap();
    let ante = Config::new(&[510; 2], 50, 100)
        .unwrap()
        .with_antes(&[10; 2], AnteMode::Matched)
        .unwrap();
    let [a, b] = [plain, ante].map(|c| Tree::build(&c, &menu).unwrap());
    assert_eq!(a.len(), b.len());
    assert!((0..a.len() as u32).all(|i| a.actions(i) == b.actions(i)));
    assert!((0..a.len() as u32).any(|i| a.kind(i) != b.kind(i)));
    assert_ne!(a.fingerprint(), b.fingerprint());
}

/// By hand: the largest positive regret of each infoset, over the weights
/// `t (t + 1) / 2 = 55`, in big blinds.
#[test]
fn mean_positive_regret_by_hand() {
    let mut t = trainer(1);
    t.t = 10;
    let mut done = [0; 2];
    for id in 0..t.tree.len() as u32 {
        let Kind::Act {
            local,
            seat,
            street,
            actions,
            ..
        } = t.tree.kind(id)
        else {
            continue;
        };
        if actions < 3 || done[seat as usize] == 2 {
            continue;
        }
        let bucket = 3 + done[seat as usize];
        let at = t.layout.block(street as usize, bucket) + local as usize;
        // Seat 0 gets 5500 twice, seat 1 11000 twice.
        let x = 5_500.0 * (1.0 + seat as f32);
        t.regrets.add(at, &[x / 2.0, x, -9e9]);
        done[seat as usize] += 1;
    }
    assert_eq!(done, [2, 2]);
    assert_eq!(mean_positive_regret(&t), [2.0, 4.0]);
}

#[test]
fn decisions_need_exactly_the_open_board() {
    let path = file("play");
    let mut t = trainer(1);
    t.run(20_000, 1);
    t.save(&path).unwrap();
    let s = Strategy::load(&path, SmallCards::seven()).unwrap();
    std::fs::remove_file(&path).unwrap();
    let cards = |x| Card::parse_many(x).unwrap();
    let hole: [Card; 2] = cards("AsKs").try_into().unwrap();
    let find = |id, a| s.tree.actions(id).iter().position(|&x| x == a).unwrap() as u32;
    let limp = s.tree.child(0, find(0, Action::Call) as usize).unwrap();
    let flop = s
        .tree
        .child(limp, find(limp, Action::Check) as usize)
        .unwrap();
    for (node, board, want) in [(0, "", 0), (flop, "QsJh2s", 3)] {
        let p = s.decide(node, hole, &cards(board)).unwrap();
        assert!((p.iter().map(|x| x.1).sum::<f64>() - 1.0).abs() < 1e-6);
        assert_eq!(p.len(), s.tree.actions(node).len());
        // The turn must not be passed before it is dealt.
        assert_eq!(
            s.decide(node, hole, &cards("QsJh2sQd")),
            Err(PlayError::BoardLength {
                expected: want,
                found: 4
            })
        );
    }
    assert_eq!(
        s.decide(flop, hole, &cards("QsKsJh")),
        Err(PlayError::RepeatedCard)
    );
    let fold = s.tree.child(0, find(0, Action::Fold) as usize).unwrap();
    assert_eq!(s.decide(fold, hole, &[]), Err(PlayError::HandIsOver));
}

/// Buckets of the small game lose nothing: one per (own pair, turn, river).
#[test]
fn small_buckets_are_distinct() {
    let c = SmallCards::seven();
    let all = c.all();
    assert_eq!(all.len(), 1260);
    for s in [Street::Preflop, Street::Flop, Street::Turn, Street::River] {
        let mut seen = std::collections::HashMap::new();
        for d in &all {
            let open = &d.board[..s.board_len()];
            let hole: CardSet = d.holes[0].into_iter().collect();
            let b = c.bucket(s, d.holes[0], open);
            assert!((b as usize) < c.buckets(s));
            let key = (hole, open.to_vec());
            assert!(*seen.entry(b).or_insert(key.clone()) == key);
        }
        assert_eq!(seen.len(), [21, 21, 105, 420][s as usize]);
    }
}
