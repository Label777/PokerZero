// Боты для стола Poker Zero и единый способ их подключения.
//
// Бот: объект с методом async act(obs) -> { type, amount?, probs?, note? }
//   type    'fold' | 'check' | 'call' | 'raise'
//   amount  только для raise: ставка на этой улице ПОСЛЕ рейза («рейз до»), в фишках
//   probs   по желанию: вероятности ходов, например { fold: 0.1, call: 0.6, 'raise 640': 0.3 }
//   note    по желанию: короткое пояснение для журнала
// obs собирает observe() из engine.js. Ничего другого о раздаче бот не получает.
import { cardFromText, evaluate, categoryOf, CATEGORIES, RANKS } from './engine.js';

// ---------- Диапазоны рук ----------

/** 'AKs', 'AKo' или 'QQ' по двум картам. */
export function handClass(a, b) {
  const hi = Math.max(a >> 2, b >> 2);
  const lo = Math.min(a >> 2, b >> 2);
  if (hi === lo) return RANKS[hi] + RANKS[lo];
  return RANKS[hi] + RANKS[lo] + ((a & 3) === (b & 3) ? 's' : 'o');
}

/** Раскрывает запись вида '77+, ATs+, KQo' в набор классов. */
export function parseRange(text) {
  const out = new Set();
  for (const part of text.split(',').map((s) => s.trim()).filter(Boolean)) {
    const plus = part.endsWith('+');
    const base = plus ? part.slice(0, -1) : part;
    const hi = RANKS.indexOf(base[0]);
    const lo = RANKS.indexOf(base[1]);
    if (hi === lo) {
      for (let r = hi; r <= (plus ? 12 : hi); r++) out.add(RANKS[r] + RANKS[r]);
    } else {
      for (let r = lo; r <= (plus ? hi - 1 : lo); r++) out.add(RANKS[hi] + RANKS[r] + base[2]);
    }
  }
  return out;
}

// Доля более сильных стартовых рук для каждой пары карт (по формуле Чена): 0 лучшие, 1 худшие.
const PREFLOP_TOP = (() => {
  const base = [1, 1.5, 2, 2.5, 3, 3.5, 4, 4.5, 5, 6, 7, 8, 10]; // от двойки до туза
  const score = (a, b) => {
    const hi = Math.max(a >> 2, b >> 2);
    const lo = Math.min(a >> 2, b >> 2);
    if (hi === lo) return Math.max(5, base[hi] * 2);
    const gap = hi - lo - 1;
    let s = base[hi] + ((a & 3) === (b & 3) ? 2 : 0);
    s -= [0, 1, 2, 4][gap] ?? 5;
    if (gap < 2 && hi < 10) s += 1;
    return s + hi / 100 + lo / 1000;
  };
  const all = [];
  for (let a = 0; a < 52; a++) for (let b = 0; b < a; b++) all.push([score(a, b), a, b]);
  all.sort((x, y) => y[0] - x[0]);
  const top = new Float32Array(52 * 52);
  all.forEach(([, a, b], i) => {
    top[a * 52 + b] = top[b * 52 + a] = i / all.length;
  });
  return top;
})();

// ---------- Помощники ----------

const clamp = (x, lo, hi) => Math.min(hi, Math.max(lo, x));
const passive = (legal) => ({ type: legal.canCheck ? 'check' : 'call' });
const giveUp = (legal) => ({ type: legal.canCheck ? 'check' : 'fold' });

/** Рейз на долю банка (банк считается после колла), округлённый до 10 фишек. */
function raiseByPot(obs, fraction) {
  const current = Math.max(...obs.bets);
  const to = current + fraction * (obs.pot + obs.legal.callAmount);
  const { minRaiseTo, maxRaiseTo } = obs.legal;
  let amount = clamp(Math.round(to / 10) * 10, minRaiseTo, maxRaiseTo);
  if (amount > 0.7 * maxRaiseTo) amount = maxRaiseTo; // почти весь стек: сразу всё
  return { type: 'raise', amount };
}

