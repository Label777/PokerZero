use pz_abstraction::actions::{pseudo_harmonic, BetMenu, Level, MenuError, Node, MAX_SIZES};
use pz_abstraction::size::{bytes, count};
use pz_engine::{Action, Action::*, Config, Rng, Street};

fn node(stacks: &[u32], moves: &[Action]) -> Node {
    let mut n = Node::new(&Config::new(stacks, 50, 100).unwrap());
    moves.iter().for_each(|&a| n.apply(a).unwrap());
    n
}

fn menu(sizes: &[f64], all_in: bool) -> BetMenu {
    BetMenu::new(std::array::from_fn(|_| vec![Level::new(sizes, all_in)])).unwrap()
}

#[test]
fn pot_fractions() {
    // Button opens: pot 150, call 50, so a pot raise is to 100 + 200.
    let n = node(&[10_000, 10_000], &[]);
    let got = menu(&[0.5, 1.0], true).actions(&n);
    assert_eq!(
        got[..],
        [Fold, Call, RaiseTo(200), RaiseTo(300), RaiseTo(10_000)]
    );
    // Flop after limp and check: pot 200.
    let n = node(&[10_000, 10_000], &[Call, Check]);
    assert_eq!(
        menu(&[0.5, 1.0], false).actions(&n)[..],
        [Check, RaiseTo(100), RaiseTo(200)]
    );
}

#[test]
fn clamping_and_merging() {
    // Pot 200, minimum bet 100: 0.1, 0.2 and 0.5 pot all become 100.
    let n = node(&[10_000, 10_000], &[Call, Check]);
    assert_eq!(
        menu(&[0.1, 0.2, 0.5, 1.0], false).actions(&n)[..],
        [Check, RaiseTo(100), RaiseTo(200)]
    );
    // Sizes beyond the stack become one all-in.
    assert_eq!(
        menu(&[30.0, 60.0, 1e30], true).actions(&n)[..],
        [Check, RaiseTo(6000), RaiseTo(9900)]
    );
    // Only the short all-in raise is left.
    let n = node(&[10_000, 350], &[RaiseTo(200), RaiseTo(300)]);
    assert_eq!(
        menu(&[0.5, 1.0], true).actions(&n)[..],
        [Fold, Call, RaiseTo(350)]
    );
    // A covering player does not bet more than the opponent can match.
    let n = node(&[10_000, 1000], &[Call, Check]);
    assert_eq!(
        menu(&[1.0], true).actions(&n)[..],
        [Check, RaiseTo(200), RaiseTo(900)]
    );
}

/// Chips of a player who has folded do not raise the ceiling.
#[test]
fn folded_stack_does_not_count() {
    // Seats: small blind, big blind, button. The button folds.
    let mut n = node(&[5000, 3000, 10_000], &[]);
    assert_eq!(menu(&[1.0], true).actions(&n)[3], RaiseTo(5000));
    n.apply(Fold).unwrap();
    assert_eq!(menu(&[1.0], true).actions(&n)[3], RaiseTo(3000));
}

#[test]
fn fourteen_fractions_and_all_in() {
    let sizes: Vec<f64> = (1..=MAX_SIZES).map(|x| x as f64 * 0.5).collect();
    let list = menu(&sizes, true).actions(&node(&[100_000, 100_000], &[]));
    // Fold, call, 14 fractions of 200 on top of 100, all-in.
    assert_eq!(list.len(), 17);
    for (i, a) in list[2..16].iter().enumerate() {
        assert_eq!(*a, RaiseTo(200 + 100 * i as u32));
    }
    assert_eq!(list[16], RaiseTo(100_000));
}

#[test]
fn raise_number_selects_the_level() {
    let m = BetMenu::new(std::array::from_fn(|_| {
        vec![
            Level::new(&[1.0], false),
            Level::new(&[2.0], false),
            Level::new(&[], true),
        ]
    }))
    .unwrap();
    let mut n = node(&[10_000, 10_000], &[]);
    assert_eq!(m.actions(&n)[2..], [RaiseTo(300)]);
    n.apply(RaiseTo(300)).unwrap();
    // Pot 400, call 200: twice 600 on top of 300.
    assert_eq!((n.raises, &m.actions(&n)[2..]), (1, &[RaiseTo(1500)][..]));
    n.apply(RaiseTo(1500)).unwrap();
    assert_eq!((n.raises, &m.actions(&n)[2..]), (2, &[RaiseTo(10_000)][..]));
    n.apply(Call).unwrap();
    assert_eq!((n.state.street(), n.raises), (Street::Flop, 0));
}

#[test]
fn bad_menus_are_rejected() {
    let with = |l: Vec<Level>| {
        BetMenu::new([
            l,
            vec![Level::new(&[], true)],
            vec![Level::new(&[], true)],
            vec![Level::new(&[], true)],
        ])
    };
    let s = Street::Preflop;
    assert_eq!(with(vec![]), Err(MenuError::NoLevels(s)));
    assert_eq!(
        with(vec![Level::new(&[], false)]),
        Err(MenuError::SizeCount(s))
    );
    let many: Vec<f64> = (1..=MAX_SIZES + 1).map(|x| x as f64).collect();
    for all_in in [false, true] {
        assert!(with(vec![Level::new(&many[..MAX_SIZES], all_in)]).is_ok());
        assert_eq!(
            with(vec![Level::new(&many, all_in)]),
            Err(MenuError::SizeCount(s))
        );
    }
    for f in [&[0.0][..], &[-1.0], &[f64::NAN], &[1.0, 1.0], &[2.0, 1.0]] {
        assert_eq!(
            with(vec![Level::new(f, true)]),
            Err(MenuError::BadFraction(s))
        );
    }
}

