//! Random playouts checked against a slow model kept inside this test. The
//! model records what every player paid and settles the hand chip by chip.

use pz_engine::*;

#[derive(Clone)]
struct Model {
    n: usize,
    start: Vec<Chips>,
    paid: Vec<Chips>,
    dead: Chips,
    folded: Vec<bool>,
    /// Bet of each player on this street.
    bet: Vec<Chips>,
    /// Every value the bet to match took on this street.
    levels: Vec<Chips>,
    /// Index into `levels` at each player's last action.
    acted_at: Vec<Option<usize>>,
    /// The search for the next player starts at this seat.
    from: usize,
    bb: Chips,
}

impl Model {
    fn new(stacks: &[Chips], sb: Chips, bb: Chips, antes: &[Chips], mode: AnteMode) -> Model {
        let n = stacks.len();
        let mut m = Model {
            n,
            start: stacks.to_vec(),
            paid: vec![0; n],
            dead: 0,
            folded: vec![false; n],
            bet: vec![0; n],
            levels: vec![bb],
            acted_at: vec![None; n],
            from: if n == 2 { 1 } else { 2 },
            bb,
        };
        for p in 0..n {
            let a = antes[p].min(stacks[p]);
            let (s, b) = if n == 2 { (1, 0) } else { (0, 1) };
            let blind = if p == s {
                sb
            } else if p == b {
                bb
            } else {
                0
            };
            let blind = blind.min(stacks[p] - a);
            if mode == AnteMode::Dead {
                m.dead += a;
                m.start[p] -= a; // from here on the ante does not belong to p
            } else {
                m.paid[p] += a;
            }
            m.paid[p] += blind;
            m.bet[p] = blind;
        }
        m
    }

    fn left(&self, p: usize) -> Chips {
        self.start[p] - self.paid[p]
    }

    /// Expected legal actions from the full betting record of the street.
    fn legal(&self, p: usize) -> LegalActions {
        let cur = *self.levels.last().unwrap();
        let full = self
            .levels
            .windows(2)
            .map(|w| w[1] - w[0])
            .max()
            .unwrap_or(0)
            .max(self.bb);
        let open = self.acted_at[p].is_none_or(|i| cur - self.levels[i] >= full);
        let all_in = self.bet[p] + self.left(p);
        LegalActions {
            to_call: (cur - self.bet[p]).min(self.left(p)),
            raise_to: (open && self.can_be_matched(p) && all_in > cur)
                .then(|| ((cur + full).min(all_in), all_in)),
        }
    }

    /// Whether an opponent of `p` can bet more than the current bet.
    fn can_be_matched(&self, p: usize) -> bool {
        let cur = *self.levels.last().unwrap();
        self.rivals(p)
            .iter()
            .any(|&q| self.bet[q] + self.left(q) > cur)
    }

    /// Opponents of `p` who are in the hand and have chips.
    fn rivals(&self, p: usize) -> Vec<usize> {
        (0..self.n)
            .filter(|&q| q != p && !self.folded[q] && self.left(q) > 0)
            .collect()
    }

    /// Checks that the rule behind `can_be_matched` costs nothing: at a spot
    /// where it forbids raising, a raise to any size leads to the same final
    /// stacks as a call, whatever the opponents do afterwards. They can only
    /// fold or go all-in for less, so every continuation is tried.
    fn assert_raise_is_pointless(&self, p: usize, ranks: &[HandRank; 9]) {
        let rivals = self.rivals(p);
        let cur = *self.levels.last().unwrap();
        let all_in = self.bet[p] + self.left(p);
        for to in [cur + 1, (cur + 1 + all_in) / 2, all_in] {
            for folds in 0u32..1 << rivals.len() {
                let end = [Action::Call, Action::RaiseTo(to)].map(|first| {
                    let mut m = self.clone();
                    m.act(p, first);
                    for _ in &rivals {
                        let q = m.next_actor().expect("a rival owes chips");
                        let i = rivals.iter().position(|&r| r == q).unwrap();
                        let fold = folds >> i & 1 == 1;
                        m.act(q, if fold { Action::Fold } else { Action::Call });
                        assert!(fold || m.left(q) == 0);
                    }
                    assert_eq!(m.next_actor(), None);
                    m.settle(ranks, &mut Stats::default())
                });
                assert_eq!(end[0], end[1], "raise to {to} by seat {p}");
            }
        }
    }

