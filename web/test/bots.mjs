import assert from 'node:assert/strict';
import { Hand, observe, makeRng, dealCards, cardToText, unitRandom, evaluate } from '../engine.js';
import { BOTS, askBot, parseRange, handClass, estimateEquity } from '../bots.js';
import { runMatch, RunningStats, tQuantile975, verdict } from '../match.js';
import { test, randomAction } from './helpers.mjs';

/** Все значения, до которых можно дойти от объекта, включая скрытые свойства и прототипы. */
function reachable(root) {
  const seen = new Set();
  const values = [];
  const queue = [root];
  while (queue.length) {
    const v = queue.pop();
    if (v === null || (typeof v !== 'object' && typeof v !== 'function')) { values.push(v); continue; }
    if (seen.has(v)) continue;
    seen.add(v);
    if (typeof v === 'function') throw new Error('во входных данных бота есть функция');
    const proto = Object.getPrototypeOf(v);
    assert.ok(proto === Object.prototype || proto === Array.prototype, 'не простой объект');
    for (const k of Reflect.ownKeys(v)) {
      const d = Object.getOwnPropertyDescriptor(v, k);
      assert.ok('value' in d, 'во входных данных бота есть геттер ' + String(k));
      if (!(Array.isArray(v) && k === 'length')) { values.push(k); queue.push(d.value); }
    }
  }
  return values;
}

console.log('Что видит бот');
test('чужие карты, колода и номер набора недоступны, 20 000 раздач', () => {
  const rng = makeRng(77);
  let checks = 0;
  for (let i = 0; i < 20000; i++) {
    const n = 2 + (i % 8);
    const { holes, board } = dealCards(rng, n);
    const hand = new Hand({ stacks: new Array(n).fill(10000), holes, board });
    while (!hand.over) {
      const p = hand.actor;
      const obs = observe(hand, p);
      const allowed = new Set([...holes[p], ...board.slice(0, hand.boardLength)].map(cardToText));
      const hidden = [...holes.flat(), ...board].map(cardToText).filter((c) => !allowed.has(c));
      const values = reachable(obs);
      const text = JSON.stringify(obs);
      for (const c of hidden) assert.ok(!values.includes(c) && !text.includes(`"${c}"`), 'видна карта ' + c);
      checks++;
      hand.apply(randomAction(rng, hand.legal()));
    }
  }
  assert.ok(checks > 50000);
});
test('состав полей фиксирован: новое поле нельзя добавить незаметно', () => {
  const { holes, board } = dealCards(makeRng(1), 6);
  const obs = observe(new Hand({ stacks: new Array(6).fill(10000), holes, board }), 2);
  assert.deepEqual(Object.keys(obs).sort(), ['bets', 'bigBlind', 'board', 'button', 'folded', 'history', 'hole',
    'legal', 'players', 'pot', 'seat', 'smallBlind', 'stacks', 'startStacks', 'street', 'version'].sort());
  assert.deepEqual(Object.keys(obs.legal).sort(),
    ['callAmount', 'canCall', 'canCheck', 'canFold', 'canRaise', 'maxRaiseTo', 'minRaiseTo'].sort());
});
test('другие чужие карты и колода: входные данные побайтно те же', () => {
  const rng = makeRng(3);
  const a = dealCards(rng, 6);
  const free = Array.from({ length: 52 }, (_, i) => i).filter((k) => !a.holes[2].includes(k));
  const b = { holes: a.holes.map((h, p) => (p === 2 ? h : [free.pop(), free.pop()])), board: free.slice(0, 5) };
  const mk = (d) => observe(new Hand({ stacks: new Array(6).fill(10000), ...d }), 2);
  assert.equal(JSON.stringify(mk(a)), JSON.stringify(mk(b)));
});
test('бот не может испортить раздачу, меняя свои входные данные', () => {
  const { holes, board } = dealCards(makeRng(4), 2);
  const hand = new Hand({ stacks: [10000, 10000], holes, board });
  const before = JSON.stringify(hand);
  const obs = observe(hand, 1);
  obs.stacks[0] = 0; obs.legal.maxRaiseTo = 1e9; obs.board.push('As'); obs.history.push(1); obs.bets.fill(7); obs.folded.fill(true); obs.startStacks.fill(1);
  assert.equal(JSON.stringify(hand), before);
});

