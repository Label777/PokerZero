//! Hand-made rule cases. Expected numbers are worked out by hand.

use pz_engine::Action::{AllIn, Call, Check, Fold, RaiseTo};
use pz_engine::*;

fn table(stacks: &[Chips]) -> State {
    State::new(&Config::new(stacks, 50, 100).unwrap())
}

fn play(mut s: State, actions: &[Action]) -> State {
    for (i, a) in actions.iter().enumerate() {
        s.apply(*a)
            .unwrap_or_else(|e| panic!("action {i} {a:?}: {e}"));
    }
    s
}

/// Final stacks with abstract hand strengths per seat (higher wins).
fn ends(s: &State, strength: &[u32]) -> Vec<Chips> {
    let ranks = std::array::from_fn(|p| HandRank(strength.get(p).copied().unwrap_or(0)));
    s.final_stacks(&ranks)[..s.players()].to_vec()
}

fn pots(s: &State) -> Vec<(Chips, u16)> {
    s.pots()
        .as_slice()
        .iter()
        .map(|p| (p.amount, p.eligible))
        .collect()
}

fn raise(s: &State) -> Option<(Chips, Chips)> {
    s.legal_actions().unwrap().raise_to
}

#[test]
fn heads_up_blinds_and_order() {
    let s = table(&[1000, 1000]);
    // The button (last seat) posts the small blind and opens pre-flop.
    assert_eq!((s.street_bet(0), s.street_bet(1)), (100, 50));
    assert_eq!(s.to_act(), Some(1));
    let s = play(s, &[Call]);
    assert_eq!((s.to_act(), s.street()), (Some(0), Street::Preflop));
    let s = play(s, &[Check]);
    // The big blind opens every later street.
    assert_eq!((s.to_act(), s.street()), (Some(0), Street::Flop));
    let s = play(s, &[Check, Check]);
    assert_eq!((s.to_act(), s.street()), (Some(0), Street::Turn));
}

#[test]
fn blinds_and_order_with_three_and_six() {
    let s = table(&[1000; 3]);
    assert_eq!(
        (s.street_bet(0), s.street_bet(1), s.street_bet(2)),
        (50, 100, 0)
    );
    assert_eq!(s.to_act(), Some(2));
    let s = play(table(&[1000; 6]), &[Fold, Call, Fold, Fold, Call]);
    assert_eq!(s.to_act(), Some(1)); // big blind option
    let s = play(s, &[Check]);
    assert_eq!(
        (s.street(), s.to_act(), s.board_len()),
        (Street::Flop, Some(0), 3)
    );
}

#[test]
fn big_blind_option_allows_a_raise() {
    let s = play(table(&[1000; 3]), &[Call, Call]);
    assert_eq!(s.legal_actions().unwrap().to_call, 0);
    assert_eq!(raise(&s), Some((200, 1000)));
    // After the raise the callers may raise again.
    let s = play(s, &[RaiseTo(300)]);
    assert_eq!((s.to_act(), raise(&s)), (Some(2), Some((500, 1000))));
}

#[test]
fn minimum_raise_follows_the_last_full_raise() {
    let mut s = table(&[10_000; 4]);
    assert_eq!(raise(&s), Some((200, 10_000)));
    assert_eq!(
        s.apply(RaiseTo(199)),
        Err(IllegalAction::RaiseTooSmall { min: 200 })
    );
    s.apply(RaiseTo(350)).unwrap(); // +250
    assert_eq!(raise(&s), Some((600, 10_000)));
    s.apply(RaiseTo(1000)).unwrap(); // +650
    assert_eq!(raise(&s), Some((1650, 10_000)));
    assert_eq!(
        s.apply(RaiseTo(10_001)),
        Err(IllegalAction::RaiseTooLarge { max: 10_000 })
    );
    let s = play(s, &[Fold, Fold, Call]);
    // A new street starts again from the big blind.
    assert_eq!(s.street(), Street::Flop);
    assert_eq!(raise(&s), Some((100, 9000)));
}