    /// First player from `from` on who has not acted or owes chips.
    fn next_actor(&self) -> Option<usize> {
        let cur = *self.levels.last().unwrap();
        (0..self.n).map(|i| (self.from + i) % self.n).find(|&p| {
            !self.folded[p] && self.left(p) > 0 && (self.acted_at[p].is_none() || self.bet[p] < cur)
        })
    }

    fn pay(&mut self, p: usize, x: Chips) {
        self.paid[p] += x;
        self.bet[p] += x;
    }

    fn act(&mut self, p: usize, a: Action) {
        match a {
            Action::Fold => self.folded[p] = true,
            Action::Check => {}
            Action::Call => self.pay(p, self.legal(p).to_call),
            Action::RaiseTo(to) => {
                self.pay(p, to - self.bet[p]);
                self.levels.push(to);
            }
            Action::AllIn => unreachable!(),
        }
        self.acted_at[p] = Some(self.levels.len() - 1);
        self.from = p + 1;
    }

    fn new_street(&mut self) {
        self.bet = vec![0; self.n];
        self.levels = vec![0];
        self.acted_at = vec![None; self.n];
        self.from = 0;
    }

    /// Nobody still in the hand with chips behind owes anything.
    fn assert_round_closed(&self) {
        let top = (0..self.n)
            .filter(|&p| !self.folded[p])
            .map(|p| self.bet[p])
            .max()
            .unwrap();
        let open: Vec<usize> = (0..self.n)
            .filter(|&p| !self.folded[p] && self.left(p) > 0)
            .collect();
        for &p in &open {
            assert_eq!(
                self.bet[p],
                top.max(self.bet[p]),
                "round closed with a debt"
            );
            assert!(
                open.len() < 2 || self.acted_at[p].is_some(),
                "player was skipped"
            );
        }
    }

    /// Final stacks: go through the contributions one chip layer at a time.
    fn settle(&self, ranks: &[HandRank; 9], stats: &mut Stats) -> Vec<Chips> {
        let mut end: Vec<Chips> = (0..self.n).map(|p| self.left(p)).collect();
        let live: Vec<usize> = (0..self.n).filter(|&p| !self.folded[p]).collect();
        let mut pots: Vec<(Chips, Vec<usize>)> = Vec::new();
        if self.dead > 0 {
            pots.push((self.dead, live.clone()));
        }
        for layer in 1..=*self.paid.iter().max().unwrap() {
            let payers: Vec<usize> = (0..self.n).filter(|&p| self.paid[p] >= layer).collect();
            if let [p] = payers[..] {
                if !self.folded[p] {
                    end[p] += 1; // nobody matched this chip
                    continue;
                }
            }
            let can_win: Vec<usize> = live
                .iter()
                .copied()
                .filter(|&p| self.paid[p] >= layer)
                .collect();
            match pots.last_mut() {
                Some(pot) if pot.1 == can_win || can_win.is_empty() => {
                    pot.0 += payers.len() as Chips;
                }
                _ => pots.push((payers.len() as Chips, can_win)),
            }
        }
        stats.side_pots += (pots.len() >= 3) as u32;
        for (mut amount, who) in pots {
            let best = who.iter().map(|&p| ranks[p]).max().unwrap();
            let winners: Vec<usize> = who.into_iter().filter(|&p| ranks[p] == best).collect();
            stats.odd_chips += (amount % winners.len() as Chips != 0) as u32;
            // Hand out one chip at a time, starting left of the button.
            for &p in winners.iter().cycle() {
                if amount == 0 {
                    break;
                }
                end[p] += 1;
                amount -= 1;
            }
        }
        end
    }
}

