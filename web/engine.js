// Правила No-Limit Hold'em для стола Poker Zero. Без DOM: работает в браузере, в Web Worker и в Node.
//
// Нумерация мест та же, что в файлах PHH и в движке crates/engine: места идут в порядке хода
// после флопа, кнопка всегда на последнем месте. При трёх и более игроках место 0 ставит малый
// блайнд, место 1 большой. Один на один кнопка (место 1) ставит малый блайнд, место 0 большой.
//
// Ставки задаются как «рейз до»: полный размер ставки игрока на этой улице.

export const RANKS = '23456789TJQKA';
export const SUITS = 'cdhs';
export const STREETS = ['preflop', 'flop', 'turn', 'river'];
const BOARD_LEN = [0, 3, 4, 5];

// ---------- Карты ----------
// Карта: целое 0..51, номинал * 4 + масть.

export function cardFromText(text) {
  const r = RANKS.indexOf(text[0]);
  const s = SUITS.indexOf(text[1]);
  if (text.length !== 2 || r < 0 || s < 0) throw new Error('Неизвестная карта: ' + text);
  return r * 4 + s;
}

export function cardToText(card) {
  return RANKS[card >> 2] + SUITS[card & 3];
}

export function cardsFromText(text) {
  const out = [];
  for (let i = 0; i < text.length; i += 2) out.push(cardFromText(text.slice(i, i + 2)));
  return out;
}

// ---------- Случайные числа ----------

/** Воспроизводимый генератор sfc32. Возвращает функцию: целое 0..2^32-1. */
export function makeRng(seed, stream = 0) {
  let a = 0x9e3779b9 ^ (seed >>> 0);
  let b = 0x243f6a88 ^ (Math.floor(seed / 4294967296) >>> 0);
  let c = 0xb7e15162 ^ (stream >>> 0);
  let d = 1;
  const next = () => {
    const t = (((a + b) | 0) + d) | 0;
    d = (d + 1) | 0;
    a = b ^ (b >>> 9);
    b = (c + (c << 3)) | 0;
    c = (c << 21) | (c >>> 11);
    c = (c + t) | 0;
    return t >>> 0;
  };
  for (let i = 0; i < 20; i++) next();
  return next;
}

/** Целое от 0 до n-1 без перекоса. */
export function randomBelow(rng, n) {
  const limit = 4294967296 - (4294967296 % n);
  let x;
  do x = rng(); while (x >= limit);
  return x % n;
}

/** Функция как Math.random, но от заданного генератора. */
export function unitRandom(rng) {
  return () => rng() / 4294967296;
}

/** Сдаёт карты на n мест и пять общих карт. */
export function dealCards(rng, n) {
  const deck = Array.from({ length: 52 }, (_, i) => i);
  const need = 2 * n + 5;
  for (let i = 0; i < need; i++) {
    const j = i + randomBelow(rng, 52 - i);
    const t = deck[i];
    deck[i] = deck[j];
    deck[j] = t;
  }
  const holes = [];
  for (let p = 0; p < n; p++) holes.push([deck[2 * p], deck[2 * p + 1]]);
  return { holes, board: deck.slice(2 * n, need) };
}

// ---------- Сила комбинации ----------

export const CATEGORIES = [
  'старшая карта', 'пара', 'две пары', 'сет или тройка', 'стрит',
  'флеш', 'фулл-хаус', 'каре', 'стрит-флеш',
];

const POPCOUNT = new Uint8Array(8192);
for (let i = 1; i < 8192; i++) POPCOUNT[i] = POPCOUNT[i >> 1] + (i & 1);

// Старшая карта стрита + 1 для каждого набора номиналов, 0 если стрита нет.
const STRAIGHT = new Uint8Array(8192);
for (let m = 0; m < 8192; m++) {
  const wheel = (m << 1) | (m >> 12); // туз ещё и ниже двойки
  for (let top = 12; top >= 3; top--) {
    if (((wheel >> (top - 3)) & 31) === 31) {
      STRAIGHT[m] = top + 1;
      break;
    }
  }
}

