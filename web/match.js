// Матч двух ботов один на один. Каждый расклад играется дважды: второй раз боты меняются местами,
// поэтому везение с картами почти сокращается, а интервал считается по парам.
import { Hand, observe, recordHand, makeRng, unitRandom, dealCards } from './engine.js';
import { askBot, botById } from './bots.js';

/** Накопитель среднего и разброса (Уэлфорд). */
export class RunningStats {
  constructor() { this.n = 0; this.mean = 0; this.m2 = 0; }
  add(x) {
    this.n++;
    const d = x - this.mean;
    this.mean += d / this.n;
    this.m2 += d * (x - this.mean);
  }
  /** Половина ширины 95% интервала среднего; Infinity, пока данных меньше двух. */
  halfWidth() {
    if (this.n < 2) return Infinity;
    return tQuantile975(this.n - 1) * Math.sqrt(this.m2 / (this.n - 1) / this.n);
  }
}

/** Квантиль 0,975 распределения Стьюдента (разложение Корниша-Фишера). */
export function tQuantile975(df) {
  if (df === 1) return 12.706;
  if (df === 2) return 4.303;
  const z = 1.959964;
  const z3 = z ** 3, z5 = z ** 5, z7 = z ** 7;
  return z + (z3 + z) / (4 * df) + (5 * z5 + 16 * z3 + 3 * z) / (96 * df * df)
    + (3 * z7 + 19 * z5 + 17 * z3 - 15 * z) / (384 * df ** 3);
}

export const MIN_PAIRS = 100;

/** Вывод по матчу: 'a', 'b', 'unproven' или 'few'. */
export function verdict(bb100, half, pairs) {
  if (pairs < MIN_PAIRS) return 'few';
  if (bb100 - half > 0) return 'a';
  if (bb100 + half < 0) return 'b';
  return 'unproven';
}

/** Один розыгрыш. bots[p] сидит на месте p. */
export async function playHand({ bots, holes, board, stacks, blinds = [50, 100], timeoutMs }) {
  const hand = new Hand({ stacks, holes, board, blinds });
  const extras = [];
  while (!hand.over) {
    const p = hand.actor;
    const answer = await askBot(bots[p], observe(hand, p), hand, timeoutMs);
    hand.apply(answer.action);
    extras.push(answer);
  }
  return { hand, extras };
}

/**
 * Играет hands раздач (чётное число: по две на расклад).
 * onProgress получает снимок результата и последние записанные раздачи.
 */
export async function runMatch({
  a, b, hands, seed, stack = 10000, timeoutMs = 5000, keep = 20,
  onProgress = () => {}, shouldStop = () => false, everyMs = 200,
}) {
  const pairs = Math.max(1, Math.floor(hands / 2));
  const defs = [botById(a), botById(b)];
  // Для первого и второго розыгрыша отдельные экземпляры: бот не может узнать знакомый расклад.
  const make = (k, leg) => defs[k].create({
    random: unitRandom(makeRng(seed, 1000 + leg * 2 + k)), seats: 2,
  });
  const first = [await make(0, 0), await make(1, 0)];
  const second = [await make(0, 1), await make(1, 1)];
  const names = [defs[0].name, defs[1].name + (a === b ? ' (второй)' : '')];
  const stats = new RunningStats();
  const recent = [];
  let errors = [0, 0];
  let done = 0;
  const t0 = performance.now();
  let lastReport = t0;

  const snapshot = (finished) => {
    const bb100 = stats.mean;
    const half = stats.halfWidth();
    return {
      a, b, names, seed, pairs: done, totalPairs: pairs, hands: done * 2, finished,
      bb100, half: Number.isFinite(half) ? half : null, errors: errors.slice(),
      verdict: verdict(bb100, half, done), ms: performance.now() - t0,
    };
  };

  for (let i = 0; i < pairs; i++) {
    const { holes, board } = dealCards(makeRng(seed * 1048576 + i, 1), 2);
    let sum = 0;
    for (let leg = 0; leg < 2; leg++) {
      // Место 1 на кнопке. Сначала там бот A, потом бот B с теми же картами мест.
      const seatOfA = leg === 0 ? 1 : 0;
      const pair = leg === 0 ? first : second;
      const { hand, extras } = await playHand({
        bots: seatOfA === 1 ? [pair[1], pair[0]] : [pair[0], pair[1]],
        holes, board, stacks: [stack, stack], timeoutMs,
      });
      sum += hand.net()[seatOfA];
      extras.forEach((x, k) => { if (x.error) errors[hand.log[k].seat === seatOfA ? 0 : 1]++; });
      if (keep > 0) {
        recent.push(recordHand(hand, {
          names: seatOfA === 1 ? [names[1], names[0]] : [names[0], names[1]],
          extras, source: 'match', id: i * 2 + leg + 1,
        }));
        if (recent.length > keep) recent.shift();
      }
    }
    // Среднее на раздачу в bb, умноженное на 100.
    stats.add((sum / 2 / 100) * 100);
    done++;
    const now = performance.now();
    if (now - lastReport >= everyMs) {
      lastReport = now;
      onProgress(snapshot(false));
      await new Promise((r) => setTimeout(r, 0)); // чтобы дошла команда «Стоп»
      if (shouldStop()) break;
    }
  }
  return { ...snapshot(true), stopped: done < pairs, recent };
}