#[derive(Default, Debug)]
struct Stats {
    hands: u32,
    actions: u32,
    showdowns: u32,
    /// Hands with a main pot and at least two side pots.
    side_pots: u32,
    odd_chips: u32,
    short_raises: u32,
    /// Decisions where a player who had acted faced a raise but could not raise
    /// although they had the chips.
    closed: u32,
    over_at_start: u32,
    /// Decisions where only the lack of an opponent able to match forbids a
    /// raise.
    pointless: u32,
}

fn choose(l: &LegalActions, rng: &mut Rng) -> Action {
    let passive = if l.can_check() {
        Action::Check
    } else {
        Action::Call
    };
    match (rng.below(10), l.raise_to) {
        (0..=1, _) if l.can_fold() => Action::Fold,
        (2..=3, Some((min, _))) => Action::RaiseTo(min),
        (4, Some((_, max))) => Action::RaiseTo(max),
        (5, Some((min, max))) => Action::RaiseTo(rng.range(min, max)),
        _ => passive,
    }
}

/// Everything outside the reported legal set must be refused without a change.
fn assert_rejects_others(s: &State, l: &LegalActions) {
    let mut bad = vec![if l.can_check() {
        Action::Fold
    } else {
        Action::Check
    }];
    if l.can_check() {
        bad.push(Action::Call);
    }
    match l.raise_to {
        Some((min, max)) => bad.extend([Action::RaiseTo(min - 1), Action::RaiseTo(max + 1)]),
        None => bad.extend([s.current_bet() + 1, 1_000_000].map(Action::RaiseTo)),
    }
    for a in bad {
        let mut c = *s;
        assert!(c.apply(a).is_err(), "{a:?} was accepted in {s:?}");
        assert_eq!(c, *s);
    }
}

