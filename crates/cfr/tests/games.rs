//! Правила игр, лучший ответ и эксплуатируемость против независимых расчётов.

use pz_cfr::game::{Game, Turn};
use pz_cfr::games::{Kuhn, Leduc};
use pz_cfr::rng::Rng;
use pz_cfr::tree::Tree;

fn close(a: f64, b: f64, eps: f64) {
    assert!(
        (a - b).abs() <= eps,
        "{a} и {b} отличаются больше чем на {eps}"
    );
}

fn random_strategy<K: Copy + Eq + std::hash::Hash + Ord + std::fmt::Debug>(
    tree: &Tree<K>,
    seed: u64,
) -> Vec<f64> {
    let mut rng = Rng::new(seed);
    tree.strategy_from(|_, out| {
        // Иногда чистое действие, чтобы были и нулевые вероятности.
        if rng.below(4) == 0 {
            out.fill(0.0);
            out[rng.below(out.len())] = 1.0;
        } else {
            out.iter_mut().for_each(|x| *x = rng.next_f64() + 1e-3);
            let s: f64 = out.iter().sum();
            out.iter_mut().for_each(|x| *x /= s);
        }
    })
}

#[test]
fn infoset_counts() {
    assert_eq!(Tree::build(&Kuhn::new(2)).infosets.len(), 12);
    assert_eq!(Tree::build(&Kuhn::new(3)).infosets.len(), 48);
    // 936 = 6 карт * 6 историй + 30 пар (своя, общая) * 5 * 6 историй.
    assert_eq!(Tree::build(&Leduc::new()).infosets.len(), 936);
    // Без мастей: 3 * 6 + 9 * 5 * 6 = 288.
    assert_eq!(Tree::build(&Leduc::suit_isomorphic()).infosets.len(), 288);
}

fn zero_sum<G: Game>(game: &G, s: &G::State) {
    match game.turn(s) {
        Turn::Terminal => {
            let total: f64 = (0..game.num_players()).map(|p| game.utility(s, p)).sum();
            assert_eq!(total, 0.0);
        }
        Turn::Chance => {
            (0..game.num_outcomes(s)).for_each(|i| zero_sum(game, &game.outcome(s, i).1))
        }
        Turn::Player(_) => (0..game.num_actions(s)).for_each(|a| zero_sum(game, &game.apply(s, a))),
    }
}

#[test]
fn all_games_are_zero_sum() {
    zero_sum(&Kuhn::new(2), &Kuhn::new(2).root());
    zero_sum(&Kuhn::new(3), &Kuhn::new(3).root());
    zero_sum(&Leduc::new(), &Leduc::new().root());
}

/// Доигрывает раздачу с заданными картами до конца и возвращает u1.
fn play<G: Game>(game: &G, mut s: G::State, moves: &[usize]) -> f64 {
    for &a in moves {
        assert!(matches!(game.turn(&s), Turn::Player(_)));
        s = game.apply(&s, a);
    }
    assert_eq!(game.turn(&s), Turn::Terminal);
    game.utility(&s, 0)
}

#[test]
fn kuhn_payoffs() {
    let g = Kuhn::new(2);
    let deals: Vec<_> = (0..6).map(|i| g.outcome(&g.root(), i).1).collect();
    // Чек-чек: ±1; ставка-фолд: +1; ставка-колл: ±2; чек-ставка-фолд: -1; чек-ставка-колл: ±2.
    let sum = |m: &[usize]| deals.iter().map(|d| play(&g, *d, m)).collect::<Vec<_>>();
    assert_eq!(sum(&[1, 0]), vec![1.0; 6]);
    assert_eq!(sum(&[0, 1, 0]), vec![-1.0; 6]);
    for (m, size) in [(&[0, 0][..], 1.0), (&[1, 1], 2.0), (&[0, 1, 1], 2.0)] {
        let u = sum(m);
        assert_eq!(u.iter().filter(|&&x| x == size).count(), 3);
        assert_eq!(u.iter().filter(|&&x| x == -size).count(), 3);
    }
}