console.log('Замена плохих ответов');
const fresh = () => {
  const { holes, board } = dealCards(makeRng(9), 2);
  return new Hand({ stacks: [10000, 10000], holes, board });
};
for (const [name, act, re] of [
  ['слишком маленький рейз', () => ({ type: 'raise', amount: 120 }), /меньше минимума/],
  ['рейз больше стека', () => ({ type: 'raise', amount: 99999 }), /больше стека/],
  ['рейз без размера', () => ({ type: 'raise' }), /без размера/],
  ['чек против ставки', () => ({ type: 'check' }), /чек против ставки/],
  ['неизвестный ход', () => ({ type: 'dance' }), /неизвестный ход/],
  ['пустой ответ', () => undefined, /не прислал ход/],
  ['ошибка внутри бота', () => { throw new Error('сломался'); }, /сломался/],
  ['отклонённый промис', () => Promise.reject(new Error('упал')), /упал/],
  ['ответ не приходит', () => new Promise(() => {}), /не ответил за 0.05 с/],
  ['слишком долгий расчёт', () => { const t = performance.now(); while (performance.now() - t < 80); return { type: 'call' }; }, /не ответил за/],
]) {
  await test(name, async () => {
    const hand = fresh();
    const r = await askBot({ act: async (o) => act(o) }, observe(hand, 1), hand, 50);
    assert.deepEqual(r.action, { type: 'fold' });
    assert.match(r.error, re);
    assert.match(r.error, /засчитан пас/);
  });
}
await test('если можно, вместо паса засчитывается чек', async () => {
  const hand = fresh();
  hand.apply({ type: 'call' });
  const r = await askBot({ act: () => { throw new Error('сломался'); } }, observe(hand, 0), hand, 50);
  assert.deepEqual(r.action, { type: 'check' });
  assert.match(r.error, /засчитан чек/);
});

console.log('Спарринг-боты');
test('диапазоны раскрываются верно', () => {
  assert.deepEqual([...parseRange('QQ+, ATs+, KJo')].sort(), ['QQ', 'KK', 'AA', 'ATs', 'AJs', 'AQs', 'AKs', 'KJo'].sort());
  assert.equal(handClass(12 * 4, 11 * 4 + 1), 'AKo');
  assert.equal(handClass(3, 7), '32s');
});
test('оценка шансов близка к точному перебору', () => {
  // AsAh против случайной руки на известном столе: точный перебор всех рук соперника и ривера.
  const hole = [51, 50], board = [0, 21, 34, 43];
  const used = new Set([...hole, ...board]);
  const free = Array.from({ length: 52 }, (_, i) => i).filter((c) => !used.has(c));
  let win = 0, all = 0;
  for (const river of free) for (const a of free) for (const b of free) {
    if (a >= b || a === river || b === river) continue;
    const m = evaluate([...hole, ...board, river]), o = evaluate([a, b, ...board, river]);
    win += m > o ? 1 : m === o ? 0.5 : 0;
    all++;
  }
  const mc = estimateEquity(hole, board, [1], 200000, unitRandom(makeRng(2)));
  assert.ok(Math.abs(mc - win / all) < 0.005, `${mc} против ${win / all}`);
});
for (const n of [2, 6]) {
  await test(`все боты ходят только по правилам, ${n} мест, 3 000 раздач`, async () => {
    const rng = makeRng(100 + n);
    const defs = BOTS.filter((b) => b.available);
    const bots = await Promise.all(defs.map((d, i) => d.create({ random: unitRandom(makeRng(i, 5)), seats: n, iterations: 40 })));
    for (let i = 0; i < 3000; i++) {
      const { holes, board } = dealCards(rng, n);
      const stacks = Array.from({ length: n }, () => (i % 2 ? 10000 : 100 + Number(rng() % 9000)));
      const hand = new Hand({ stacks, holes, board });
      while (!hand.over) {
        const p = hand.actor;
        const r = await askBot(bots[(p + i) % bots.length], observe(hand, p), hand, 5000);
        assert.equal(r.error, '');
        const sum = r.probs.reduce((s, [, v]) => s + v, 0);
        assert.ok(Math.abs(sum - 1) < 0.01, 'вероятности не складываются в 1');
        hand.apply(r.action);
      }
    }
  });
}
test('Poker Zero в списке есть, но выбрать его нельзя', () => {
  const z = BOTS.find((b) => b.id === 'zero');
  assert.equal(z.available, false);
  assert.match(z.about, /после этапа 4/);
});