/** Выбирает ход из смеси [[вероятность, ход]] и прикладывает сами вероятности. */
function pick(random, mix, note) {
  const probs = {};
  for (const [p, a] of mix) {
    const key = a.type === 'raise' ? `raise ${a.amount}` : a.type;
    probs[key] = (probs[key] || 0) + p;
  }
  let x = random();
  let chosen = mix[mix.length - 1][1];
  for (const [p, a] of mix) {
    if (x < p) { chosen = a; break; }
    x -= p;
  }
  return { ...chosen, probs, note };
}

const percent = (x) => Math.round(x * 100) + '%';

// ---------- Случайный ----------

function createRandom({ random }) {
  return {
    async act(obs) {
      const { legal } = obs;
      const mix = legal.canCheck ? [{ type: 'check' }] : [{ type: 'fold' }, { type: 'call' }];
      if (legal.canRaise) {
        const { minRaiseTo: lo, maxRaiseTo: hi } = legal;
        mix.push({ type: 'raise', amount: lo + Math.floor(random() * (hi - lo + 1)) });
      }
      return pick(random, mix.map((a) => [1 / mix.length, a]), 'Ход выбран наугад');
    },
  };
}

// ---------- Коллер ----------

function createCaller() {
  return {
    async act(obs) {
      const a = passive(obs.legal);
      return { ...a, probs: { [a.type]: 1 }, note: 'Всегда уравнивает и никогда не повышает' };
    },
  };
}

// ---------- Тайтовый ----------

const OPEN = {
  early: parseRange('77+, ATs+, KQs, AJo+'),
  middle: parseRange('66+, A9s+, KJs+, QJs, JTs, ATo+, KQo'),
  late: parseRange('44+, A5s+, K9s+, Q9s+, J9s+, T9s, 98s, A9o+, KTo+, QJo'),
  headsUp: parseRange('22+, A2s+, K5s+, Q8s+, J8s+, T8s+, 97s+, 87s, 76s, A2o+, K9o+, Q9o+, J9o+, T9o'),
};
const CONTINUE = {
  table: parseRange('88+, AJs+, KQs, AQo+'),
  headsUp: parseRange('55+, A7s+, KTs+, QTs+, JTs, A9o+, KJo+'),
};
const PREMIUM = parseRange('QQ+, AKs, AKo');