#[test]
fn leduc_terminals() {
    // Наибольший банк: 1 + 2*2 + 2*4 = 13 с игрока.
    fn walk(g: &Leduc, s: &pz_cfr::games::leduc::State, max: &mut f64, count: &mut usize) {
        match g.turn(s) {
            Turn::Terminal => {
                *max = max.max(g.utility(s, 0));
                *count += 1;
            }
            Turn::Chance => {
                (0..g.num_outcomes(s)).for_each(|i| walk(g, &g.outcome(s, i).1, max, count))
            }
            Turn::Player(_) => {
                (0..g.num_actions(s)).for_each(|a| walk(g, &g.apply(s, a), max, count))
            }
        }
    }
    let g = Leduc::new();
    let (mut max, mut count) = (0.0, 0);
    walk(&g, &g.root(), &mut max, &mut count);
    assert_eq!(max, 13.0);
    // Круг: 5 концов без фолда и 4 с фолдом. 30*4 + 120*5*9 = 5520.
    assert_eq!(count, 30 * 4 + 120 * 5 * 9);
}

/// Лучший ответ в Куне перебором всех чистых стратегий.
fn brute_force(players: usize, seeds: std::ops::Range<u64>) {
    let tree = Tree::build(&Kuhn::new(players));
    for seed in seeds {
        let base = random_strategy(&tree, seed);
        for p in 0..players {
            let mine: Vec<usize> = tree
                .infosets
                .iter()
                .filter(|s| s.player == p)
                .map(|s| s.offset)
                .collect();
            let mut s = base.clone();
            let mut best = f64::NEG_INFINITY;
            for code in 0u32..1 << mine.len() {
                for (i, &at) in mine.iter().enumerate() {
                    let bet = f64::from(code >> i & 1);
                    s[at] = 1.0 - bet;
                    s[at + 1] = bet;
                }
                best = best.max(tree.expected_values(&s)[p]);
            }
            close(tree.best_response_value(&base, p), best, 1e-12);
        }
    }
}

#[test]
fn best_response_equals_brute_force_kuhn2() {
    brute_force(2, 0..50);
}

#[test]
fn best_response_equals_brute_force_kuhn3() {
    brute_force(3, 0..1);
}

/// Кун, равномерная стратегия, вывод вручную.
///
/// Ответ игрока 1 (соперник равновероятен): с J выгоднее поставить
/// (½·1 − ½·2 = −½ против −1 или хуже при чеке), с Q ½ при ставке, с K ставка даёт 3/2,
/// а чек с последующим коллом ½·1 + ½·2 = 3/2. Итого (−½ + ½ + 3/2)/3 = 1/2.
/// Ответ игрока 2: J после ставки фолд −1, после чека ставка −½; Q: 0 и ½; K: 2 и 3/2.
/// Обе ветви по ½: (−3/4 + 1/4 + 7/4)/3 = 5/12. NashConv = 1/2 + 5/12 = 11/12.
#[test]
fn kuhn_uniform_by_hand() {
    let tree = Tree::build(&Kuhn::new(2));
    let u = tree.uniform();
    close(tree.best_response_value(&u, 0), 0.5, 1e-12);
    close(tree.best_response_value(&u, 1), 5.0 / 12.0, 1e-12);
    close(tree.exploitability(&u), 11.0 / 24.0, 1e-12);
}

/// Независимый расчёт для Leduc: свои правила, обход публичного дерева с
/// вектором весов по картам соперника. Код игры и дерева не используется.
mod leduc_reference {
    /// Вероятность действия: (карта, общая, ходы, действие, число действий).
    pub type Policy<'a> = &'a dyn Fn(u8, Option<u8>, &str, usize, usize) -> f64;

    pub struct Spot {
        pub round: usize,
        pub to_act: usize,
        pub raises: usize,
        pub first: bool,
        pub pot: [f64; 2],
        pub moves: String,
        pub board: Option<u8>,
    }

    pub fn root() -> Spot {
        Spot {
            round: 0,
            to_act: 0,
            raises: 0,
            first: true,
            pot: [1.0; 2],
            moves: String::new(),
            board: None,
        }
    }

