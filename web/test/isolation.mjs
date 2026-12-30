import assert from 'node:assert/strict';
import fs from 'node:fs';
import { Hand, observe, makeRng, dealCards, unitRandom } from '../engine.js';
import { BOTS, askBot, botById } from '../bots.js';
import { IsolatedBot, seatBot, botSeed } from '../isolate.js';
import { runMatch } from '../match.js';
import { TEST_BOTS } from './memory-bot.mjs';
import { nodeWorkers } from './node-worker.mjs';
import { test, randomAction } from './helpers.mjs';

const open = nodeWorkers([new URL('./memory-bot.mjs', import.meta.url).href]);
const HANDS = 400;

/** Сколько решений бот принял, зная настоящие карты соперника. */
function leaks(records) {
  let known = 0, second = 0;
  const channels = new Set();
  for (const r of records) {
    const [h0, h1] = r.holes;
    r.acts.forEach((a) => {
      const [text, list] = a.n.split(';');
      if (list) list.split(',').forEach((c) => channels.add(c));
      if (r.id % 2 === 0) second++; // повторный розыгрыш
      if (text === 'у соперника ' + h0 || text === 'у соперника ' + h1) known++;
    });
  }
  return { known, second, channels: [...channels] };
}

console.log('Отдельные среды ботов');
await test('в общей среде запоминающий бот узнаёт карты соперника (проверка самой проверки)', async () => {
  TEST_BOTS[0].stateless = true; // ложная пометка: бот попадает на быстрый путь
  try {
    const r = await runMatch({ a: 'test-memory', b: 'caller', hands: HANDS, seed: 5, keep: HANDS });
    const own = r.recent.map((x) => ({ ...x, acts: x.acts.filter((a) => a.n.includes(';')) }));
    const { known, second } = leaks(own);
    console.log(`      общая среда: с картами соперника ${known} из ${second} решений повторных розыгрышей`);
    assert.ok(known > 0.9 * second);
  } finally { delete TEST_BOTS[0].stateless; }
});
await test('в отдельных средах он не узнаёт ничего, каналов обмена нет', async () => {
  for (const b of ['caller', 'test-memory']) {
    const r = await runMatch({ a: 'test-memory', b, hands: HANDS, seed: 5, keep: HANDS, open });
    const own = r.recent.map((x) => ({ ...x, acts: x.acts.filter((a) => a.n.includes(';')) }));
    const { known, second, channels } = leaks(own);
    console.log(`      отдельные среды, соперник ${b}: ${known} из ${second}`);
    assert.equal(r.hands, HANDS);
    assert.deepEqual(r.errors, [0, 0]);
    assert.ok(second > HANDS / 2);
    assert.equal(known, 0);
    assert.deepEqual(channels, []);
  }
});
await test('без отдельной среды бот с памятью играть отказывается', async () => {
  await assert.rejects(runMatch({ a: 'caller', b: 'test-memory', hands: 10, seed: 1 }), /нужна отдельная среда/);
});
await test('зависший бот обрывается по времени и продолжает в новой среде', async () => {
  const bot = await seatBot(botById('test-hang'), { seed: 1, stream: 1, seats: 2, open });
  const { holes, board } = dealCards(makeRng(9), 2);
  const hand = new Hand({ stacks: [10000, 10000], holes, board });
  const ask = () => askBot(bot, observe(hand, 1), hand, 300);
  try {
    assert.deepEqual([(await ask()).action.type], ['call']);
    const t0 = performance.now();
    const hung = await ask();
    const ms = performance.now() - t0;
    assert.deepEqual(hung.action, { type: 'fold' });
    assert.match(hung.error, /не ответил за 0.3 с/);
    assert.ok(ms < 600, `ждали ${ms} мс`);
    const next = await ask();
    assert.equal(next.error, '');
    assert.equal(next.note, 'ход 1'); // среда чистая
  } finally { bot.close(); }
});
await test('матч с зависающим ботом доигрывается, сбои посчитаны', async () => {
  const r = await runMatch({ a: 'test-hang', b: 'caller', hands: 4, seed: 1, timeoutMs: 60, open });
  assert.equal(r.hands, 4);
  assert.ok(r.errors[0] > 0 && r.errors[1] === 0);
});
await test('закрытый бот не запускается заново', async () => {
  let opened = 0;
  const bot = new IsolatedBot((...a) => { opened++; return open(...a); }, { id: 'caller', seed: 1, stream: 1, seats: 2 });
  await bot.ready;
  bot.close();
  bot.restart();
  assert.equal(opened, 1);
});

console.log('Боты с пометкой stateless');
test('в коде быстрых ботов нет изменяемых переменных уровня модуля', () => {
  for (const f of ['../engine.js', '../bots.js']) {
    assert.doesNotMatch(fs.readFileSync(new URL(f, import.meta.url), 'utf8'), /^(export\s+)?(let|var)\s/m);
  }
});

/** Наблюдения из случайных раздач, каждая затем повторяется со сменой мест. */
function sampleObs(count) {
  const rng = makeRng(31);
  const out = [];
  while (out.length < count) {
    const n = out.length % 3 === 0 ? 6 : 2;
    const { holes, board } = dealCards(rng, n);
    for (const h of n === 2 ? [holes, [holes[1], holes[0]]] : [holes]) {
      const hand = new Hand({ stacks: new Array(n).fill(10000), holes: h, board });
      while (!hand.over) { out.push(observe(hand, hand.actor)); hand.apply(randomAction(rng, hand.legal())); }
    }
  }
  return out;
}
/** Одинаково ли отвечают бот с долгой историей и только что созданный. */
async function dependsOnHistory(def, all, tail) {
  let rng = null;
  const random = () => rng();
  const old = await def.create({ random, seats: 2, iterations: 40 });
  for (const [i, obs] of all.entries()) {
    rng = unitRandom(makeRng(i, 7));
    const a = await old.act(structuredClone(obs));
    if (i < all.length - tail) continue;
    rng = unitRandom(makeRng(i, 7));
    const b = await (await def.create({ random, seats: 2, iterations: 40 })).act(structuredClone(obs));
    if (JSON.stringify(a) !== JSON.stringify(b)) return true;
  }
  return false;
}
const all = sampleObs(6000);
for (const def of BOTS.filter((b) => b.stateless)) {
  await test(`«${def.name}»: после ${all.length} ходов отвечает так же, как новый`, async () => {
    assert.equal(await dependsOnHistory(def, all, 2000), false);
  });
  await test(`«${def.name}»: в отдельной среде ходы те же, 300 решений`, async () => {
    const spec = { seed: 11, stream: 3, seats: 2, options: { iterations: 40 } };
    const far = await seatBot(def, { ...spec, open, always: true });
    try {
      assert.ok(far instanceof IsolatedBot);
      const near = await def.create({ iterations: 40, seats: 2, random: unitRandom(makeRng(botSeed(11, 3), 3)) });
      const plain = ({ type, amount, probs, note }) => JSON.stringify([type, amount, probs, note]);
      for (const obs of all.slice(0, 300)) assert.equal(plain(await far.act(obs)), plain(await near.act(obs)));
    } finally { far.close(); }
  });
}
await test('та же проверка ловит бота с памятью', async () => {
  assert.equal(await dependsOnHistory(TEST_BOTS[0], all.slice(0, 1500), 500), true);
});