function createTight({ random }) {
  const preflop = (obs, cls) => {
    const { legal } = obs;
    const headsUp = obs.players === 2;
    const raises = obs.history.filter((h) => h.type === 'raise').length;
    if (raises === 0) {
      const behind = obs.players - 1 - obs.seat; // сколько мест до кнопки
      const zone = headsUp ? 'headsUp' : obs.seat < 2 || behind <= 1 ? 'late' : behind === 2 ? 'middle' : 'early';
      if (OPEN[zone].has(cls) && legal.canRaise) {
        const callers = obs.history.filter((h) => h.type === 'call').length;
        const to = clamp((2.5 + callers) * obs.bigBlind, legal.minRaiseTo, legal.maxRaiseTo);
        return [{ type: 'raise', amount: to }, `${cls}: в таблице для повышения`];
      }
      return [giveUp(legal), `${cls}: нет в таблице для этого места`];
    }
    if (PREMIUM.has(cls)) {
      if (legal.canRaise && raises < 4) return [raiseByPot(obs, 1), `${cls}: одна из лучших рук, повышает снова`];
      return [passive(legal), `${cls}: одна из лучших рук, уравнивает`];
    }
    const cheap = legal.callAmount <= 0.12 * obs.stacks[obs.seat];
    if (raises === 1 && cheap && (headsUp ? CONTINUE.headsUp : CONTINUE.table).has(cls)) {
      return [passive(legal), `${cls}: хватает, чтобы уравнять один рейз`];
    }
    return [giveUp(legal), `${cls}: слабо против рейза`];
  };

  const postflop = (obs, hole, board) => {
    const { legal, pot } = obs;
    const cat = categoryOf(evaluate(hole.concat(board)));
    const boardCat = categoryOf(evaluate(board));
    const boardTop = Math.max(...board.map((c) => c >> 2));
    const ranksOnBoard = board.map((c) => c >> 2);
    const pocket = (hole[0] >> 2) === (hole[1] >> 2);
    const paired = pocket ? hole[0] >> 2
      : Math.max(-1, ...hole.map((c) => c >> 2).filter((r) => ranksOnBoard.includes(r)));
    const price = legal.callAmount / (pot + legal.callAmount);
    const streetRaises = obs.history.filter((h) => h.street === obs.street && h.type === 'raise').length;
    const name = CATEGORIES[cat];

    if (cat > boardCat && cat >= 2 && !(cat === 2 && boardCat === 1)) {
      if (legal.canRaise && (streetRaises < 2 || cat >= 4)) return [[[1, raiseByPot(obs, 0.67)]], `Готовая сильная рука: ${name}`];
      return [[[1, passive(legal)]], `Сильная рука, но много повышений: ${name}`];
    }
    if (cat > boardCat && paired >= boardTop) {
      const what = paired > boardTop ? 'Пара старше стола' : 'Старшая пара';
      if (legal.canCheck && legal.canRaise) return [[[0.7, raiseByPot(obs, 0.5)], [0.3, { type: 'check' }]], what];
      if (price <= 0.34 && streetRaises < 2) return [[[1, passive(legal)]], `${what}, ставка не больше банка`];
      return [[[1, giveUp(legal)]], `${what}, но ставка слишком большая`];
    }
    if (board.length < 5) {
      const flushDraw = [0, 1, 2, 3].some((s) => hole.some((c) => (c & 3) === s)
        && hole.concat(board).filter((c) => (c & 3) === s).length === 4);
      let straightCards = 0;
      for (let r = 0; r < 13; r++) {
        const extra = hole.concat(board, r * 4);
        const ranks = new Set(extra.map((c) => c >> 2));
        for (let lo = -1; lo <= 8; lo++) {
          let run = true;
          for (let k = 0; k < 5; k++) if (!ranks.has((lo + k + 13) % 13)) run = false;
          if (run) { straightCards++; break; }
        }
      }
      if (flushDraw || (straightCards >= 2 && straightCards < 13)) {
        const what = flushDraw ? 'Не хватает одной карты до флеша' : 'Не хватает одной карты до стрита';
        if (legal.canCheck && legal.canRaise) return [[[0.25, raiseByPot(obs, 0.5)], [0.75, { type: 'check' }]], what];
        return [[[1, price <= 0.26 ? passive(legal) : giveUp(legal)]], what];
      }
    }
    if (cat > boardCat && paired >= 0) {
      return [[[1, price <= 0.22 ? passive(legal) : giveUp(legal)]], 'Слабая пара: только дешёвый колл'];
    }
    return [[[1, giveUp(legal)]], 'Ничего не собрал'];
  };

  return {
    async act(obs) {
      const hole = obs.hole.map(cardFromText);
      if (obs.street === 'preflop') {
        const [a, note] = preflop(obs, handClass(hole[0], hole[1]));
        return pick(random, [[1, a]], note);
      }
      const [mix, note] = postflop(obs, hole, obs.board.map(cardFromText));
      return pick(random, mix, note);
    },
  };
}

// ---------- Матчастый ----------

/**
 * Доля банка, которую рука выигрывает в среднем против случайных рук соперников.
 * ranges: для каждого соперника доля лучших стартовых рук, с которыми он мог дойти сюда.
 */