function topBits(mask, n) {
  let extra = POPCOUNT[mask] - n;
  while (extra-- > 0) mask &= mask - 1;
  return mask;
}

function topBit(mask) {
  return mask === 0 ? 0 : 1 << (31 - Math.clz32(mask));
}

/**
 * Сила лучшей пятёрки из 5-7 карт одним числом: больше значит сильнее, равные числа делят банк.
 * Категория в битах 26-29, ниже номиналы комбинации и кикеры.
 */
export function evaluate(cards) {
  let s0 = 0, s1 = 0, s2 = 0, s3 = 0;
  for (let i = 0; i < cards.length; i++) {
    const c = cards[i];
    const bit = 1 << (c >> 2);
    switch (c & 3) {
      case 0: s0 |= bit; break;
      case 1: s1 |= bit; break;
      case 2: s2 |= bit; break;
      default: s3 |= bit;
    }
  }
  const flush = POPCOUNT[s0] > 4 ? s0 : POPCOUNT[s1] > 4 ? s1
    : POPCOUNT[s2] > 4 ? s2 : POPCOUNT[s3] > 4 ? s3 : 0;
  if (flush && STRAIGHT[flush]) return (8 << 26) | (STRAIGHT[flush] << 13);

  const all = s0 | s1 | s2 | s3;
  const many = (s0 & s1) | (s2 & s3) | ((s0 | s1) & (s2 | s3)); // два и больше
  const four = s0 & s1 & s2 & s3;
  if (four) return (7 << 26) | (four << 13) | topBit(all & ~four);

  const trips = many & (s0 ^ s1 ^ s2 ^ s3);
  if (trips) {
    const t = topBit(trips);
    const pair = topBit(many & ~t);
    if (pair) return (6 << 26) | (t << 13) | pair;
  }
  if (flush) return (5 << 26) | topBits(flush, 5);
  if (STRAIGHT[all]) return (4 << 26) | (STRAIGHT[all] << 13);
  if (trips) return (3 << 26) | (trips << 13) | topBits(all & ~trips, 2);
  if (many) {
    if (POPCOUNT[many] > 1) {
      const two = topBits(many, 2);
      return (2 << 26) | (two << 13) | topBit(all & ~two);
    }
    return (1 << 26) | (many << 13) | topBits(all & ~many, 3);
  }
  return topBits(all, 5);
}

export function categoryOf(rank) {
  return rank >> 26;
}

// ---------- Раздача ----------

export class IllegalAction extends Error {}

/**
 * Одна раздача. Все суммы кратны `unit` (по умолчанию целые фишки).
 *
 * - Рейз увеличивает ставку минимум на последний полный бет или рейз улицы; меньше можно
 *   только олл-ином. Короткий олл-ин минимальную прибавку не меняет.
 * - Уже ходивший игрок может снова повысить, только если с его хода ставка выросла в сумме
 *   хотя бы на полный рейз.
 * - Пас возможен только против ставки. Рейз возможен, только если хотя бы один соперник в раздаче
 *   может поставить больше текущей ставки; иначе рейз ничем не отличался бы от колла.
 * - Никем не уравненная часть ставки возвращается.
 * - Лишние фишки при дележе идут по одной победителям, начиная с первого слева от кнопки.
 */
