import assert from 'node:assert/strict';
import { Hand, IllegalAction, evaluate, categoryOf, cardsFromText } from '../engine.js';
import { test, deal, makeRng, dealCards } from './helpers.mjs';

const BOARD = cardsFromText('2c7d9hJsQc');
const hand = (stacks, holes, board = BOARD, more = {}) => new Hand({ stacks, holes, board, ...more });
const many = (n) => dealCards(makeRng(5), n).holes;
const f = { type: 'fold' }, x = { type: 'check' }, c = { type: 'call' };
const r = (amount) => ({ type: 'raise', amount });
const play = (h, ...acts) => { acts.forEach((a) => h.apply(a)); return h; };

console.log('Комбинации');
test('частоты всех 2 598 960 пятёрок', () => {
  const counts = new Array(9).fill(0);
  const h = [0, 0, 0, 0, 0];
  for (h[0] = 0; h[0] < 48; h[0]++) for (h[1] = h[0] + 1; h[1] < 49; h[1]++) for (h[2] = h[1] + 1; h[2] < 50; h[2]++)
    for (h[3] = h[2] + 1; h[3] < 51; h[3]++) for (h[4] = h[3] + 1; h[4] < 52; h[4]++) counts[categoryOf(evaluate(h))]++;
  assert.deepEqual(counts, [1302540, 1098240, 123552, 54912, 10200, 5108, 3744, 624, 40]);
});
test('семь карт: совпадает с лучшей из 21 пятёрки по независимой оценке, 40 000 пар рук', () => {
  // Независимая оценка: сортировка по количеству и номиналу, сравнение списков.
  const naive5 = (cards) => {
    const ranks = cards.map((k) => k >> 2);
    const cnt = {};
    ranks.forEach((k) => { cnt[k] = (cnt[k] || 0) + 1; });
    const groups = Object.entries(cnt).map(([k, n]) => [n, Number(k)]).sort((a, b) => b[0] - a[0] || b[1] - a[1]);
    const shape = groups.map((g) => g[0]).join('');
    const flush = new Set(cards.map((k) => k & 3)).size === 1;
    const sorted = [...ranks].sort((a, b) => b - a);
    let high = -1;
    if (groups.length === 5) {
      if (sorted[0] - sorted[4] === 4) high = sorted[0];
      else if (sorted.join() === '12,3,2,1,0') high = 3;
    }
    const cat = high >= 0 && flush ? 8 : shape === '41' ? 7 : shape === '32' ? 6 : flush ? 5 : high >= 0 ? 4
      : shape === '311' ? 3 : shape === '221' ? 2 : shape === '2111' ? 1 : 0;
    return [cat, ...(high >= 0 ? [high] : groups.map((g) => g[1]))];
  };
  const cmp = (a, b) => { for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return Math.sign(a[i] - b[i]); return 0; };
  const naive7 = (cards) => {
    let best = null;
    for (let i = 0; i < 7; i++) for (let j = i + 1; j < 7; j++) {
      const v = naive5(cards.filter((_, k) => k !== i && k !== j));
      if (!best || cmp(v, best) > 0) best = v;
    }
    return best;
  };
  const rng = makeRng(11);
  for (let i = 0; i < 40000; i++) {
    const { holes, board } = dealCards(rng, 2);
    const [a, b] = holes.map((h) => h.concat(board));
    const [na, nb] = [naive7(a), naive7(b)];
    assert.equal(categoryOf(evaluate(a)), na[0]);
    assert.equal(Math.sign(evaluate(a) - evaluate(b)), cmp(na, nb));
  }
});