export function estimateEquity(hole, board, ranges, iterations, random) {
  const used = new Uint8Array(52);
  for (const c of hole) used[c] = 1;
  for (const c of board) used[c] = 1;
  const free = [];
  for (let c = 0; c < 52; c++) if (!used[c]) free.push(c);
  const k = ranges.length;
  const mine = hole.concat(board, new Array(5 - board.length));
  const theirs = mine.slice();
  const opp = new Array(2 * k);
  let total = 0;
  for (let it = 0; it < iterations; it++) {
    let m = free.length;
    const take = () => {
      const j = Math.floor(random() * m--);
      const c = free[j];
      free[j] = free[m];
      free[m] = c;
      return c;
    };
    for (let o = 0; o < k; o++) {
      const keep = m;
      for (let tries = 0; tries < 12; tries++) {
        m = keep;
        opp[2 * o] = take();
        opp[2 * o + 1] = take();
        if (PREFLOP_TOP[opp[2 * o] * 52 + opp[2 * o + 1]] <= ranges[o]) break;
      }
    }
    for (let i = 2 + board.length; i < 7; i++) mine[i] = theirs[i] = take();
    const me = evaluate(mine);
    let ties = 1;
    for (let o = 0; o < k; o++) {
      theirs[0] = opp[2 * o];
      theirs[1] = opp[2 * o + 1];
      const r = evaluate(theirs);
      if (r > me) { ties = 0; break; }
      if (r === me) ties++;
    }
    if (ties) total += 1 / ties;
  }
  return total / iterations;
}

function createMath({ random, iterations = 300 }) {
  return {
    async act(obs) {
      const { legal, pot, seat } = obs;
      const headsUp = obs.players === 2;
      const hole = obs.hole.map(cardFromText);
      const board = obs.board.map(cardFromText);
      const pre = obs.street === 'preflop';

      // Что соперник делал до флопа, то и сужает его руки.
      const ranges = [];
      let behind = 0;
      let pressure = 0;
      for (let p = 0; p < obs.players; p++) {
        if (p === seat || obs.folded[p]) continue;
        const own = obs.history.filter((h) => h.seat === p);
        const raised = own.filter((h) => h.street === 'preflop' && h.type === 'raise').length;
        const called = own.some((h) => h.street === 'preflop' && h.type === 'call');
        pressure += own.filter((h) => h.street !== 'preflop' && h.type === 'raise').length;
        if (pre && own.length === 0 && !(headsUp || obs.history.length === 0)) { behind++; continue; }
        if (pre && own.length === 0) { behind++; if (!headsUp) continue; }
        ranges.push(raised > 1 ? 0.12 : raised === 1 ? (headsUp ? 0.6 : 0.3) : called ? (headsUp ? 0.8 : 0.55) : 1);
      }
      if (ranges.length === 0) ranges.push(0.6);
      const equity = estimateEquity(hole, board, ranges, iterations, random);
      const price = legal.canCall ? legal.callAmount / (pot + legal.callAmount) : 0;
      const need = price + Math.min(0.24, 0.1 * pressure) + (pre && !headsUp ? 0.03 * behind : 0);
      const fair = 1 / (ranges.length + 1);
      const relative = equity / fair; // 1: как у всех
      const facts = `Шанс выиграть ${percent(equity)}` + (legal.canCall ? `, для колла нужно ${percent(need)}` : '');

      if (legal.canCheck) {
        if (!legal.canRaise) return pick(random, [[1, { type: 'check' }]], facts);
        if (relative > 1.25) {
          return pick(random, [[0.85, raiseByPot(obs, relative > 1.6 ? 0.8 : 0.55)], [0.15, { type: 'check' }]], facts + ', ставит ради выгоды');
        }
        if (relative < 0.75 && ranges.length === 1 && !pre) {
          return pick(random, [[0.22, raiseByPot(obs, 0.6)], [0.78, { type: 'check' }]], facts + ', иногда блефует');
        }
        return pick(random, [[1, { type: 'check' }]], facts);
      }
      const edge = equity - need;
      if (legal.canRaise && relative > (pre ? 1.22 : 1.5) && edge > (pre ? 0.12 : 0.25)) {
        return pick(random, [[0.8, raiseByPot(obs, pre ? 0.9 : 0.75)], [0.2, { type: 'call' }]], facts + ', повышает ради выгоды');
      }
      if (edge >= 0) return pick(random, [[1, { type: 'call' }]], facts + ', колл выгоден');
      if (legal.canRaise && edge > -0.12 && ranges.length === 1 && pressure < 2) {
        return pick(random, [[0.08, raiseByPot(obs, 0.75)], [0.92, { type: 'fold' }]], facts + ', изредка блефует рейзом');
      }
      return pick(random, [[1, { type: 'fold' }]], facts + ', колл невыгоден');
    },
  };
}