export class Hand {
  constructor({ stacks, holes, board, blinds = [50, 100], unit = 1 }) {
    const n = stacks.length;
    if (n < 2 || n > 9) throw new Error('За столом должно быть от 2 до 9 игроков');
    if (typeof unit !== 'number' || !(unit > 0) || !Number.isFinite(unit)) throw new Error('Неверная наименьшая фишка');
    const isAmount = (x) => typeof x === 'number' && x >= 0 && Number.isSafeInteger(x / unit);
    // Array.from, а не some: пропуски в массиве тоже должны проверяться.
    if (!Array.from(stacks).every((s) => isAmount(s) && s > 0)) {
      throw new Error('Стек каждого игрока: положительное число целых фишек');
    }
    if (!isAmount(stacks.reduce((a, b) => a + b, 0))) throw new Error('Слишком много фишек в игре');
    if (!isAmount(blinds[0]) || !isAmount(blinds[1]) || blinds[1] === 0 || blinds[0] > blinds[1]) {
      throw new Error('Блайнды: целые фишки, малый от 0 до большого, большой больше 0');
    }
    this.n = n;
    this.unit = unit;
    this.blinds = [blinds[0], blinds[1]];
    this.start = stacks.slice();
    this.stacks = stacks.slice();
    this.holes = holes;
    this.runout = board;
    this.bets = new Array(n).fill(0); // на текущей улице
    this.committed = new Array(n).fill(0); // за всю раздачу
    this.folded = new Array(n).fill(false);
    this.needsAct = new Array(n).fill(true);
    this.acted = new Array(n).fill(false);
    this.betWhenActed = new Array(n).fill(0);
    this.street = 0;
    this.currentBet = blinds[1];
    this.minIncrement = blinds[1];
    this.actor = -1;
    this.over = false;
    this.showdown = false;
    this.returned = null;
    this.pots = null;
    this.ranks = null;
    this.final = null;
    /** Публичный журнал: {street, seat, type, amount, paid, allIn}. amount: ставка игрока после хода. */
    this.log = [];

    const sb = n === 2 ? 1 : 0;
    const bb = n === 2 ? 0 : 1;
    this.#pay(sb, Math.min(blinds[0], this.stacks[sb]));
    this.#pay(bb, Math.min(blinds[1], this.stacks[bb]));
    for (let p = 0; p < n; p++) if (this.stacks[p] === 0) this.needsAct[p] = false;
    this.#advance(bb);
  }

  get button() { return this.n - 1; }
  get smallBlindSeat() { return this.n === 2 ? 1 : 0; }
  get bigBlindSeat() { return this.n === 2 ? 0 : 1; }
  get boardLength() { return this.showdown ? 5 : BOARD_LEN[this.street]; }
  /** Открытые общие карты. */
  get board() { return this.runout.slice(0, this.boardLength); }
  /** Все фишки в середине, вместе со ставками улицы. */
  get pot() { return this.over ? 0 : this.committed.reduce((a, b) => a + b, 0); }