#[test]
fn check_call_fold_legality() {
    let mut s = table(&[1000; 3]);
    assert_eq!(s.apply(Check), Err(IllegalAction::CannotCheckFacingBet));
    let mut s = play(s, &[Call, Call]);
    let before = s;
    assert_eq!(s.apply(Fold), Err(IllegalAction::NothingToFoldTo));
    assert_eq!(s.apply(Call), Err(IllegalAction::NothingToCall));
    assert_eq!(s, before, "a rejected action must not change the state");
    let mut s = play(table(&[1000; 3]), &[Fold, Fold]);
    assert_eq!(
        (s.phase(), s.to_act(), s.legal_actions()),
        (Phase::Folded, None, None)
    );
    assert_eq!(s.apply(Check), Err(IllegalAction::HandIsOver));
}

#[test]
fn one_short_all_in_does_not_reopen() {
    // Seat 3 raises to 300 (+200), seat 0 is all-in for 450 (+150 < 200).
    let s = play(
        table(&[450, 5000, 5000, 5000]),
        &[Fold, RaiseTo(300), AllIn],
    );
    // The big blind has not acted yet: full rights, increment still 200.
    assert_eq!((s.to_act(), raise(&s)), (Some(1), Some((650, 5000))));
    let mut s = play(s, &[Call]);
    let l = s.legal_actions().unwrap();
    assert_eq!((s.to_act(), l.to_call, l.raise_to), (Some(3), 150, None));
    assert_eq!(s.apply(RaiseTo(2000)), Err(IllegalAction::RaiseNotAllowed));
    assert_eq!(s.apply(AllIn), Err(IllegalAction::RaiseNotAllowed));
    let s = play(s, &[Call]);
    assert_eq!((s.street(), s.to_act()), (Street::Flop, Some(1)));
}

#[test]
fn several_short_all_ins_reopen_together() {
    // Raise to 300 (+200), all-in 400 (+100), all-in 500 (+100): 200 in total.
    let stacks = [400, 500, 5000, 5000];
    let s = play(table(&stacks), &[Fold, RaiseTo(300), AllIn, AllIn]);
    // Seat 3 is alone with chips, so there is nobody to raise against.
    assert_eq!((s.to_act(), raise(&s)), (Some(3), None));

    // The same with a caller who has chips: now the raise is really allowed.
    let stacks = [400, 500, 5000, 5000, 5000];
    let s = play(table(&stacks), &[Fold, RaiseTo(300), Call, AllIn, AllIn]);
    assert_eq!((s.to_act(), raise(&s)), (Some(3), Some((700, 5000))));
    // One chip less in total and the betting stays closed.
    let stacks = [400, 499, 5000, 5000, 5000];
    let s = play(table(&stacks), &[Fold, RaiseTo(300), Call, AllIn, AllIn]);
    assert_eq!((s.to_act(), raise(&s)), (Some(3), None));
}

#[test]
fn reopening_is_counted_from_each_players_last_action() {
    // Flop: seat 0 bets 100, seat 1 all-in 160, seat 2 calls 160, seat 3 all-in
    // 220. Seat 0 faces +120 and may raise, seat 2 faces only +60 and may not.
    let s = play(table(&[5000, 260, 5000, 320]), &[Call, Call, Call, Check]);
    let s = play(s, &[RaiseTo(100), AllIn, Call, AllIn]);
    assert_eq!((s.to_act(), raise(&s)), (Some(0), Some((320, 4900))));
    let s = play(s, &[Call]);
    assert_eq!((s.to_act(), raise(&s)), (Some(2), None));
}

#[test]
fn full_all_in_raise_reopens() {
    let s = play(
        table(&[500, 5000, 5000, 5000]),
        &[Fold, RaiseTo(300), AllIn, Call],
    );
    assert_eq!((s.to_act(), raise(&s)), (Some(3), Some((700, 5000))));
}

#[test]
fn short_opening_bet_all_in() {
    // Flop: seat 0 checks, seat 1 is all-in for 40, below the big blind.
    let s = play(
        table(&[1000, 140, 1000]),
        &[Call, Call, Check, Check, AllIn],
    );
    assert_eq!((s.to_act(), raise(&s)), (Some(2), Some((140, 900))));
    let s = play(s, &[Call]);
    let l = s.legal_actions().unwrap();
    assert_eq!((s.to_act(), l.to_call, l.raise_to), (Some(0), 40, None));
}