    /// Сумма по картам соперника `w[o]` × выигрыш игрока `hero` с картой `card`
    /// при лучшей игре. Выбор `max` стоит снаружи суммы: чужая карта не видна.
    pub fn best(p: Policy, hero: usize, card: u8, w: [f64; 6], s: &Spot) -> f64 {
        let villain = 1 - hero;
        let facing = s.pot[s.to_act] < s.pot[1 - s.to_act];
        let mut acts = vec![];
        if facing {
            acts.push('f');
        }
        acts.push('c');
        if s.raises < 2 {
            acts.push('r');
        }
        let mut result = if s.to_act == hero {
            f64::NEG_INFINITY
        } else {
            0.0
        };
        for (i, &a) in acts.iter().enumerate() {
            let mut w2 = w;
            if s.to_act == villain {
                for o in 0..6u8 {
                    if w[o as usize] > 0.0 {
                        w2[o as usize] *= p(o, s.board, &s.moves, i, acts.len());
                    }
                }
            }
            let v = after(p, hero, card, w2, s, a, facing);
            if s.to_act == hero {
                result = result.max(v);
            } else {
                result += v;
            }
        }
        result
    }

    fn after(
        p: Policy,
        hero: usize,
        card: u8,
        w: [f64; 6],
        s: &Spot,
        a: char,
        facing: bool,
    ) -> f64 {
        let me = s.to_act;
        let mass: f64 = w.iter().sum();
        if a == 'f' {
            return if me == hero {
                -s.pot[hero] * mass
            } else {
                s.pot[me] * mass
            };
        }
        let mut pot = s.pot;
        pot[me] = pot[1 - me];
        let moves = format!("{}{a}", s.moves);
        if a == 'r' {
            pot[me] += [2.0, 4.0][s.round];
            let next = Spot {
                to_act: 1 - me,
                raises: s.raises + 1,
                first: false,
                pot,
                moves,
                ..*s
            };
            return best(p, hero, card, w, &next);
        }
        if !facing && s.first {
            return best(
                p,
                hero,
                card,
                w,
                &Spot {
                    to_act: 1 - me,
                    first: false,
                    pot,
                    moves,
                    ..*s
                },
            );
        }
        if s.round == 0 {
            let mut total = 0.0;
            for b in (0..6u8).filter(|&b| b != card) {
                let mut w2 = w.map(|x| x / 4.0);
                w2[b as usize] = 0.0;
                let next = Spot {
                    round: 1,
                    to_act: 0,
                    raises: 0,
                    first: true,
                    pot,
                    moves: format!("{moves}/"),
                    board: Some(b),
                };
                total += best(p, hero, card, w2, &next);
            }
            return total;
        }
        let board = s.board.unwrap() / 2;
        let score = |c: u8| {
            if c / 2 == board {
                100
            } else {
                i32::from(c / 2)
            }
        };
        (0..6u8)
            .map(|o| w[o as usize] * pot[hero] * f64::from((score(card) - score(o)).signum()))
            .sum()
    }

    pub fn nash_conv(p: Policy) -> f64 {
        (0..2)
            .map(|hero| {
                (0..6u8)
                    .map(|c| {
                        let mut w = [1.0 / 30.0; 6];
                        w[c as usize] = 0.0;
                        best(p, hero, c, w, &root())
                    })
                    .sum::<f64>()
            })
            .sum()
        // Игра с нулевой суммой: сумма u_i(σ) равна 0, NashConv = сумма лучших ответов.
    }
}

#[test]
fn leduc_uniform_matches_reference() {
    let tree = Tree::build(&Leduc::new());
    let reference = leduc_reference::nash_conv(&|_, _, _, _, n| 1.0 / n as f64);
    close(tree.nash_conv(&tree.uniform()), reference, 1e-10);
    close(tree.exploitability(&tree.uniform()), 2.373611111111, 1e-9);
}

