use pz_abstraction::builder::{build_street, feature_kind, Params};
use pz_abstraction::index::SIZES;
use pz_abstraction::strength::PAIRS;
use pz_abstraction::{CardAbstraction, Table, TableError, TableMeta};
use pz_engine::{Card, Rng, Street};

fn sample_table() -> Table {
    table(Street::Flop, |_| {})
}

fn table(street: Street, change: impl Fn(&mut TableMeta)) -> Table {
    let mut rng = Rng::new(3);
    let mut meta = TableMeta {
        street,
        buckets: 200,
        seed: 7,
        feature: feature_kind(street),
        dim: 48,
        points: 5,
        max_iter: 6,
        iterations: 4,
        objective: 0.25,
    };
    change(&mut meta);
    Table::new(
        meta,
        (0..SIZES[street as usize])
            .map(|_| rng.below(200) as u8)
            .collect(),
    )
}

#[test]
fn saves_loads_and_rejects_damage() {
    let dir = std::env::temp_dir().join(format!("pzab-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (path, t) = (dir.join("t.pzab"), sample_table());
    t.save(&path).unwrap();
    let back = Table::load(&path).unwrap();
    assert_eq!((back.meta(), back.data()), (t.meta(), t.data()));

    let good = std::fs::read(&path).unwrap();
    let bad = dir.join("bad.pzab");
    let load = |bytes: &[u8]| {
        std::fs::write(&bad, bytes).unwrap();
        Table::load(&bad)
    };
    // Every header byte, then random bits of the data.
    let mut rng = Rng::new(4);
    for k in 0..300 {
        let mut b = good.clone();
        let at = if k < 80 {
            k
        } else {
            80 + rng.below(good.len() as u32 - 80) as usize
        };
        b[at] ^= 1 << rng.below(8);
        assert!(load(&b).is_err(), "byte {at}");
    }
    assert!(matches!(
        load(&good[..good.len() - 1]),
        Err(TableError::WrongLength { .. })
    ));
    assert!(matches!(
        load(&[&good[..], &[0]].concat()),
        Err(TableError::WrongLength { .. })
    ));
    assert!(matches!(load(&good[..40]), Err(TableError::NotATable)));
    assert!(matches!(load(&[]), Err(TableError::NotATable)));
    let mut b = good.clone();
    b.swap(100, 200);
    b[100] ^= 1;
    assert!(matches!(load(&b), Err(TableError::Checksum)));
    let mut b = good.clone();
    b[8] = 9;
    assert!(matches!(load(&b), Err(TableError::Version(9))));
    assert!(matches!(
        Table::load(&dir.join("none")),
        Err(TableError::Io(_))
    ));
    assert!(CardAbstraction::load(&dir).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Tables of different builds do not form a set, and the fingerprint tells
/// sets apart by content, not only by the header.
#[test]
fn sets_are_checked() {
    let set = |f: &dyn Fn(&mut TableMeta)| {
        CardAbstraction::new([
            table(Street::Flop, |_| {}),
            table(Street::Turn, |_| {}),
            table(Street::River, f),
        ])
    };
    let good = set(&|_| {}).unwrap();
    let id = good.fingerprint();
    assert_eq!(set(&|_| {}).unwrap().fingerprint(), id);
    assert!(good.check(id).is_ok());
    assert!(matches!(
        good.check(id ^ 1),
        Err(TableError::OtherSet { .. })
    ));
    type Change = fn(&mut TableMeta);
    let changes: [(Change, &str); 3] = [
        (|m| m.seed = 8, "seed"),
        (|m| m.buckets = 201, "number of buckets"),
        (|m| m.max_iter = 7, "iteration limit"),
    ];
    for (f, what) in changes {
        assert!(matches!(set(&f), Err(TableError::MixedSet(w)) if w == what));
    }
    // One byte of one table.
    let flop = table(Street::Flop, |_| {});
    let mut data = flop.data().to_vec();
    data[5] ^= 1;
    let other = CardAbstraction::new([
        Table::new(flop.meta().clone(), data),
        table(Street::Turn, |_| {}),
        table(Street::River, |_| {}),
    ])
    .unwrap();
    assert_ne!(other.fingerprint(), id);
    // The river of the first version has a different feature.
    assert_ne!(set(&|m| m.feature = 2).unwrap().fingerprint(), id);
}

/// Same seed, different thread counts: same bytes. Another seed: another table.
/// Slow (about a minute), so not run by default.
#[test]
#[ignore]
fn thread_count_does_not_change_the_table() {
    let ranges = vec![[0; 8]; PAIRS]; // not used on the turn
    let build = |threads, seed| {
        let p = Params {
            buckets: 20,
            points: 20_000,
            max_iter: 10,
            seed,
            threads,
        };
        build_street(Street::Turn, &ranges, &p)
    };
    let a = build(1, 1);
    assert!(a.data() == build(3, 1).data());
    assert!(a.data() != build(2, 2).data());
}

/// Checks the real tables. Set PZ_ABSTRACTION_DIR; without it nothing is
/// checked and the test says so.
#[test]
fn real_tables_ignore_suits_and_order() {
    let Some(dir) = std::env::var_os("PZ_ABSTRACTION_DIR") else {
        eprintln!("SKIPPED: PZ_ABSTRACTION_DIR is not set");
        return;
    };
    let cards = CardAbstraction::load(dir.as_ref())
        .map_err(|(p, e)| format!("{p:?}: {e}"))
        .unwrap();
    assert!(cards.bytes() < 1 << 30);
    let perms: Vec<[u8; 4]> = (0..=255u8)
        .map(|i| [i & 3, i >> 2 & 3, i >> 4 & 3, i >> 6])
        .filter(|p| (0..4).all(|s| p.contains(&s)))
        .collect();
    let (mut rng, mut deck) = (Rng::new(11), Card::deck());
    let mut used = [vec![], vec![], vec![], vec![]].map(|_: Vec<u8>| vec![false; 200]);
    for _ in 0..300_000 {
        rng.draw(&mut deck, 7);
        for s in [Street::Preflop, Street::Flop, Street::Turn, Street::River] {
            let n = 2 + s.board_len();
            let want = cards.bucket(s, [deck[0], deck[1]], &deck[2..7]);
            assert!((want as usize) < cards.buckets(s));
            used[s as usize][want as usize] = true;
            // One random permutation of suits and of the order on each side.
            let p = perms[rng.below(24) as usize];
            let mut c: Vec<Card> = deck[..n]
                .iter()
                .map(|c| Card::new(c.rank(), p[c.suit() as usize]))
                .collect();
            c[..2].rotate_left(rng.below(2) as usize);
            for i in (3..n).rev() {
                c.swap(i, 2 + rng.below(i as u32 - 1) as usize);
            }
            assert_eq!(cards.bucket(s, [c[0], c[1]], &c[2..]), want);
        }
    }
    for (u, s) in used
        .iter()
        .zip([Street::Preflop, Street::Flop, Street::Turn, Street::River])
    {
        assert_eq!(u.iter().filter(|&&x| x).count(), cards.buckets(s), "{s:?}");
    }
}