#[test]
fn all_in_resolves_to_call_or_raise() {
    // Heads-up: the button opens for everything, the big blind has less.
    let s = play(table(&[300, 1000]), &[AllIn]);
    let l = s.legal_actions().unwrap();
    assert_eq!((l.to_call, l.raise_to), (200, None));
    let s = play(s, &[AllIn]);
    assert_eq!(
        (s.phase(), s.street(), s.board_len()),
        (Phase::Showdown, Street::Preflop, 5)
    );
    // 700 unmatched chips are returned at once.
    assert_eq!((s.stack(1), s.pot_total()), (700, 600));
    assert_eq!(ends(&s, &[2, 1]), [600, 700]);
    assert_eq!(ends(&s, &[1, 2]), [0, 1300]);
}

#[test]
fn main_and_side_pots() {
    // Seat 3 covers everybody, so it can only call the 700.
    let s = play(table(&[100, 300, 700, 1000]), &[AllIn, Call, AllIn, AllIn]);
    assert_eq!(s.phase(), Phase::Showdown);
    assert_eq!(s.stack(3), 300);
    assert_eq!(pots(&s), [(400, 0b1111), (600, 0b1110), (800, 0b1100)]);
    assert_eq!(ends(&s, &[4, 3, 2, 1]), [400, 600, 800, 300]);
    assert_eq!(ends(&s, &[1, 2, 3, 4]), [0, 0, 0, 2100]);
    // The shortest and the biggest stack tie for the main pot.
    assert_eq!(ends(&s, &[4, 1, 1, 4]), [200, 0, 0, 1900]);
}

#[test]
fn folded_chips_stay_in_the_right_pots() {
    // Seat 3 puts in 400 and folds to a bigger bet; seat 0 is all-in for 150.
    let s = play(
        table(&[150, 2000, 2000, 2000]),
        &[Fold, RaiseTo(400), AllIn, Call],
    );
    let s = play(s, &[RaiseTo(500), Fold]);
    assert_eq!(s.phase(), Phase::Showdown);
    // Main 3 * 150, side 2 * 250; the last bet of 500 comes back.
    assert_eq!(pots(&s), [(450, 0b0011), (500, 0b0010)]);
    assert_eq!(ends(&s, &[9, 1]), [450, 2100, 2000, 1600]);
}

#[test]
fn uncalled_bet_returns_on_a_fold() {
    let s = play(table(&[1000; 3]), &[RaiseTo(700), Fold, Fold]);
    assert_eq!((s.pot_total(), s.stack(2)), (250, 900));
    assert_eq!(ends(&s, &[]), [950, 900, 1150]);
    // A walk: the big blind wins the small blind.
    let s = play(table(&[1000; 3]), &[Fold, Fold]);
    assert_eq!(s.payoffs(&[HandRank::NONE; 9])[..3], [-50, 50, 0]);
}

#[test]
fn odd_chips_go_left_of_the_button() {
    let cfg = Config::new(&[1000; 5], 1, 2).unwrap();
    // Seat 0 folds its small blind: 1 + 4 * 5 = 21 chips.
    let s = play(State::new(&cfg), &[RaiseTo(5), Call, Call, Fold, Call]);
    let s = play(s, &[Check; 12]);
    assert_eq!((s.phase(), s.pot_total()), (Phase::Showdown, 21));
    assert_eq!(ends(&s, &[9, 5, 5, 5, 5]), [999, 1001, 1000, 1000, 1000]);
    assert_eq!(ends(&s, &[9, 1, 5, 1, 5]), [999, 995, 1006, 995, 1005]);
    // 21 / 3 has no remainder; 21 / 2 gives the chip to the earlier seat.
    assert_eq!(ends(&s, &[0, 1, 5, 5, 5]), [999, 995, 1002, 1002, 1002]);
}