  #pay(p, amount) {
    this.stacks[p] -= amount;
    this.bets[p] += amount;
    this.committed[p] += amount;
  }

  /** Допустимые ходы того, кто сейчас решает; null, если раздача закончена. */
  legal() {
    if (this.over) return null;
    const p = this.actor;
    const toCall = Math.min(this.currentBet - this.bets[p], this.stacks[p]);
    const max = this.bets[p] + this.stacks[p];
    const reopened = !this.acted[p] || this.currentBet - this.betWhenActed[p] >= this.minIncrement;
    // Есть ли соперник, который сможет уравнять хоть часть рейза сверх текущей ставки.
    let answerable = false;
    for (let q = 0; q < this.n; q++) {
      if (q !== p && !this.folded[q] && this.stacks[q] > 0
        && this.bets[q] + this.stacks[q] > this.currentBet) answerable = true;
    }
    const canRaise = reopened && answerable && max > this.currentBet;
    return {
      canFold: toCall > 0,
      canCheck: toCall === 0,
      canCall: toCall > 0,
      callAmount: toCall,
      canRaise,
      minRaiseTo: canRaise ? Math.min(this.currentBet + this.minIncrement, max) : 0,
      maxRaiseTo: canRaise ? max : 0,
    };
  }

  /** Почему ход недопустим, или '' если допустим. */
  whyIllegal(action) {
    const legal = this.legal();
    if (!legal) return 'раздача уже закончена';
    switch (action.type) {
      case 'fold': return legal.canFold ? '' : 'пас без ставки соперника';
      case 'check': return legal.canCheck ? '' : 'чек против ставки';
      case 'call': return legal.canCall ? '' : 'колл без ставки соперника';
      case 'raise': {
        const a = action.amount;
        if (typeof a !== 'number' || !Number.isFinite(a)) return 'рейз без размера';
        if (!legal.canRaise) return 'повышать сейчас нельзя';
        if (!Number.isInteger(a / this.unit)) return 'дробный размер рейза';
        if (a < legal.minRaiseTo) return `рейз до ${a} меньше минимума ${legal.minRaiseTo}`;
        if (a > legal.maxRaiseTo) return `рейз до ${a} больше стека ${legal.maxRaiseTo}`;
        return '';
      }
      default: return 'неизвестный ход';
    }
  }

  apply(action) {
    const why = this.whyIllegal(action);
    if (why) throw new IllegalAction(why);
    const p = this.actor;
    const street = this.street;
    const before = this.stacks[p];
    if (action.type === 'fold') {
      this.folded[p] = true;
    } else if (action.type === 'call') {
      this.#pay(p, Math.min(this.currentBet - this.bets[p], this.stacks[p]));
    } else if (action.type === 'raise') {
      const increase = action.amount - this.currentBet;
      if (increase >= this.minIncrement) this.minIncrement = increase;
      this.currentBet = action.amount;
      this.#pay(p, action.amount - this.bets[p]);
      for (let q = 0; q < this.n; q++) {
        this.needsAct[q] = q !== p && !this.folded[q] && this.stacks[q] > 0;
      }
    }
    this.needsAct[p] = false;
    this.acted[p] = true;
    this.betWhenActed[p] = this.currentBet;
    const entry = {
      street, seat: p, type: action.type, amount: this.bets[p],
      paid: before - this.stacks[p], allIn: action.type !== 'fold' && this.stacks[p] === 0,
    };
    this.log.push(entry);
    this.#advance(p);
    return entry;
  }

  #advance(last) {
    const alive = [];
    for (let p = 0; p < this.n; p++) if (!this.folded[p]) alive.push(p);
    if (alive.length === 1) return this.#finish(false);

    const withChips = alive.filter((p) => this.stacks[p] > 0);
    if (withChips.length === 0) return this.#finish(true);
    if (withChips.length === 1) {
      // Отвечать нужно только на ставку, которая больше собственной.
      const p = withChips[0];
      const owes = this.needsAct[p] && alive.some((q) => this.bets[q] > this.bets[p]);
      if (!owes) return this.#finish(true);
    }
    for (let i = 1; i <= this.n; i++) {
      const p = (last + i) % this.n;
      if (this.needsAct[p]) {
        this.actor = p;
        return;
      }
    }
    if (this.street === 3) return this.#finish(true);
    this.street++;
    this.currentBet = 0;
    this.minIncrement = this.blinds[1];
    for (let p = 0; p < this.n; p++) {
      this.bets[p] = 0;
      this.acted[p] = false;
      this.betWhenActed[p] = 0;
      this.needsAct[p] = !this.folded[p] && this.stacks[p] > 0;
    }
    this.actor = this.needsAct.indexOf(true);
  }

  #finish(showdown) {
    this.over = true;
    this.showdown = showdown;
    this.actor = -1;

    // Возврат неуравненной части самой большой ставки.
    let top = 0;
    for (let p = 1; p < this.n; p++) if (this.committed[p] > this.committed[top]) top = p;
    let second = 0;
    for (let p = 0; p < this.n; p++) if (p !== top) second = Math.max(second, this.committed[p]);
    const excess = this.committed[top] - second;
    if (excess > 0 && !this.folded[top]) {
      this.committed[top] -= excess;
      this.stacks[top] += excess;
      this.bets[top] -= excess;
      this.returned = { seat: top, amount: excess };
    }

    this.pots = this.#buildPots();
    if (showdown) {
      const board = this.runout.slice(0, 5);
      this.ranks = this.holes.map((h, p) => (this.folded[p] ? -1 : evaluate(h.concat(board))));
    }
    const final = this.stacks.slice();
    for (const pot of this.pots) {
      let winners = pot.eligible;
      if (showdown) {
        const best = Math.max(...pot.eligible.map((p) => this.ranks[p]));
        winners = pot.eligible.filter((p) => this.ranks[p] === best);
      }
      const units = Math.round(pot.amount / this.unit);
      const share = Math.floor(units / winners.length);
      const odd = units % winners.length;
      pot.winners = winners;
      pot.shares = winners.map((_, i) => (share + (i < odd ? 1 : 0)) * this.unit);
      winners.forEach((p, i) => { final[p] += pot.shares[i]; });
    }
    this.final = final;
  }

  #buildPots() {
    const levels = [...new Set(this.committed.filter((c, p) => !this.folded[p] && c > 0))]
      .sort((a, b) => a - b);
    const pots = [];
    let prev = 0;
    for (const level of levels) {
      let amount = 0;
      const eligible = [];
      for (let p = 0; p < this.n; p++) {
        amount += Math.min(this.committed[p], level) - Math.min(this.committed[p], prev);
        if (!this.folded[p] && this.committed[p] >= level) eligible.push(p);
      }
      pots.push({ amount, eligible });
      prev = level;
    }
    // Фишки спасовавших сверх вклада всех оставшихся.
    const over = this.committed.reduce((sum, c) => sum + Math.max(0, c - prev), 0);
    if (over > 0) {
      if (pots.length) pots[pots.length - 1].amount += over;
      else pots.push({ amount: over, eligible: this.folded.flatMap((f, p) => (f ? [] : [p])) });
    }
    return pots;
  }

  /** Итог каждого места в фишках; сумма всегда 0. */
  net() {
    return this.final.map((f, p) => f - this.start[p]);
  }
}