/// Random hands with random stacks: every offered action is accepted by the
/// engine, raises increase strictly, and any legal raise can be translated.
#[test]
fn always_legal() {
    let mut rng = Rng::new(5);
    let fourteen: Vec<f64> = (1..=MAX_SIZES).map(|x| x as f64 * 0.2).collect();
    let menus = [
        BetMenu::heads_up(),
        BetMenu::six_max(),
        menu(&fourteen, true),
        menu(&[0.01], false),
    ];
    let mut checked = 0u64;
    for hand in 0..100_000 {
        let m = &menus[hand % menus.len()];
        let players = rng.range(2, 9) as usize;
        let stacks: Vec<u32> = (0..players)
            .map(|_| {
                let top = [150, 1000, 20_000][rng.below(3) as usize];
                rng.range(1, top)
            })
            .collect();
        let mut n = Node::new(&Config::new(&stacks, 50, 100).unwrap());
        while let Some(legal) = n.state.legal_actions() {
            let list = m.actions(&n);
            assert!(list.len() >= 2 || legal.raise_to.is_none());
            let mut last = 0;
            for &a in list.iter() {
                let mut next = n;
                next.apply(a).unwrap_or_else(|e| panic!("{a:?}: {e}"));
                checked += 1;
                if let RaiseTo(x) = a {
                    assert!(x > last);
                    last = x;
                }
            }
            assert_eq!(last > 0, legal.raise_to.is_some());
            if let Some((min, max)) = legal.raise_to {
                let to = rng.range(min, max);
                let t = m.translate(&n, to).unwrap();
                assert!((0.0..=1.0).contains(&t.p_low));
                assert!(list.contains(&RaiseTo(t.low)) && list.contains(&RaiseTo(t.high)));
                assert!(t.low == t.high || (t.low < to && to < t.high));
            }
            n.apply(list[rng.below(list.len() as u32) as usize])
                .unwrap();
        }
    }
    assert!(checked > 1_000_000);
}

#[test]
fn pseudo_harmonic_mapping() {
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-12, "{a} {b}");
    near(pseudo_harmonic(0.5, 1.0, 0.5), 1.0);
    near(pseudo_harmonic(0.5, 1.0, 1.0), 0.0);
    // (1 - 0.75) * 1.5 / (0.5 * 1.75) = 3/7.
    near(pseudo_harmonic(0.5, 1.0, 0.75), 3.0 / 7.0);
    // The even split lies at (a + b + 2ab) / (a + b + 2).
    for (a, b) in [(0.0, 1.0), (0.5, 1.0), (0.33, 0.75), (1.0, 20.0)] {
        near(
            pseudo_harmonic(a, b, (a + b + 2.0 * a * b) / (a + b + 2.0)),
            0.5,
        );
        let p: Vec<f64> = (0..=100)
            .map(|i| pseudo_harmonic(a, b, a + (b - a) * i as f64 / 100.0))
            .collect();
        assert!(p.windows(2).all(|w| w[0] > w[1]));
    }
}

#[test]
fn translation_in_chips() {
    let m = menu(&[0.5, 1.0], false);
    let n = node(&[10_000, 10_000], &[Call, Check]); // pot 200: bets 100, 200
    let t = m.translate(&n, 150).unwrap();
    assert_eq!((t.low, t.high), (100, 200));
    assert!((t.p_low - 3.0 / 7.0).abs() < 1e-12);
    assert_eq!((t.pick(0.0), t.pick(0.43)), (RaiseTo(100), RaiseTo(200)));
    for (to, want) in [(100, 100), (200, 200), (5000, 200)] {
        let t = m.translate(&n, to).unwrap();
        assert_eq!((t.low, t.high, t.p_low), (want, want, 1.0));
    }
    let m = menu(&[1.0], false);
    assert_eq!(m.translate(&n, 120).unwrap().low, 200);
    // The unit is the pot after a call: raise over a bet of 100 into 200.
    let n = node(&[10_000, 10_000], &[Call, Check, RaiseTo(100)]);
    let t = menu(&[0.5, 1.0], false).translate(&n, 400).unwrap();
    assert_eq!((t.low, t.high), (300, 500));
    assert!((t.p_low - 3.0 / 7.0).abs() < 1e-12);
}

/// Counted by hand: 2 big blinds each and all-in as the only raise.
#[test]
fn tree_count_by_hand() {
    let cfg = Config::new(&[200, 200], 50, 100).unwrap();
    let c = count(&cfg, &menu(&[], true), 1000).unwrap();
    // Preflop: button acts; blind after a limp; blind after a shove; button
    // after limp and shove. Ends: fold; f/c after shove; f/c after limp-shove.
    assert_eq!(
        (c[0].decisions, c[0].actions, c[0].ends),
        (4, 3 + 2 + 2 + 2, 5)
    );
    // Later streets: check or shove twice, answers to a shove twice.
    assert_eq!((c[1].decisions, c[1].actions, c[1].ends), (4, 8, 4));
    assert_eq!((c[2], c[3].decisions, c[3].ends), (c[1], 4, 5));
    assert_eq!(bytes(&c, [169, 2, 2, 2], 8), (9 * 169 + 3 * 8 * 2) * 8);
    assert!(count(&cfg, &menu(&[], true), 15).is_none());
}