#[test]
fn leduc_card_dependent_strategy_matches_reference() {
    // Неравномерная стратегия, зависящая от своей и общей карты (с мастью) и ходов.
    let raw = |c: u8, b: Option<u8>, moves: &str, a: usize| {
        let mut h = Rng::new(
            moves
                .bytes()
                .fold(u64::from(c) * 7 + u64::from(b.unwrap_or(6)), |x, m| {
                    x * 131 + u64::from(m)
                }),
        );
        (0..=a).map(|_| h.next_f64()).last().unwrap() + 0.01
    };
    let policy = |c: u8, b: Option<u8>, m: &str, a: usize, n: usize| {
        raw(c, b, m, a) / (0..n).map(|i| raw(c, b, m, i)).sum::<f64>()
    };
    let game = Leduc::new();
    let tree = Tree::build(&game);
    let s = tree.strategy_from(|set, out| {
        let (c, b, _) = set.key;
        let name = game.describe(set.key);
        let moves = name.split(':').nth(1).unwrap().to_string();
        let n = out.len();
        for (a, x) in out.iter_mut().enumerate() {
            *x = policy(c, (b < 6).then_some(b), &moves, a, n);
        }
    });
    close(
        tree.nash_conv(&s),
        leduc_reference::nash_conv(&policy),
        1e-10,
    );
}

/// Последний круг Leduc: ровно узлы игроков с открытой общей картой.
#[test]
fn leduc_last_round_is_the_one_with_a_board_card() {
    fn walk(game: &Leduc, s: &<Leduc as Game>::State, count: &mut [usize; 2]) {
        match game.turn(s) {
            Turn::Terminal => {}
            Turn::Chance => {
                (0..game.num_outcomes(s)).for_each(|i| walk(game, &game.outcome(s, i).1, count))
            }
            Turn::Player(_) => {
                let board = game.describe(game.key(s)).contains('|');
                assert_eq!(game.is_last_round(s), board);
                count[usize::from(board)] += 1;
                (0..game.num_actions(s)).for_each(|a| walk(game, &game.apply(s, a), count));
            }
        }
    }
    let game = Leduc::new();
    let mut count = [0; 2];
    walk(&game, &game.root(), &mut count);
    // 30 раздач: 6 узлов до общей карты; 5 продолжений, 4 карты, 6 узлов после.
    assert_eq!(count, [30 * 6, 30 * 5 * 4 * 6]);
}

/// Размах выигрышей совпадает с настоящим.
#[test]
fn payoff_range_is_exact() {
    fn extremes<G: Game>(game: &G, s: &G::State, out: &mut [(f64, f64)]) {
        match game.turn(s) {
            Turn::Terminal => {
                for (p, (lo, hi)) in out.iter_mut().enumerate() {
                    let u = game.utility(s, p);
                    *lo = lo.min(u);
                    *hi = hi.max(u);
                }
            }
            Turn::Chance => {
                (0..game.num_outcomes(s)).for_each(|i| extremes(game, &game.outcome(s, i).1, out))
            }
            Turn::Player(_) => {
                (0..game.num_actions(s)).for_each(|a| extremes(game, &game.apply(s, a), out))
            }
        }
    }
    fn check<G: Game>(game: &G) {
        let mut out = vec![(0.0, 0.0); game.num_players()];
        extremes(game, &game.root(), &mut out);
        let range = out.iter().map(|(lo, hi)| hi - lo).fold(0.0, f64::max);
        assert_eq!(game.payoff_range(), range);
    }
    check(&Kuhn::new(2));
    check(&Kuhn::new(3));
    check(&Leduc::new());
    check(&Leduc::big_first_bet());
}

/// Выплаты leduc-big: первый круг по 10, второй по 4.
#[test]
fn leduc_big_payoffs() {
    let g = Leduc::big_first_bet();
    let deal = g.outcome(&g.root(), 0).1;
    assert_eq!(play(&g, deal, &[1, 0]), 1.0); // ставка, фолд
    assert_eq!(play(&g, deal, &[1, 2, 0]), -11.0); // ставка, рейз, фолд
    let call = |s, moves: &[usize]| moves.iter().fold(s, |s, &a| g.apply(&s, a));
    let one = g.outcome(&call(deal, &[1, 1]), 0).1; // по одной ставке: 1 + 10
    assert_eq!(play(&g, one, &[1, 0]), 11.0);
    assert_eq!(play(&g, one, &[1, 2, 0]), -15.0); // 11 + 4
    let two = g.outcome(&call(deal, &[1, 2, 1]), 0).1; // по две: 1 + 20
    assert_eq!(play(&g, two, &[1, 2, 0]), -25.0);
    assert_eq!(play(&g, two, &[1, 2, 1]).abs() % 29.0, 0.0); // вскрытие: ±29 или делёж
    assert_eq!(g.payoff_range(), 58.0);
}