fn run(seed: u64, hands: u32, stats: &mut Stats) {
    let mut rng = Rng::new(seed);
    let mut deck = Card::deck();
    for _ in 0..hands {
        let n = rng.range(2, 9) as usize;
        let bb = rng.range(1, 12);
        let sb = rng.range(0, bb);
        // Mix of tiny and larger stacks so that short all-ins are common.
        let deep = [15, 60, 300][rng.below(3) as usize];
        let stacks: Vec<Chips> = (0..n).map(|_| rng.range(1, deep)).collect();
        let (antes, mode) = match rng.below(4) {
            0 => (vec![rng.range(1, 5); n], AnteMode::Matched),
            1 => {
                let mut a = vec![0; n];
                a[(n > 2) as usize] = bb;
                (a, AnteMode::Dead)
            }
            _ => (vec![0; n], AnteMode::Matched),
        };
        let total: Chips = stacks.iter().sum();
        let cfg = Config::new(&stacks, sb, bb)
            .unwrap()
            .with_antes(&antes, mode)
            .unwrap();
        let deal = Deal::random(&mut rng, &mut deck, n);
        let mut s = State::new(&cfg);
        let mut m = Model::new(&stacks, sb, bb, &antes, mode);
        stats.over_at_start += s.is_terminal() as u32;
        let mut steps = 0;
        while let Some(p) = s.to_act() {
            let l = s.legal_actions().unwrap();
            assert_eq!(l, m.legal(p), "seat {p} in {s:?}");
            assert_eq!(Some(p), m.next_actor(), "{s:?}");
            assert!(!s.has_folded(p) && s.stack(p) > 0);
            if !(0..n).any(|q| q != p && !m.folded[q] && m.left(q) > 0) {
                // Everyone else is all-in: only a real debt needs a decision.
                assert!((0..n).any(|q| !m.folded[q] && m.bet[q] > m.bet[p]), "{s:?}");
            }
            assert_eq!(
                (0..n).map(|q| s.stack(q)).sum::<Chips>() + s.pot_total(),
                total
            );
            assert_eq!(
                s.pots().as_slice().iter().map(|q| q.amount).sum::<Chips>(),
                s.pot_total()
            );
            assert_rejects_others(&s, &l);
            if s.stack(p) > l.to_call && !m.rivals(p).is_empty() && !m.can_be_matched(p) {
                stats.pointless += 1;
                let ranks = std::array::from_fn(|_| HandRank(rng.range(1, 3)));
                m.assert_raise_is_pointless(p, &ranks);
            }
            stats.closed += (l.raise_to.is_none()
                && m.acted_at[p].is_some()
                && s.stack(p) > l.to_call
                && (0..n).any(|q| q != p && !s.has_folded(q) && s.stack(q) > 0))
                as u32;

            let a = choose(&l, &mut rng);
            if let (Action::RaiseTo(to), Some((min, max))) = (a, l.raise_to) {
                let full = m
                    .levels
                    .windows(2)
                    .map(|w| w[1] - w[0])
                    .max()
                    .unwrap_or(0)
                    .max(bb);
                stats.short_raises += (to - s.current_bet() < full) as u32;
                assert!(
                    to - s.current_bet() >= full
                        || (min == max && s.stack(p) + s.street_bet(p) == to)
                );
            }
            if a == Action::RaiseTo(s.street_bet(p) + s.stack(p)) {
                let (mut x, mut y) = (s, s);
                x.apply(a).unwrap();
                y.apply(Action::AllIn).unwrap();
                assert_eq!(x, y);
            }
            let street = s.street();
            m.act(p, a);
            s.apply(a).unwrap();
            if s.street() != street {
                assert_eq!(s.street() as u8, street as u8 + 1, "a street was skipped");
                m.assert_round_closed();
                m.new_street();
            }
            steps += 1;
            assert!(steps < 5000, "the hand does not end");
        }
        if s.phase() == Phase::Showdown {
            m.assert_round_closed();
            assert!(s.in_hand_mask().count_ones() >= 2);
            let chips = (0..n)
                .filter(|&p| !s.has_folded(p) && m.left(p) > 0)
                .count();
            assert!(
                chips < 2 || s.street() == Street::River,
                "betting ended too early"
            );
        } else {
            assert_eq!(s.in_hand_mask().count_ones(), 1);
        }
        assert!((0..n).all(|p| s.has_folded(p) == m.folded[p]));
        // Half of the hands use strengths 1..=3 to make ties frequent.
        let ranks = if rng.below(2) == 0 {
            std::array::from_fn(|_| HandRank(rng.range(1, 3)))
        } else {
            deal.ranks(s.in_hand_mask())
        };
        let end = s.final_stacks(&ranks);
        assert_eq!(end[..n], m.settle(&ranks, stats)[..], "{s:?}");
        assert_eq!(end.iter().sum::<Chips>(), total);
        assert_eq!(s.payoffs(&ranks).iter().sum::<i32>(), 0);
        assert_eq!(s.payoffs_for(&deal).iter().sum::<i32>(), 0);
        stats.hands += 1;
        stats.actions += steps;
        stats.showdowns += (s.phase() == Phase::Showdown) as u32;
    }
}

#[test]
fn random_playouts_match_the_model() {
    let hands = match std::env::var("PZ_FUZZ_HANDS") {
        Ok(v) => v.parse().expect("PZ_FUZZ_HANDS must be a number"),
        Err(_) => 100_000,
    };
    let mut stats = Stats::default();
    run(7, hands, &mut stats);
    println!("{stats:?}");
    // The interesting cases must really occur.
    if hands >= 100_000 {
        for x in [
            stats.side_pots,
            stats.odd_chips,
            stats.short_raises,
            stats.closed,
            stats.over_at_start,
            stats.pointless,
        ] {
            assert!(x > 100, "{stats:?}");
        }
    }
}
