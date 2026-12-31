//! Leduc hold'em: 6 карт (3 ранга, 2 масти), 2 игрока, анте 1, два круга.
//! Ставка 2 в первом круге и 4 во втором, не больше двух ставок/рейзов за круг.
//! Перед вторым кругом открывается одна общая карта. Первый игрок ходит первым
//! в обоих кругах. Пара с общей картой бьёт всё, иначе старший ранг, иначе делёж.

use crate::game::{Game, Turn};

/// Коды действий в истории.
const FOLD: u8 = 0;
const CALL: u8 = 1; // чек или колл
const RAISE: u8 = 2; // ставка или рейз
const NO_BOARD: u8 = 6;
const MAX_RAISES: u8 = 2;

#[derive(Clone, Debug)]
pub struct Leduc {
    suits_visible: bool,
    /// Размер ставки в каждом круге.
    bet: [u8; 2],
}

#[derive(Clone, Copy, Debug)]
pub struct State {
    dealt: bool,
    cards: [u8; 2],
    board: u8,
    round: u8,
    raises: u8,
    /// Ходов сделано в текущем круге.
    acted: u8,
    /// Уравнял ли последний ход круг (нужна общая карта или вскрытие).
    closed: bool,
    folded: bool,
    player: u8,
    paid: [u8; 2],
    /// По 2 бита на ход, с ведущей единицей.
    hist: u32,
}

impl Leduc {
    /// Масти различаются в ключе: 936 инфосетов.
    pub fn new() -> Self {
        Leduc {
            suits_visible: true,
            bet: [2, 4],
        }
    }

    /// Масти в ключе опущены: 288 инфосетов. Потерь нет, масть ни на что не влияет.
    pub fn suit_isomorphic() -> Self {
        Leduc {
            suits_visible: false,
            bet: [2, 4],
        }
    }

    /// Не стандартный Leduc: ставка 10 в первом круге. Плохие коллы и рейзы там
    /// не завершают раздачу, поэтому отсечению есть что пропускать.
    pub fn big_first_bet() -> Self {
        Leduc {
            suits_visible: true,
            bet: [10, 4],
        }
    }

    /// Номер действия (0..num_actions) в код: без ставки фолда нет.
    fn code(s: &State, action: usize) -> u8 {
        action as u8 + u8::from(s.paid[0] == s.paid[1])
    }

    fn visible(&self, card: u8) -> u8 {
        if self.suits_visible || card == NO_BOARD {
            card
        } else {
            card / 2 * 2
        }
    }
}

impl Default for Leduc {
    fn default() -> Self {
        Self::new()
    }
}

impl Game for Leduc {
    type State = State;
    /// (своя карта, общая карта или 6, история с ведущей единицей).
    /// Карта c имеет ранг c / 2 и масть c % 2. Игрок следует из истории.
    type Key = (u8, u8, u32);

    fn num_players(&self) -> usize {
        2
    }

    fn root(&self) -> State {
        State {
            dealt: false,
            cards: [0; 2],
            board: NO_BOARD,
            round: 0,
            raises: 0,
            acted: 0,
            closed: false,
            folded: false,
            player: 0,
            paid: [1, 1],
            hist: 1,
        }
    }

    fn turn(&self, s: &State) -> Turn {
        if !s.dealt {
            Turn::Chance
        } else if s.folded || (s.closed && s.round == 1) {
            Turn::Terminal
        } else if s.closed {
            Turn::Chance
        } else {
            Turn::Player(s.player as usize)
        }
    }

    fn num_actions(&self, s: &State) -> usize {
        let facing = s.paid[0] != s.paid[1];
        1 + usize::from(facing) + usize::from(s.raises < MAX_RAISES)
    }

    fn apply(&self, s: &State, action: usize) -> State {
        let code = Self::code(s, action);
        let me = s.player as usize;
        let mut n = *s;
        n.hist = s.hist << 2 | code as u32;
        n.acted += 1;
        n.player = 1 - s.player;
        match code {
            FOLD => n.folded = true,
            CALL => {
                n.paid[me] = s.paid[1 - me];
                n.closed = s.acted > 0; // первый чек круг не закрывает
            }
            _ => {
                debug_assert_eq!(code, RAISE);
                n.paid[me] = s.paid[1 - me] + self.bet[s.round as usize];
                n.raises += 1;
            }
        }
        n
    }

    fn key(&self, s: &State) -> (u8, u8, u32) {
        (
            self.visible(s.cards[s.player as usize]),
            self.visible(s.board),
            s.hist,
        )
    }

    fn num_outcomes(&self, s: &State) -> usize {
        if s.dealt {
            4
        } else {
            30
        }
    }

    fn outcome(&self, s: &State, i: usize) -> (f64, State) {
        let mut n = *s;
        if !s.dealt {
            let a = (i / 5) as u8;
            let b = (i % 5) as u8;
            n.dealt = true;
            n.cards = [a, b + u8::from(b >= a)];
            (1.0 / 30.0, n)
        } else {
            n.board = (0..6).filter(|c| !s.cards.contains(c)).nth(i).unwrap();
            n.round = 1;
            n.raises = 0;
            n.acted = 0;
            n.closed = false;
            n.player = 0;
            (0.25, n)
        }
    }

    fn sample(&self, s: &State, rng: &mut crate::rng::Rng) -> State {
        self.outcome(s, rng.below(self.num_outcomes(s))).1
    }

    fn utility(&self, s: &State, player: usize) -> f64 {
        let winner = if s.folded {
            Some(s.player as usize) // ход перешёл к тому, кто не сбросил
        } else {
            let strength = |p: usize| {
                let rank = s.cards[p] / 2;
                if rank == s.board / 2 {
                    10
                } else {
                    rank
                }
            };
            match strength(0).cmp(&strength(1)) {
                std::cmp::Ordering::Greater => Some(0),
                std::cmp::Ordering::Less => Some(1),
                std::cmp::Ordering::Equal => None,
            }
        };
        match winner {
            None => 0.0,
            Some(w) if w == player => s.paid[1 - player] as f64,
            Some(_) => -(s.paid[player] as f64),
        }
    }

    /// Наибольший взнос: анте и по две ставки в круге (в обычном Leduc 13), в
    /// обе стороны.
    fn payoff_range(&self) -> f64 {
        2.0 * (1.0 + (MAX_RAISES * (self.bet[0] + self.bet[1])) as f64)
    }

    fn is_last_round(&self, s: &State) -> bool {
        s.round == 1
    }

    /// Например "Ks|Jh:crc/r": карта, общая карта, ходы (f, c, r), круги через "/".
    /// Без мастей: "K|J:...".
    fn describe(&self, (card, board, hist): (u8, u8, u32)) -> String {
        let show = |c: u8| {
            let r = ["J", "Q", "K"][c as usize / 2];
            if self.suits_visible {
                format!("{r}{}", ["s", "h"][c as usize % 2])
            } else {
                r.to_string()
            }
        };
        let moves = (31 - hist.leading_zeros()) / 2;
        let mut text = show(card);
        if board != NO_BOARD {
            text += &format!("|{}", show(board));
        }
        text.push(':');
        let mut acted = 0;
        let mut round = 0;
        for i in (0..moves).rev() {
            let code = (hist >> (2 * i) & 3) as u8;
            text.push(['f', 'c', 'r'][code as usize]);
            acted += 1;
            if code == CALL && acted > 1 && round == 0 {
                text.push('/');
                round = 1;
                acted = 0;
            }
        }
        text
    }
}