// ---------- Что видит бот ----------

/**
 * Свежий простой объект только с публичными данными и двумя картами самого игрока.
 * Чужих карт, будущих общих карт, колоды и номера набора здесь нет и быть не должно.
 */
export function observe(hand, seat) {
  const legal = hand.legal();
  return {
    version: 1,
    seat,
    players: hand.n,
    button: hand.button,
    smallBlind: hand.blinds[0],
    bigBlind: hand.blinds[1],
    street: STREETS[hand.street],
    hole: hand.holes[seat].map(cardToText),
    board: hand.board.map(cardToText),
    startStacks: hand.start.slice(),
    stacks: hand.stacks.slice(),
    bets: hand.bets.slice(),
    folded: hand.folded.slice(),
    pot: hand.pot,
    legal: { ...legal },
    history: hand.log.map((e) => ({
      street: STREETS[e.street], seat: e.seat, type: e.type, amount: e.amount, allIn: e.allIn,
    })),
  };
}

// ---------- Запись раздачи ----------

/** Простой JSON раздачи для журнала. extras[i]: {probs, note, error} к i-му ходу. */
export function recordHand(hand, { names, hero = null, extras = [], source = 'game', id = 0 } = {}) {
  return {
    v: 1, id, source, hero,
    names: names.slice(),
    blinds: hand.blinds.slice(),
    start: hand.start.slice(),
    holes: hand.holes.map((h) => h.map(cardToText).join('')),
    board: hand.runout.map(cardToText).join(''),
    acts: hand.log.map((e, i) => {
      const a = { t: e.type };
      if (e.type === 'raise') a.a = e.amount;
      const x = extras[i];
      if (x && x.probs) a.p = x.probs;
      if (x && x.note) a.n = x.note;
      if (x && x.error) a.e = x.error;
      return a;
    }),
    final: hand.final ? hand.final.slice() : null,
  };
}

/** Восстанавливает раздачу после первых `steps` ходов (по умолчанию после всех). */
export function replayRecord(record, steps = record.acts.length) {
  const hand = new Hand({
    stacks: record.start, blinds: record.blinds,
    holes: record.holes.map(cardsFromText), board: cardsFromText(record.board),
  });
  for (let i = 0; i < steps; i++) hand.apply({ type: record.acts[i].t, amount: record.acts[i].a });
  return hand;
}
