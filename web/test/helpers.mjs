import { cardsFromText, makeRng, dealCards, randomBelow } from '../engine.js';

let passed = 0;
export function test(name, fn) {
  const done = () => { passed++; console.log('  ок  ' + name); };
  const fail = (e) => { console.error('ОШИБКА  ' + name + '\n' + (e.stack || e)); process.exitCode = 1; };
  try {
    const r = fn();
    if (r && r.then) return r.then(done, fail);
    done();
  } catch (e) { fail(e); }
}
export const count = () => passed;

export function deal(...hands) {
  return hands.map(cardsFromText);
}

export { makeRng, dealCards, randomBelow };

/** Случайный допустимый ход; рейзы чаще минимальные, полные или олл-ин, чтобы ловить крайние случаи. */
export function randomAction(rng, legal) {
  const kinds = legal.canCheck ? ['check', 'check'] : ['fold', 'call', 'call', 'call'];
  if (legal.canRaise) kinds.push('raise', 'raise');
  const type = kinds[randomBelow(rng, kinds.length)];
  if (type !== 'raise') return { type };
  const { minRaiseTo: lo, maxRaiseTo: hi } = legal;
  const how = randomBelow(rng, 4);
  const amount = how === 0 ? lo : how === 1 ? hi
    : lo + randomBelow(rng, Math.min(hi - lo, how === 2 ? 300 : hi) + 1);
  return { type, amount: Math.min(amount, hi) };
}
