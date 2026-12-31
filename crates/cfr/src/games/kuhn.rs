//! Покер Куна на N игроков: колода N+1 карта, анте 1, одна ставка размера 1.
//!
//! Действия: 0 = чек или фолд, 1 = ставка или колл. После ставки каждый из
//! остальных по очереди отвечает один раз.

use crate::game::{Game, Turn};

pub const MAX_PLAYERS: usize = 3;

#[derive(Clone, Debug)]
pub struct Kuhn {
    n: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct State {
    dealt: bool,
    cards: [u8; MAX_PLAYERS],
    /// Бит i = действие номер i.
    hist: u8,
    len: u8,
}

impl Kuhn {
    pub fn new(players: usize) -> Self {
        assert!((2..=MAX_PLAYERS).contains(&players));
        Kuhn { n: players }
    }

    /// Кто первым поставил (номер хода совпадает с номером игрока).
    fn bettor(s: &State) -> Option<usize> {
        (s.hist != 0).then(|| s.hist.trailing_zeros() as usize)
    }
}

impl Game for Kuhn {
    type State = State;
    /// (карта, история с ведущей единицей). Игрок следует из длины истории.
    type Key = (u8, u16);

    fn num_players(&self) -> usize {
        self.n
    }

    fn root(&self) -> State {
        State {
            dealt: false,
            cards: [0; MAX_PLAYERS],
            hist: 0,
            len: 0,
        }
    }

    fn turn(&self, s: &State) -> Turn {
        if !s.dealt {
            return Turn::Chance;
        }
        let end = match Self::bettor(s) {
            None => self.n,
            Some(b) => b + self.n, // ставка и n-1 ответ
        };
        if s.len as usize == end {
            Turn::Terminal
        } else {
            Turn::Player(s.len as usize % self.n)
        }
    }

    fn num_actions(&self, _: &State) -> usize {
        2
    }

    fn apply(&self, s: &State, action: usize) -> State {
        State {
            hist: s.hist | (action as u8) << s.len,
            len: s.len + 1,
            ..*s
        }
    }

    fn key(&self, s: &State) -> (u8, u16) {
        let me = s.len as usize % self.n;
        (s.cards[me], 1 << s.len | s.hist as u16)
    }

    /// Число упорядоченных раздач: (n+1)! / 1!.
    fn num_outcomes(&self, _: &State) -> usize {
        (2..=self.n + 1).product()
    }

    fn outcome(&self, s: &State, i: usize) -> (f64, State) {
        let total = self.num_outcomes(s);
        let mut deck: Vec<u8> = (0..=self.n as u8).collect();
        let mut code = i;
        let mut next = State { dealt: true, ..*s };
        for card in next.cards.iter_mut().take(self.n) {
            let k = code % deck.len();
            code /= deck.len();
            *card = deck.remove(k);
        }
        (1.0 / total as f64, next)
    }

    fn sample(&self, s: &State, rng: &mut crate::rng::Rng) -> State {
        self.outcome(s, rng.below(self.num_outcomes(s))).1
    }

    fn utility(&self, s: &State, player: usize) -> f64 {
        let bettor = Self::bettor(s);
        // Участвует ли p в банке ставки: сам поставил или заколлировал.
        let paid = |p: usize| match bettor {
            None => false,
            Some(b) if p == b => true,
            Some(b) => {
                let turn = if p > b { p } else { p + self.n };
                s.hist >> turn & 1 == 1
            }
        };
        let live = |p: usize| bettor.is_none() || paid(p);
        let cost = |p: usize| if paid(p) { 2.0 } else { 1.0 };
        let winner = (0..self.n)
            .filter(|&p| live(p))
            .max_by_key(|&p| s.cards[p])
            .unwrap();
        if player == winner {
            (0..self.n).filter(|&p| p != player).map(cost).sum()
        } else {
            -cost(player)
        }
    }

    /// Проигрыш до 2, выигрыш до 2 с каждого соперника.
    fn payoff_range(&self) -> f64 {
        2.0 * self.n as f64
    }

    /// Круг один, он же последний: по правилу Pluribus отсечения в Куне нет.
    fn is_last_round(&self, _: &State) -> bool {
        true
    }

    /// Например "K:pb": карта и ходы (p = пас/чек, b = ставка/колл).
    fn describe(&self, (card, code): (u8, u16)) -> String {
        let names = ["J", "Q", "K", "A"];
        let len = 15 - code.leading_zeros();
        let h: String = (0..len)
            .map(|i| if code >> i & 1 == 1 { 'b' } else { 'p' })
            .collect();
        format!("{}:{}", names[card as usize], h)
    }
}