console.log('Матч');
await test('одинаковые детерминированные боты дают ровно 0 на каждом раскладе', async () => {
  const r = await runMatch({ a: 'caller', b: 'caller', hands: 2000, seed: 1 });
  assert.equal(r.hands, 2000);
  assert.equal(r.bb100, 0);
  assert.equal(r.half, 0);
  assert.equal(r.verdict, 'unproven');
});
await test('тот же номер набора даёт тот же результат, другой номер другой', async () => {
  const run = (seed) => runMatch({ a: 'math', b: 'caller', hands: 400, seed, keep: 0 });
  const [p, q, s] = [await run(5), await run(5), await run(6)];
  assert.equal(p.bb100, q.bb100);
  assert.notEqual(p.bb100, s.bb100);
});
await test('перестановка A и B меняет знак', async () => {
  const p = await runMatch({ a: 'caller', b: 'tight', hands: 20000, seed: 3, keep: 0 });
  const q = await runMatch({ a: 'tight', b: 'caller', hands: 20000, seed: 3, keep: 0 });
  assert.equal(p.verdict, 'b');
  assert.equal(q.verdict, 'a');
});
await test('карты двух розыгрышей одного расклада совпадают, места меняются', async () => {
  const r = await runMatch({ a: 'tight', b: 'caller', hands: 20, seed: 3, keep: 20 });
  for (let i = 0; i < 20; i += 2) {
    assert.deepEqual(r.recent[i].holes, r.recent[i + 1].holes);
    assert.equal(r.recent[i].board, r.recent[i + 1].board);
    assert.deepEqual(r.recent[i].names, [...r.recent[i + 1].names].reverse());
  }
});
await test('кнопка «Стоп» останавливает матч', async () => {
  let n = 0;
  const r = await runMatch({ a: 'tight', b: 'caller', hands: 200000, seed: 3, everyMs: 20, onProgress: () => { n++; }, shouldStop: () => n >= 3 });
  assert.ok(r.stopped && r.pairs < 100000);
});
test('интервал: 95% покрытие на раскладах с известным средним, 4 000 выборок', () => {
  const rnd = unitRandom(makeRng(8));
  let hit = 0;
  for (let i = 0; i < 4000; i++) {
    const s = new RunningStats();
    for (let k = 0; k < 100; k++) s.add(Math.sqrt(-2 * Math.log(1 - rnd())) * Math.cos(2 * Math.PI * rnd()) * 300 + 20);
    if (Math.abs(s.mean - 20) <= s.halfWidth()) hit++;
  }
  assert.ok(hit / 4000 > 0.94 && hit / 4000 < 0.96, String(hit / 4000));
});
test('квантиль Стьюдента и словесный вывод', () => {
  // Табличные значения.
  for (const [df, t] of [[1, 12.7062], [2, 4.30265], [3, 3.18245], [4, 2.77645], [5, 2.57058], [10, 2.22814], [30, 2.04227], [60, 2.0003], [61, 1.99962], [100, 1.98397], [1000, 1.96234]]) {
    assert.ok(Math.abs(tQuantile975(df) - t) < 0.0001, `${df}: ${tQuantile975(df)}`);
  }
  assert.equal(verdict(50, 20, 99), 'few');
  assert.equal(verdict(50, 20, 100), 'a');
  assert.equal(verdict(-50, 20, 100), 'b');
  assert.equal(verdict(10, 20, 100), 'unproven');
});
