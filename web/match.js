// Матч двух ботов один на один. Каждый расклад играется дважды: второй раз боты меняются местами,
// поэтому везение с картами почти сокращается, а интервал считается по парам.
import { Hand, observe, recordHand, makeRng, dealCards } from './engine.js';
import { askBot, botById } from './bots.js';
import { seatBot } from './isolate.js';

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

/** Вероятность |T| < t для целого числа степеней свободы: точная конечная сумма. */
function studentInside(t, df) {
  const angle = Math.atan(t / Math.sqrt(df));
  const cos2 = Math.cos(angle) ** 2;
  const odd = df % 2 === 1;
  let term = odd ? Math.cos(angle) : 1;
  let sum = df === 1 ? 0 : term;
  for (let k = odd ? 3 : 2; k <= df - 2; k += 2) {
    term *= cos2 * ((k - 1) / k);
    sum += term;
  }
  return odd ? (2 / Math.PI) * (angle + Math.sin(angle) * sum) : Math.sin(angle) * sum;
}

/** Квантиль 0,975 распределения Стьюдента: до 60 степеней свободы точно, дальше по разложению. */
export function tQuantile975(df) {
  if (df <= 60) {
    let lo = 1.9, hi = 13;
    for (let i = 0; i < 60; i++) {
      const mid = (lo + hi) / 2;
      if (studentInside(mid, df) < 0.95) lo = mid; else hi = mid;
    }
    return (lo + hi) / 2;
  }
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

/** Один розыгрыш. bots[p] сидит на месте p. Если матч остановили посреди раздачи, вернёт null. */
export async function playHand({ bots, holes, board, stacks, blinds = [50, 100], timeoutMs, shouldStop = () => false }) {
  const hand = new Hand({ stacks, holes, board, blinds });
  const extras = [];
  while (!hand.over) {
    if (shouldStop()) return null;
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
 * open: способ открыть отдельную среду для бота (см. seatBot), нужен ботам без пометки stateless.
 */
export async function runMatch({
  a, b, hands, seed, stack = 10000, timeoutMs = 5000, keep = 20,
  onProgress = () => {}, shouldStop = () => false, everyMs = 200, open = null, isolateAll = false,
}) {
  const pairs = Math.max(1, Math.floor(hands / 2));
  const defs = [botById(a), botById(b)];
  // Четыре отдельных бота: на каждое место и на каждый из двух розыгрышей. Боту с памятью seatBot даёт
  // каждый раз свою среду, иначе во втором розыгрыше он вспомнил бы карты, которые теперь у соперника.
  const seated = await Promise.allSettled([0, 1, 2, 3].map((i) => seatBot(defs[i % 2], {
    seed, stream: 1000 + i, seats: 2, open, always: isolateAll,
  })));
  const closeAll = () => seated.forEach((s) => s.value?.close?.());
  const broken = seated.find((s) => s.status === 'rejected');
  if (broken) {
    closeAll();
    throw broken.reason;
  }
  const [a1, b1, a2, b2] = seated.map((s) => s.value);
  const first = [a1, b1];
  const second = [a2, b2];
  const names = [defs[0].name, defs[1].name + (a === b ? ' (второй)' : '')];
  const stats = new RunningStats();
  const recent = [];
  const errors = [0, 0];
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

  try {
    for (let i = 0; i < pairs; i++) {
      const { holes, board } = dealCards(makeRng(seed * 1048576 + i, 1), 2);
      const legs = [];
      for (let leg = 0; leg < 2; leg++) {
        // Место 1 на кнопке. Сначала там бот A, потом бот B с теми же картами мест.
        const [botA, botB] = leg === 0 ? first : second;
        const played = await playHand({
          bots: leg === 0 ? [botB, botA] : [botA, botB],
          holes, board, stacks: [stack, stack], timeoutMs, shouldStop,
        });
        if (!played) break;
        legs.push({ ...played, seatOfA: leg === 0 ? 1 : 0 });
      }
      if (legs.length < 2) break; // остановили посреди расклада: неполная пара не считается
      let sum = 0;
      legs.forEach(({ hand, extras, seatOfA }, leg) => {
        sum += hand.net()[seatOfA];
        extras.forEach((x, k) => { if (x.error) errors[hand.log[k].seat === seatOfA ? 0 : 1]++; });
        if (keep > 0) {
          recent.push(recordHand(hand, {
            names: seatOfA === 1 ? [names[1], names[0]] : [names[0], names[1]],
            extras, source: 'match', id: i * 2 + leg + 1,
          }));
          if (recent.length > keep) recent.shift();
        }
      });
      stats.add((sum / 2 / 100) * 100); // среднее на раздачу в bb, умноженное на 100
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
  } finally {
    closeAll();
  }
}
