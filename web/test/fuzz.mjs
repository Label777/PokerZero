// Случайные раздачи 2-9 мест с неровными стеками: фишки не появляются и не пропадают,
// правила не нарушаются, запись раздачи восстанавливается без потерь.
import assert from 'node:assert/strict';
import { Hand, recordHand, replayRecord } from '../engine.js';
import { parsePhh, replayPhh, recordToPhh } from '../phh.js';
import { makeRng, dealCards, randomBelow, randomAction } from './helpers.mjs';

const N = Number(process.env.PZ_FUZZ || 200000);
const rng = makeRng(20261229);
let steps = 0, showdowns = 0, side = 0, splits = 0, odd = 0;
const t0 = performance.now();
for (let i = 0; i < N; i++) {
  const n = 2 + (i % 8);
  const even = randomBelow(rng, 4) === 0;
  const stacks = Array.from({ length: n }, () => (even ? 10000 : 1 + randomBelow(rng, [150, 1000, 10000][randomBelow(rng, 3)])));
  const total = stacks.reduce((a, b) => a + b, 0);
  const { holes, board } = dealCards(rng, n);
  if (new Set([...holes.flat(), ...board]).size !== 2 * n + 5) throw new Error('карты повторяются');
  const hand = new Hand({ stacks, holes, board });
  let guard = 0;
  while (!hand.over) {
    assert.ok(++guard < 500, 'раздача не заканчивается');
    const p = hand.actor;
    const legal = hand.legal();
    assert.ok(!hand.folded[p] && hand.stacks[p] > 0);
    assert.ok(legal.canCheck !== legal.canFold);
    if (legal.canRaise) assert.ok(legal.minRaiseTo <= legal.maxRaiseTo && legal.minRaiseTo > hand.currentBet);
    hand.apply(randomAction(rng, legal));
    assert.equal(hand.stacks.reduce((a, b) => a + b, 0) + hand.committed.reduce((a, b) => a + b, 0), total);
    assert.ok(hand.stacks.every((s) => s >= 0));
    steps++;
  }
  assert.equal(hand.final.reduce((a, b) => a + b, 0), total);
  assert.ok(hand.final.every((s) => s >= 0 && Number.isInteger(s)));
  // Никто не выигрывает у соперника больше, чем вложил сам.
  hand.final.forEach((v, p) => {
    const limit = hand.start.reduce((sum, _, q) => sum + Math.min(hand.committed[p], hand.committed[q]), 0);
    if (hand.folded[p]) assert.equal(v, hand.stacks[p]);
    else assert.ok(v - hand.stacks[p] <= limit);
  });
  if (hand.showdown) showdowns++;
  if (hand.pots.length > 1) side++;
  if (hand.pots.some((p) => p.winners.length > 1)) splits++;
  if (hand.pots.some((p) => new Set(p.shares).size > 1)) odd++;
  if (i % 20 === 0) {
    const record = recordHand(hand, { names: stacks.map((_, p) => 'И' + p) });
    assert.deepEqual(replayRecord(JSON.parse(JSON.stringify(record))).final, hand.final);
    assert.deepEqual(replayPhh(parsePhh(recordToPhh(record)), 1).final, hand.final);
  }
}
console.log(`Случайных раздач: ${N}, ходов ${steps}, вскрытий ${showdowns}, с побочными банками ${side}, `
  + `с дележом ${splits}, с лишней фишкой ${odd} (${((performance.now() - t0) / 1000).toFixed(1)} с)`);