console.log('Правила');
test('один на один: кнопка ставит малый блайнд, ходит первой до флопа и последней после', () => {
  const h = hand([10000, 10000], many(2));
  assert.deepEqual(h.bets, [100, 50]);
  assert.equal(h.actor, 1);
  play(h, c);
  assert.equal(h.actor, 0); // большой блайнд может ответить
  play(h, x);
  assert.equal(h.street, 1);
  assert.equal(h.actor, 0);
});
test('шесть мест: первым ходит место после большого блайнда, большой блайнд ходит последним', () => {
  const h = hand(new Array(6).fill(10000), many(6));
  assert.equal(h.actor, 2);
  play(h, c, f, f, f, c);
  assert.equal(h.actor, 1);
  assert.equal(h.legal().canRaise, true);
  play(h, x);
  assert.equal(h.street, 1);
  assert.equal(h.actor, 0);
});
test('минимальный рейз равен последней прибавке', () => {
  const h = hand([10000, 10000, 10000], many(3));
  assert.equal(h.legal().minRaiseTo, 200);
  play(h, r(350));
  assert.equal(h.legal().minRaiseTo, 600);
  assert.throws(() => h.apply(r(599)), IllegalAction);
  play(h, r(600));
  assert.equal(h.legal().minRaiseTo, 850);
});
test('короткий олл-ин не открывает торговлю заново', () => {
  // Кнопка ставит 1000, малый блайнд олл-ин 1300 (мало для полного рейза), большой блайнд уравнивает.
  const h = hand([1300, 10000, 10000], many(3));
  play(h, r(1000), r(1300), c);
  assert.equal(h.actor, 2);
  const legal = h.legal();
  assert.equal(legal.callAmount, 300);
  assert.equal(legal.canRaise, false);
  assert.throws(() => h.apply(r(5000)), IllegalAction);
});
test('после короткого олл-ина ещё не ходивший игрок повышать может, прибавка прежняя', () => {
  const h = hand([1300, 10000, 10000], many(3));
  play(h, r(1000), r(1300));
  assert.equal(h.legal().canRaise, true);
  assert.equal(h.legal().minRaiseTo, 2200); // 1300 + 900
});
test('несколько коротких олл-инов вместе дают полный рейз и открывают торговлю', () => {
  const h = hand([1500, 2000, 10000, 10000, 10000], many(5));
  play(h, r(1000), c, f); // место 2 ставит 1000 (прибавка 900), место 3 уравнивает, кнопка пасует
  play(h, r(1500), r(2000)); // +500 и +500
  assert.equal(h.actor, 2);
  assert.equal(h.legal().canRaise, true);
});
test('полный рейз открывает торговлю заново', () => {
  const h = hand([10000, 10000, 10000], many(3));
  play(h, r(300), r(900), f);
  assert.equal(h.actor, 2);
  assert.equal(h.legal().canRaise, true);
  assert.equal(h.legal().minRaiseTo, 1500);
});
test('против олл-ина единственного соперника повышать нельзя', () => {
  const h = hand([3000, 10000], many(2));
  play(h, c, r(3000));
  assert.equal(h.legal().canRaise, false);
  assert.equal(h.legal().callAmount, 2900);
});
test('рейз запрещён, если никто не может поставить больше текущей ставки', () => {
  // Большой блайнд короткий: после полного колла ему нечем ответить на рейз.
  const h = hand([5000, 80, 5000], many(3)); // ставка 100, у места 1 в олл-ине 80
  play(h, f); // кнопка спасовала
  assert.equal(h.actor, 0);
  assert.deepEqual([h.legal().callAmount, h.legal().canRaise], [50, false]);
  // Соперник с фишками, но его ставка вместе со стеком меньше текущей: малый блайнд 50 + 30 против 100.
  const g = hand([80, 100, 5000], many(3));
  assert.deepEqual([g.actor, g.stacks[0] > 0, g.legal().canRaise], [2, true, false]);
  assert.throws(() => g.apply(r(5000)), /повышать сейчас нельзя/);
  // Ровно текущая ставка: 50 + 50 против 100. Уравнять он может, ответить на рейз нечем.
  const e = hand([100, 100, 5000], many(3));
  assert.deepEqual([e.bets[0] + e.stacks[0], e.currentBet, e.stacks[0] > 0], [100, 100, true]);
  assert.deepEqual([e.actor, e.legal().callAmount, e.legal().canRaise], [2, 100, false]);
  assert.throws(() => e.apply(r(5000)), /повышать сейчас нельзя/);
  // На одну фишку больше текущей ставки уже достаточно, верхняя граница остаётся полным стеком.
  const k = hand([101, 100, 5000], many(3));
  assert.deepEqual([k.legal().canRaise, k.legal().minRaiseTo, k.legal().maxRaiseTo], [true, 200, 5000]);
});
test('неверные стеки и блайнды не принимаются', () => {
  const holes = many(2);
  const mk = (stacks, blinds, unit) => () => new Hand({ stacks, holes, board: BOARD, blinds, unit });
  const ok = [1000, 1000];
  for (const s of [[1000, 0], [1000, -5], [1000, 10.5], ['1000', 1000], [1000, NaN], [1000, Infinity], [1000, null], [1000, undefined], [1000, 1000n], [, 1000], [2 ** 53, 5], [2 ** 53 - 1, 5]]) {
    assert.throws(mk(s), Error, String(s));
  }
  for (const b of [[-50, 100], [50, -100], [0, 0], [150, 100], [50.5, 100], ['50', 100], [50, '100'], [NaN, 100], [50, Infinity], [50], []]) {
    assert.throws(mk(ok, b), Error, String(b));
  }
  for (const u of [0, -1, NaN, '1']) assert.throws(mk(ok, [50, 100], u), Error, String(u));
  mk(ok, [0, 100])();
  mk([1000.5, 1000], [50, 100], 0.5)();
});
test('неуравненная часть ставки возвращается', () => {
  const h = hand([1000, 10000], deal('AsAh', 'KsKh'), BOARD);
  play(h, r(10000), c);
  assert.deepEqual(h.returned, { seat: 1, amount: 9000 });
  assert.deepEqual(h.final, [2000, 9000]);
});
test('неуравненный рейз после паса тоже возвращается', () => {
  const h = hand([10000, 10000], many(2));
  play(h, r(700), f);
  assert.deepEqual(h.returned, { seat: 1, amount: 600 });
  assert.deepEqual(h.final, [9900, 10100]);
});
test('побочные банки: короткий стек выигрывает только основной', () => {
  const h = hand([1000, 3000, 6000], deal('AsAh', 'KsKh', '8s8h'), BOARD);
  play(h, r(6000), c, c);
  assert.deepEqual(h.pots.map((p) => [p.amount, p.eligible]), [[3000, [0, 1, 2]], [4000, [1, 2]]]);
  assert.deepEqual(h.final, [3000, 4000, 3000]);
});
test('фишки спасовавшего остаются в банке, но выиграть он не может', () => {
  const h = hand([5000, 5000, 1000, 5000], deal('AsAh', 'KsKh', '8s8h', '3s3h'), BOARD);
  play(h, r(1000), c, c, c, r(500), f, c); // место 2 в олл-ине, на флопе 0 ставит, 1 пасует
  assert.deepEqual(h.folded, [false, true, false, false]);
  play(h, x, x, x, x);
  assert.deepEqual(h.pots.map((p) => [p.amount, p.eligible]), [[4000, [0, 2, 3]], [1000, [0, 3]]]);
  assert.deepEqual(h.final, [8500, 4000, 0, 3500]);
});
test('лишняя фишка уходит первому победителю слева от кнопки', () => {
  const h = hand([1000, 1000, 1000], deal('AsKh', '2s3h', 'AdKc'), cardsFromText('4c7d9hJsQc'), { blinds: [50, 75] });
  play(h, c, c, x, x, x, x); // банк 225
  play(h, x, x, x, x, x, x);
  assert.deepEqual(h.final, [925 + 113, 925, 925 + 112]);
});
test('короткий большой блайнд: цена колла всё равно полный блайнд', () => {
  const h = hand([5000, 40, 5000], many(3));
  assert.deepEqual(h.bets, [50, 40, 0]);
  assert.equal(h.legal().callAmount, 100);
  assert.equal(h.legal().minRaiseTo, 200);
});
test('если блайнды загнали всех в олл-ин, раздача сразу вскрывается', () => {
  const h = hand([100, 50], deal('AsAh', 'KsKh'), BOARD);
  assert.equal(h.over, true);
  assert.equal(h.showdown, true);
  assert.deepEqual(h.final, [150, 0]);
});
test('недопустимые ходы отклоняются и ничего не меняют', () => {
  const h = hand([10000, 10000], many(2));
  const before = JSON.stringify(h);
  for (const a of [x, r(150), r(10001), r(250.5), r(NaN), r('300'), { type: 'raise' }, { type: 'allin' }, {}]) {
    assert.throws(() => h.apply(a), IllegalAction);
  }
  assert.equal(JSON.stringify(h), before);
  play(h, c);
  assert.throws(() => h.apply(f), IllegalAction);
  assert.throws(() => h.apply(c), IllegalAction);
});