#[test]
fn odd_chips_are_split_per_pot() {
    // Pots of 3 * 7 = 21 and 2 * 4 = 8; seats 0 and 2 tie, seat 1 loses.
    let cfg = Config::new(&[7, 11, 11], 1, 2).unwrap();
    let s = play(State::new(&cfg), &[AllIn, AllIn, AllIn]);
    assert_eq!(pots(&s), [(21, 0b111), (8, 0b110)]);
    assert_eq!(ends(&s, &[5, 1, 5]), [11, 0, 18]);
    // Two remainder chips: 3-way tie for 20 = 7 + 7 + 6.
    let cfg = Config::new(&[100; 4], 1, 2)
        .unwrap()
        .with_antes(&[2, 0, 0, 0], AnteMode::Dead);
    let s = play(State::new(&cfg.unwrap()), &[RaiseTo(6), Fold, Call, Call]);
    let s = play(s, &[Check; 9]);
    assert_eq!(s.pot_total(), 20);
    assert_eq!(ends(&s, &[5, 5, 5, 0]), [99, 101, 100, 100]);
}

#[test]
fn heads_up_odd_chip_goes_to_the_big_blind() {
    // Matched bets of two players are always even, so use a dead ante.
    let cfg = Config::new(&[100, 100], 1, 2).unwrap();
    let cfg = cfg.with_antes(&[0, 1], AnteMode::Dead).unwrap();
    let s = play(
        State::new(&cfg),
        &[Call, Check, Check, Check, Check, Check, Check, Check],
    );
    assert_eq!(s.pot_total(), 5);
    assert_eq!(ends(&s, &[7, 7]), [101, 99]);
}

#[test]
fn short_big_blind() {
    // The big blind has 60; others still have to put in 100.
    let s = table(&[1000, 60, 1000]);
    assert_eq!(s.legal_actions().unwrap().to_call, 100);
    assert_eq!(raise(&s), Some((200, 1000)));
    let s = play(s, &[Call, Fold]);
    // 40 of the call come back; the pot is 60 + 60 + 50.
    assert_eq!((s.phase(), s.stack(2)), (Phase::Showdown, 940));
    assert_eq!(ends(&s, &[0, 2, 1]), [950, 170, 940]);
}

#[test]
fn forced_bets_can_end_the_betting() {
    // Big blind all-in for 30: the small blind's 50 already covers it.
    let s = table(&[30, 1000]);
    assert_eq!((s.phase(), s.board_len()), (Phase::Showdown, 5));
    assert_eq!(ends(&s, &[2, 1]), [60, 970]);
    // Small blind all-in for 20: the big blind has nothing to decide.
    let s = table(&[1000, 20]);
    assert_eq!(s.phase(), Phase::Showdown);
    assert_eq!(ends(&s, &[1, 2]), [980, 40]);
    // Big blind all-in for 60: the small blind still has a decision.
    let s = table(&[60, 1000]);
    assert_eq!((s.to_act(), raise(&s)), (Some(1), None));
}

#[test]
fn run_out_after_an_all_in_on_the_flop() {
    let s = play(table(&[1000, 1000]), &[Call, Check, AllIn, Call]);
    assert_eq!(
        (s.phase(), s.street(), s.board_len()),
        (Phase::Showdown, Street::Flop, 5)
    );
    // Two big stacks keep betting beside an all-in player.
    let s = play(table(&[200, 1000, 1000]), &[RaiseTo(200), AllIn, Call]);
    assert_eq!((s.phase(), s.to_act()), (Phase::Betting, Some(1)));
    let s = play(s, &[RaiseTo(300), Fold]);
    assert_eq!(s.phase(), Phase::Showdown);
    assert_eq!((s.pot_total(), s.stack(1)), (600, 800));
}

#[test]
fn no_raise_if_no_opponent_can_bet_more() {
    // Seat 0 has 80 in total, less than the big blind; seat 1 is all-in with the blind.
    let s = table(&[80, 100, 1000]);
    let mut t = s;
    assert_eq!((s.to_act(), raise(&s)), (Some(2), None));
    assert_eq!(t.apply(RaiseTo(200)), Err(IllegalAction::RaiseNotAllowed));
    assert_eq!(t.apply(AllIn), Err(IllegalAction::RaiseNotAllowed));
    let s = play(s, &[Call, Call]);
    assert_eq!((s.phase(), s.stack(2)), (Phase::Showdown, 900));
    assert_eq!(ends(&s, &[3, 2, 1]), [240, 40, 900]);

    // An opponent with exactly the current bet cannot match a raise either, one
    // chip more is enough. The maximum stays the whole stack.
    assert_eq!(raise(&table(&[100, 100, 1000])), None);
    assert_eq!(raise(&table(&[101, 100, 1000])), Some((200, 1000)));
    // It is enough that one of several opponents can.
    assert_eq!(raise(&table(&[60, 500, 1000])), Some((200, 1000)));
}