// ---------- Список ботов ----------

/**
 * stateless: true значит, что бот ничего не хранит между ходами: ответ зависит только от obs и random.
 * Это проверяет test/isolation.mjs. Без пометки бот всегда работает в отдельной среде (isolate.js).
 * available: false показывает бота в списке, но выбрать его нельзя.
 * Чтобы подключить Poker Zero, замените его запись на available: true и create().
 * create({ random, seats }) может вернуть промис: например, пока загружается WASM.
 */
export const BOTS = [
  {
    id: 'math', name: 'Матчастый', simple: true, stateless: true, available: true, create: createMath,
    about: 'Перебирает случайные продолжения, сравнивает шанс выиграть с ценой колла, иногда блефует.',
  },
  {
    id: 'tight', name: 'Тайтовый', simple: true, stateless: true, available: true, create: createTight,
    about: 'Играет мало рук по таблице, после флопа ставит только с готовой комбинацией.',
  },
  {
    id: 'caller', name: 'Коллер', simple: true, stateless: true, available: true, create: createCaller,
    about: 'Уравнивает любую ставку, сам не повышает.',
  },
  {
    id: 'random', name: 'Случайный', simple: true, stateless: true, available: true, create: createRandom,
    about: 'Ходит наугад. Нужен для проверки, что стол и другие боты работают.',
  },
  {
    id: 'zero', name: 'Poker Zero', simple: false, available: false, create: null,
    about: 'Появится после этапа 4, когда команда проверит полного бота один на один.',
  },
];

export function botById(id) {
  const def = BOTS.find((b) => b.id === id);
  if (!def) throw new Error('Нет такого бота: ' + id);
  return def;
}

// ---------- Безопасный вызов ----------

/** Приводит probs к виду [[ход, доля]], отбрасывая мусор. */
function cleanProbs(probs) {
  if (!probs || typeof probs !== 'object') return null;
  const out = [];
  for (const [k, v] of Object.entries(probs)) {
    if (typeof v === 'number' && v >= 0 && v <= 1.000001 && out.length < 12) {
      out.push([String(k).slice(0, 24), Math.round(v * 1000) / 1000]);
    }
  }
  return out.length ? out : null;
}

/**
 * Спрашивает бота и проверяет ответ. Ошибка, долгий ответ или недопустимый ход
 * заменяются на чек, а если чека нет, на пас. Причина возвращается в error.
 * Бот в отдельной среде (isolate.js) при этом обрывается и запускается заново. Время запуска в лимит не входит.
 */
export async function askBot(bot, obs, hand, timeoutMs = 5000) {
  const fallback = { type: hand.legal().canCheck ? 'check' : 'fold' };
  let t0 = 0;
  let timer;
  let error = '';
  let answer = null;
  let expired = false;
  try {
    if (bot.ready) await bot.ready;
    const late = new Promise((_, reject) => {
      timer = setTimeout(() => { expired = true; reject(new Error(`не ответил за ${timeoutMs / 1000} с`)); }, timeoutMs);
    });
    t0 = performance.now();
    answer = await Promise.race([bot.act(obs), late]);
    if (performance.now() - t0 > timeoutMs) throw new Error(`не ответил за ${timeoutMs / 1000} с`);
    if (!answer || typeof answer !== 'object') throw new Error('не прислал ход');
    const action = { type: answer.type };
    if (answer.type === 'raise') action.amount = answer.amount;
    const why = hand.whyIllegal(action);
    if (why) throw new Error('недопустимый ход: ' + why);
    return {
      action, error: '', probs: cleanProbs(answer.probs),
      note: typeof answer.note === 'string' ? answer.note.slice(0, 300) : '',
    };
  } catch (e) {
    error = String((e && e.message) || e).slice(0, 200);
    if (expired && bot.restart) bot.restart();
  } finally {
    clearTimeout(timer);
  }
  const what = fallback.type === 'check' ? 'засчитан чек' : 'засчитан пас';
  return { action: fallback, error: `${error}; ${what}`, probs: null, note: '' };
}