#[test]
fn matched_antes() {
    let cfg = Config::new(&[1000, 1000, 1000, 6], 50, 100).unwrap();
    let s = State::new(&cfg.with_antes(&[10; 4], AnteMode::Matched).unwrap());
    // Seat 3 is all-in on a short ante and is skipped; the bet is still 100.
    assert_eq!(
        (s.pot_total(), s.to_act(), s.current_bet()),
        (186, Some(2), 100)
    );
    let s = play(s, &[Call, Fold, Check]);
    let s = play(s, &[Check; 6]);
    // Main 4 * 6; side 4 + 4 + 4 of antes, 50 of the small blind, 200 of calls.
    assert_eq!(pots(&s), [(24, 0b1110), (262, 0b0110)]);
    assert_eq!(ends(&s, &[0, 1, 2, 3]), [940, 890, 1152, 24]);
}

#[test]
fn folded_player_with_the_largest_contribution() {
    // Uneven matched antes: seat 0 paid 50 + 1 and folds, the others paid 2.
    let cfg = Config::new(&[100; 3], 1, 2).unwrap();
    let s = State::new(&cfg.with_antes(&[50, 0, 0], AnteMode::Matched).unwrap());
    let s = play(play(s, &[Call, Fold, Check]), &[Check; 6]);
    assert_eq!(pots(&s), [(55, 0b110)]);
    assert_eq!(ends(&s, &[9, 1, 2]), [49, 98, 153]);
}

#[test]
fn dead_big_blind_ante() {
    let cfg = Config::new(&[1000, 1000, 1000], 50, 100).unwrap();
    let s = State::new(&cfg.with_antes(&[0, 100, 0], AnteMode::Dead).unwrap());
    assert_eq!((s.pot_total(), s.stack(1)), (250, 800));
    // The ante is not an uncalled bet: it is won by the caller.
    let s = play(s, &[Call, Fold, Check]);
    let s = play(s, &[Check; 6]);
    assert_eq!(ends(&s, &[0, 1, 2]), [950, 800, 1250]);
    // The ante takes the whole stack: it plays for the antes only.
    let cfg = Config::new(&[1000, 80, 1000], 50, 100).unwrap();
    let s = State::new(&cfg.with_antes(&[0, 100, 0], AnteMode::Dead).unwrap());
    let s = play(s, &[Call, Call]);
    let s = play(s, &[Check; 6]);
    assert_eq!(pots(&s), [(80, 0b111), (200, 0b101)]);
    assert_eq!(ends(&s, &[1, 9, 2]), [900, 80, 1100]);
}

#[test]
fn payoffs_from_cards() {
    let cards = |t: &str| Card::parse_many(t).unwrap();
    let mut deal = Deal::random(&mut Rng::new(1), &mut Card::deck(), 2);
    deal.holes[0].copy_from_slice(&cards("AhAd"));
    deal.holes[1].copy_from_slice(&cards("7c2d"));
    deal.board.copy_from_slice(&cards("7h7sKcQd3s"));
    let s = play(table(&[1000, 1000]), &[AllIn, Call]);
    assert_eq!(s.payoffs_for(&deal)[..2], [-1000, 1000]);
    deal.board.copy_from_slice(&cards("ThJsQcKdAs"));
    assert_eq!(s.payoffs_for(&deal)[..2], [0, 0]);
}

#[test]
fn bad_setups_are_rejected() {
    let e = |stacks: &[Chips], sb, bb| Config::new(stacks, sb, bb).unwrap_err();
    assert_eq!(e(&[100], 1, 2), ConfigError::PlayerCount);
    assert_eq!(e(&[100; 10], 1, 2), ConfigError::PlayerCount);
    assert_eq!(e(&[100, 0], 1, 2), ConfigError::EmptyStack);
    assert_eq!(e(&[100, 100], 3, 2), ConfigError::Blinds);
    assert_eq!(e(&[100, 100], 0, 0), ConfigError::Blinds);
    assert_eq!(e(&[i32::MAX as u32, 1], 1, 2), ConfigError::TooManyChips);
}
