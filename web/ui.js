// Интерфейс стола. Правила в engine.js, боты в bots.js, матч в match.js.
import {
  Hand, observe, recordHand, replayRecord, makeRng, unitRandom, dealCards, evaluate, categoryOf,
  cardToText, cardsFromText, CATEGORIES,
} from './engine.js';
import { BOTS, botById, askBot } from './bots.js';
import { browserWorkers, seatBot } from './isolate.js';
import { runMatch, RunningStats, MIN_PAIRS } from './match.js';
import { recordToPhh, recordsToPhhs } from './phh.js';

const STACK = 10000;
const BB = 100;
const KEEP_HANDS = 200; // в памяти
const STORE_HANDS = 60; // между визитами
const ENOUGH_HANDS = 1000;
const KEEP_COUNTED = 500; // сколько последних раздач помнить как посчитанные
const FRESH_MS = 30000; // сколько следить, не затёрла ли другая вкладка нашу запись
const MAX_DECK = 2 ** 33 - 1; // больше нельзя: номер набора и номер расклада вместе должны быть точным целым

// ---------- Мелочи ----------

const $ = (id) => document.getElementById(id);

/** Создаёт элемент. Дети: узлы или строки; строки всегда попадают как текст, не как разметка. */
function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v === null || v === undefined || v === false) continue;
    if (k === 'class') node.className = v;
    else if (k === 'style') node.style.cssText = v;
    else if (k.startsWith('on')) node.addEventListener(k.slice(2), v);
    else node.setAttribute(k, v === true ? '' : v);
  }
  node.append(...children.flat().filter((c) => c !== null && c !== undefined && c !== false));
  return node;
}

function icon(id, box = '0 0 20 20') {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', box);
  svg.setAttribute('aria-hidden', 'true');
  if (id.startsWith('M')) {
    const path = document.createElementNS(ns, 'path');
    path.setAttribute('d', id);
    svg.append(path);
  } else {
    const use = document.createElementNS(ns, 'use');
    use.setAttribute('href', '#' + id);
    svg.append(use);
  }
  return svg;
}

const chips = (x) => String(Math.round(x)).replace(/\B(?=(\d{3})+(?!\d))/g, '\u00a0');
function signed(x, digits = 1) {
  const r = Number(x.toFixed(digits));
  const [whole, frac] = Math.abs(r).toFixed(digits).split('.');
  const text = chips(Number(whole)) + (frac && Number(frac) !== 0 ? ',' + frac.replace(/0+$/, '') : '');
  return (r > 0 ? '+' : r < 0 ? '\u2212' : '') + text;
}
const inBb = (x) => x / BB;
function plural(n, one, few, many) {
  const d = n % 10, h = n % 100;
  return d === 1 && h !== 11 ? one : d >= 2 && d <= 4 && (h < 12 || h > 14) ? few : many;
}
const handsWord = (n) => `${chips(n)} ${plural(n, 'раздача', 'раздачи', 'раздач')}`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const clamp01 = (x) => Math.min(1, Math.max(0, x));

const SUIT_NAMES = { s: 'пик', h: 'червей', d: 'бубен', c: 'треф' };
const RANK_NAMES = {
  A: 'туз', K: 'король', Q: 'дама', J: 'валет', T: '10',
};
const cardName = (t) => `${RANK_NAMES[t[0]] || t[0]} ${SUIT_NAMES[t[1]]}`;

function cardNode(text, extra = '') {
  if (!text) return el('span', { class: 'card back ' + extra, 'aria-hidden': 'true' });
  return el('span', { class: `card ${text[1]}${text[0] === 'T' ? ' ten' : ''} ${extra}`, role: 'img', 'aria-label': cardName(text) },
    el('span', { 'aria-hidden': 'true' }, text[0] === 'T' ? '10' : text[0]), icon('suit-' + text[1]));
}

const store = {
  read(key, fallback) {
    try { return JSON.parse(localStorage.getItem(key)) ?? fallback; } catch { return fallback; }
  },
  text(key) {
    try { return localStorage.getItem(key); } catch { return null; }
  },
  write(key, value) { return this.writeText(key, JSON.stringify(value)); },
  writeText(key, text) {
    try {
      localStorage.setItem(key, text);
      return true;
    } catch { return false; } // страница работает и без памяти
  },
};

let toastTimer;
function toast(text) {
  $('toast').textContent = text;
  $('toast').hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { $('toast').hidden = true; }, 2600);
}

async function copyText(text, done) {
  try {
    await navigator.clipboard.writeText(text);
    toast(done);
  } catch {
    $('copy-text').value = text;
    $('copy-box').showModal();
    $('copy-text').focus();
    $('copy-text').select();
  }
}

// ---------- Состояние ----------

const app = {
  tab: 'game',
  settings: { seats: 6, bot: 'mix', speed: 450 },
  scores: {}, // ключ «места:соперник» -> {n, mean, m2} в bb за раздачу
  hands: [], // записи моих раздач, новые в конце
  matchHands: [],
  matchResult: null,
  nextId: 1,
  counted: [], // ключи раздач, уже вошедших в счёт, общие для всех вкладок
  fresh: [], // свои недавние раздачи {key, score, net, savedAt}: вернём их, если другая вкладка затёрла запись
  lastText: null, // что лежало в памяти браузера, когда мы читали или писали последний раз
  saved: true, // удалась ли последняя запись в память браузера
};

const MIXES = { 6: ['math', 'tight', 'caller', 'math', 'tight'], 2: ['math'] };
const scoreKey = () => `${app.settings.seats}:${app.settings.bot}`;

function cleanSettings(s) {
  const out = { ...app.settings };
  if (s && (s.seats === 2 || s.seats === 6)) out.seats = s.seats;
  if (s && (s.bot === 'mix' || BOTS.some((b) => b.id === s.bot && b.available))) out.bot = s.bot;
  if (s && [0, 450, 900].includes(s.speed)) out.speed = s.speed;
  if (out.seats === 2 && out.bot === 'mix') out.bot = 'math';
  return out;
}

/** Запись годится, только если правила её действительно проигрывают до конца. */
function validRecord(r) {
  try {
    if (!r || r.names.length !== r.start.length || ![2, 6].includes(r.names.length)) return false;
    const h = replayRecord(r);
    return h.over && h.final.every((x, i) => x === r.final[i]);
  } catch { return false; }
}

/** Раздачу узнаём по картам: одинаковых раскладов двух или шести рук со всей доской не бывает. */
const handKey = (r) => r.holes.join('') + r.board;

/** Счёт и список посчитанного берёт из data целиком, раздачи добавляет к тем, что уже есть. */
function loadHistory(data) {
  if (!data || !Array.isArray(data.hands)) return;
  const have = new Set(app.hands.map(handKey));
  const extra = data.hands.filter((r) => validRecord(r) && !have.has(handKey(r)));
  app.hands = app.hands.concat(extra).sort((x, y) => x.id - y.id).slice(-KEEP_HANDS);
  app.scores = {};
  for (const [k, s] of Object.entries(data.scores || {})) {
    if (s && s.n > 0 && [s.n, s.mean, s.m2].every(Number.isFinite)) app.scores[k] = { n: s.n, mean: s.mean, m2: s.m2 };
  }
  app.counted = Array.isArray(data.counted) ? data.counted.filter((k) => typeof k === 'string').slice(-KEEP_COUNTED) : [];
  app.nextId = Math.max(app.nextId, ...app.hands.map((h) => h.id + 1), Number(data.nextId) || 1);
}

function addToScore({ key, score, net }) {
  const s = Object.assign(new RunningStats(), app.scores[score]);
  s.add(net);
  app.scores[score] = { n: s.n, mean: s.mean, m2: s.m2 };
  app.counted = app.counted.concat(key).slice(-KEEP_COUNTED);
}

/**
 * Подхватывает то, что записала другая вкладка. Счёт в памяти браузера главный, но если в нём нет нашей
 * только что сыгранной раздачи (вкладки записали одновременно), она добавляется снова.
 * Возвращает true, если пришлось добавлять.
 */
function syncHistory() {
  const text = store.text('pz-history');
  if (!text || text === app.lastText) return false;
  let data = null;
  try { data = JSON.parse(text); } catch { /* испорченную запись заменим своей */ }
  app.lastText = text;
  if (!data || !Array.isArray(data.hands)) return false;
  loadHistory(data);
  app.fresh = app.fresh.filter((f) => !f.savedAt || Date.now() - f.savedAt < FRESH_MS);
  const lost = app.fresh.filter((f) => !app.counted.includes(f.key)
    && !data.hands.some((r) => validRecord(r) && handKey(r) === f.key));
  for (const f of lost) {
    addToScore(f);
    const own = app.hands.find((r) => handKey(r) === f.key);
    if (own && app.hands.some((r) => r !== own && r.id === own.id)) own.id = app.nextId++;
  }
  return lost.length > 0;
}

function saveAll() {
  syncHistory();
  store.write('pz-settings', app.settings);
  const text = JSON.stringify({
    hands: app.hands.slice(-STORE_HANDS), scores: app.scores, nextId: app.nextId, counted: app.counted, game: currentGame(),
  });
  app.saved = store.writeText('pz-history', text);
  if (!app.saved) return;
  app.lastText = text;
  for (const f of app.fresh) f.savedAt ||= Date.now();
}

/** Другая вкладка что-то записала. */
function onOtherTab(e) {
  if (e.key !== 'pz-history' || !game.hand) return;
  const before = JSON.stringify(app.scores[scoreKey()]);
  // Пауза случайная, чтобы две вкладки не затирали друг друга в ногу.
  if (syncHistory()) setTimeout(saveAll, 20 + Math.random() * 200);
  if (!game.done && app.counted.includes(game.key)) game.elsewhere = true;
  if (JSON.stringify(app.scores[scoreKey()]) === before) return;
  drawGame(game.revealed);
  if (app.tab === 'hands' && !review.record) drawList();
}

// ---------- Рисование стола (игра и просмотр) ----------

/** Позиция места p: считаем от баттона. Один на один баттон ставит и малый блайнд. */
function positionOf(p, button, n) {
  const k = (p - button - 1 + n) % n; // 0: первый после баттона
  if (n === 2) return k === 0 ? 'BB' : 'BTN/SB';
  if (k === n - 1) return 'BTN';
  return ['SB', 'BB', ...['UTG', 'HJ', 'CO'].slice(6 - n)][k];
}
const POSITION_NAMES = {
  BTN: 'баттон', 'BTN/SB': 'баттон и малый блайнд', SB: 'малый блайнд', BB: 'большой блайнд', UTG: 'первая позиция, UTG', HJ: 'хайджек', CO: 'катофф',
};
const posNode = (pos) => el('span', { class: 'pos' + (pos.startsWith('BTN') ? ' btn-pos' : ''), title: POSITION_NAMES[pos], role: 'img', 'aria-label': POSITION_NAMES[pos] }, pos);
/** Имя вместе с позицией: «Тайтовый 1 (CO)». */
const withPos = (hand, names, p) => `${names[p]} (${positionOf(p, hand.button, hand.n)})`;

const SLOTS = { 2: [0, 3], 6: [0, 1, 2, 3, 4, 5] };
const ACT_WORDS = { fold: 'пас', check: 'чек', call: 'колл', raise: 'рейз' };

/** Был ли до этого хода на улице бет: первая ставка после флопа называется ставкой, а не рейзом. */
function actWord(log, i) {
  const e = log[i];
  if (e.type !== 'raise') return ACT_WORDS[e.type];
  if (e.street === 0) return 'рейз';
  return log.slice(0, i).some((x) => x.street === e.street && x.type === 'raise') ? 'рейз' : 'ставка';
}

/**
 * view: { hand, names, bottom, open(p) -> показать ли карты, boardLen, result, turn, corner }
 * bottom: место внизу стола.
 */
function drawTable(root, view, previous) {
  const { hand, names, bottom, result } = view;
  const n = hand.n;
  const slots = SLOTS[n];
  const nodes = [el('div', { class: 'felt' })];
  const boardLen = view.boardLen ?? hand.boardLength;
  const old = previous && previous.hand === hand ? previous.boardLen : previous && previous.key === view.key ? previous.boardLen : 0;

  const board = [];
  for (let i = 0; i < 5; i++) {
    board.push(i < boardLen
      ? cardNode(cardToText(hand.runout[i]), i >= old ? 'fresh' : '')
      : el('span', { class: 'card slot', 'aria-hidden': 'true' }));
  }
  const potText = result ? '' : `Банк ${chips(hand.committed.reduce((a, b) => a + b, 0))}`;
  nodes.push(el('div', { class: 'middle' },
    el('div', { class: 'chalk pot num' }, result ? view.resultText || '\u00a0' : potText),
    el('div', { class: 'board', role: 'group', 'aria-label': 'Общие карты' }, board),
    el('div', { class: 'chalk blinds' }, `Блайнды ${hand.blinds[0]}/${hand.blinds[1]}`)));

  const street = hand.street;
  const lastAct = new Array(n).fill(-1);
  hand.log.forEach((e, i) => { if (e.street === street || e.type === 'fold') lastAct[e.seat] = i; });

  for (let k = 0; k < n; k++) {
    const p = (bottom + k) % n;
    const slot = slots[k];
    const open = view.open(p);
    const won = result && hand.final[p] - hand.stacks[p] > 0;
    const cards = (open ? hand.holes[p].map((c) => cardNode(cardToText(c), 'row')) : hand.folded[p] ? [] : [cardNode(), cardNode()]);
    if (slot === 0) cards.forEach((c) => c.classList.remove('row'));
    const stack = result ? hand.final[p] : hand.stacks[p];
    nodes.push(el('div', {
      class: `seat p${slot}${hand.folded[p] ? ' out' : ''}${view.turn === p ? ' turn' : ''}${won ? ' won' : ''}${open ? ' shown' : ''}`,
    },
    el('div', { class: 'hole' + (open ? ' open' : '') }, cards),
    el('div', { class: 'plaque' },
      el('div', { class: 'name' }, names[p]),
      el('div', { class: 'line' }, posNode(positionOf(p, hand.button, n)),
        el('div', { class: 'stack num' }, stack === 0 && !result ? 'Олл-ин' : chips(stack))),
      p === hand.button ? el('span', { class: 'dealer', title: 'Дилер', role: 'img', 'aria-label': 'Дилер' }, 'D') : null)));

    // Меловая пометка: последний ход и ставка на этой улице, а в конце выигрыш.
    let mark = null;
    if (result) {
      if (won) mark = [el('b', { class: 'num' }, '+' + chips(hand.final[p] - hand.stacks[p]))];
      else if (hand.folded[p]) mark = ['пас'];
    } else if (hand.folded[p]) mark = ['пас'];
    else if (lastAct[p] >= 0 || hand.bets[p] > 0) {
      const word = lastAct[p] >= 0 ? actWord(hand.log, lastAct[p]) : '';
      mark = [word ? el('span', { class: 'w' }, word + ' ') : null, hand.bets[p] > 0 && word !== 'чек' ? el('b', { class: 'num' }, chips(hand.bets[p])) : null];
    }
    if (mark) nodes.push(el('div', { class: `bet chalk b${slot}` }, mark));
  }
  root.classList.toggle('duel', n === 2);
  root.classList.toggle('open3', view.open((bottom + slots.indexOf(3)) % n));
  if (view.corner) nodes.push(...view.corner);
  root.replaceChildren(...nodes);
}

const OF_RANKS = ['двоек', 'троек', 'четвёрок', 'пятёрок', 'шестёрок', 'семёрок', 'восьмёрок', 'девяток', 'десяток', 'валетов', 'дам', 'королей', 'тузов'];
const PLURAL_RANKS = ['двойки', 'тройки', 'четвёрки', 'пятёрки', 'шестёрки', 'семёрки', 'восьмёрки', 'девятки', 'десятки', 'валеты', 'дамы', 'короли', 'тузы'];

/** Комбинация словами: «пара тузов», «две пары (короли и девятки)». */
function describeRank(rank) {
  const cat = categoryOf(rank);
  const main = (rank >> 13) & 8191; // набор номиналов самой комбинации
  const top = 31 - Math.clz32(main);
  if (cat === 1) return `пара ${OF_RANKS[top]}`;
  if (cat === 2) return `две пары (${PLURAL_RANKS[top]} и ${PLURAL_RANKS[31 - Math.clz32(main & ~(1 << top))]})`;
  if (cat === 3) return `тройка ${OF_RANKS[top]}`;
  if (cat === 7) return `каре ${OF_RANKS[top]}`;
  return CATEGORIES[cat];
}

function outcomeText(hand, names, hero) {
  const alive = names.map((_, p) => p).filter((p) => !hand.folded[p]);
  if (!hand.showdown) {
    return alive[0] === hero ? 'Все спасовали, банк ваш.' : `Все спасовали, банк забирает ${names[alive[0]]}.`;
  }
  const best = alive.filter((p) => hand.pots.some((pot) => pot.winners.includes(p)));
  return 'Вскрытие. ' + best.map((p) => `${p === hero ? 'Вы' : names[p]}: ${describeRank(hand.ranks[p])}`).join('; ') + '.';
}

// ---------- Игра ----------

const game = {
  token: 0, hand: null, names: [], extras: [], button: 0, bots: [], heroSeat: 0,
  skip: false, boardLen: null, drawn: null, errors: [], started: false,
  key: '', // карты раздачи, по ним она узнаётся в других вкладках
  done: false, // исход решён и записан
  revealed: false, // и показан: после олл-ина карты открываются по одной
  before: null, // счёт до раздачи, пока карты ещё открываются
  elsewhere: false, // эту же раздачу уже доиграла другая вкладка
};

/** Индекс места за столом (0: вы) для места раздачи p. */
const tableIndex = (p) => (game.button + 1 + p) % game.hand.n;

/** Способ открыть отдельную среду для бота или null, если Worker недоступен. */
const workerOpener = (() => {
  let open;
  return () => {
    if (open === undefined) {
      const core = document.getElementById('core');
      open = core && typeof Worker === 'function' ? browserWorkers(core.textContent) : null;
    }
    return open;
  };
})();

/**
 * Каждый соперник работает в своём Worker: зависший бот обрывается по времени и не видит чужой памяти.
 * Среды запускаются в фоне, поэтому стол появляется сразу.
 */
function seatBots() {
  const { seats, bot } = app.settings;
  const ids = bot === 'mix' ? MIXES[seats] : new Array(seats - 1).fill(bot);
  const total = {};
  ids.forEach((id) => { total[id] = (total[id] || 0) + 1; });
  const seen = {};
  const bots = [];
  for (const id of ids) {
    const def = botById(id);
    seen[id] = (seen[id] || 0) + 1;
    const name = def.name + (total[id] > 1 ? ' ' + seen[id] : '');
    const [seed, stream] = freshSeed();
    const brain = seatBot(def, {
      seed, stream, seats, options: { iterations: 1500 }, open: workerOpener(), always: true,
    }).catch((e) => ({ act: () => { throw e; } }));
    bots.push({ name, brain });
  }
  return bots;
}

function dismissBots() {
  for (const b of game.bots) b.brain.then((brain) => brain.close?.());
  game.bots = [];
}

function freshSeed() {
  const a = new Uint32Array(2);
  crypto.getRandomValues(a);
  return [a[0] * 2097152 + (a[1] >>> 11), a[1]];
}

async function newHand({ instant = false } = {}) {
  const token = ++game.token;
  const n = app.settings.seats;
  if (!game.bots.length) {
    game.bots = seatBots();
    // Первая раздача: вы на кнопке, поэтому соперники уже успели походить.
    game.button = 0;
  } else game.button = (game.button + 1) % n;
  const [seed, stream] = freshSeed();
  const { holes, board } = dealCards(makeRng(seed, stream), n);
  setHand(new Hand({ stacks: new Array(n).fill(STACK), holes, board }), []);
  saveAll();
  if (instant) drawGame();
  await pump(token, instant);
}

function setHand(hand, extras) {
  const n = hand.n;
  Object.assign(game, {
    hand, extras, skip: false, boardLen: null, errors: [], done: false, revealed: false, before: null, elsewhere: false,
    key: hand.holes.flat().concat(hand.runout).map(cardToText).join(''),
  });
  game.names = hand.holes.map((_, p) => {
    const t = (game.button + 1 + p) % n;
    return t === 0 ? 'Вы' : game.bots[t - 1].name;
  });
  game.heroSeat = game.names.indexOf('Вы');
}

/** Ведёт раздачу, пока не понадобится ход владельца. */
async function pump(token, instant = false) {
  const { hand } = game;
  while (!hand.over && hand.actor !== game.heroSeat) {
    const p = hand.actor;
    if (!instant) {
      drawGame();
      const folded = hand.folded[game.heroSeat];
      if (!game.skip && app.settings.speed) await sleep(folded ? app.settings.speed / 2 : app.settings.speed);
      if (token !== game.token) return;
    }
    const lenBefore = hand.boardLength;
    const answer = await askBot(await game.bots[tableIndex(p) - 1].brain, observe(hand, p), hand);
    if (token !== game.token) return;
    hand.apply(answer.action);
    game.extras.push(answer);
    if (answer.error) {
      game.errors.push(`${game.names[p]}: ${answer.error}`);
      console.warn(`Бот «${game.names[p]}» ошибся: ${answer.error}`);
    }
    if (hand.over) {
      finishHand();
      await runOut(token, lenBefore, instant);
    } else saveAll();
  }
  if (token !== game.token) return;
  if (hand.over) {
    finishHand();
    game.revealed = true;
    game.before = null;
    saveAll();
    if (app.tab === 'hands' && review.source === 'game') drawList();
  }
  drawGame(true);
}

/** После олл-ина открывает оставшиеся улицы по одной. */
async function runOut(token, from, instant) {
  if (!game.hand.showdown || instant || game.skip || !app.settings.speed) return;
  for (const len of [3, 4, 5]) {
    if (len <= from) continue;
    game.boardLen = len === 3 ? 0 : len - 1;
    drawGame();
    await sleep(Math.max(500, app.settings.speed));
    if (token !== game.token) return;
  }
  game.boardLen = 5;
  drawGame();
  await sleep(400);
  game.boardLen = null;
}

/**
 * Записывает раздачу в счёт и журнал, как только решений больше нет, ещё до открытия оставшихся карт:
 * смена соперников, закрытая страница или вторая вкладка её уже не потеряют.
 */
function finishHand() {
  if (game.done) return;
  game.done = true;
  syncHistory();
  game.before = scoreParts();
  const { hand, names, extras, heroSeat, key } = game;
  if (game.elsewhere || app.counted.includes(key) || app.hands.some((r) => handKey(r) === key)) game.elsewhere = true;
  else {
    app.hands.push(recordHand(hand, { names, hero: heroSeat, extras, id: app.nextId++ }));
    if (app.hands.length > KEEP_HANDS) app.hands.shift();
    const f = { key, score: scoreKey(), net: inBb(hand.net()[heroSeat]), savedAt: 0 };
    app.fresh.push(f);
    addToScore(f);
  }
  saveAll();
}

async function heroAct(action) {
  const { hand } = game;
  if (hand.over || hand.actor !== game.heroSeat || hand.whyIllegal(action)) return;
  const token = game.token;
  const lenBefore = hand.boardLength;
  hand.apply(action);
  game.extras.push(null);
  if (!hand.over) saveAll();
  else {
    finishHand();
    await runOut(token, lenBefore, false);
    if (token !== game.token) return;
  }
  await pump(token);
}

// ---------- Экран игры ----------

function scoreParts() {
  const s = Object.assign(new RunningStats(), app.scores[scoreKey()]);
  return { n: s.n, total: s.mean * s.n, per100: s.mean * 100, half: s.halfWidth() * 100 };
}

const ELSEWHERE = 'Эту раздачу уже доиграла другая вкладка: в счёт и журнал вошёл тот исход.';
const UNSAVED = 'Браузер не даёт сохранять: если закрыть или обновить страницу, счёт и незаконченная раздача пропадут.';

function scoreNote(s) {
  return app.saved ? sampleNote(s) : `${UNSAVED} ${sampleNote(s)}`;
}

function sampleNote({ n, per100, half }) {
  if (n === 0) return 'Счёт начнётся после первой доигранной раздачи.';
  if (n < ENOUGH_HANDS) {
    return `Выборка мала: за ${handsWord(n).replace('раздача', 'раздачу')} исход решает везение. Судить можно хотя бы после ${chips(ENOUGH_HANDS)}.`;
  }
  const lo = signed(per100 - half, 0), hi = signed(per100 + half, 0);
  return `С вероятностью 95% настоящий результат между ${lo} и ${hi} bb/100.`;
}

function drawGame(settled = false) {
  const { hand, names, heroSeat } = game;
  if (!hand) return;
  const over = hand.over && game.boardLen === null;
  const allIn = hand.over && hand.showdown;
  const s = game.before ?? scoreParts();
  const view = {
    hand, names, bottom: heroSeat, key: hand,
    open: (p) => p === heroSeat || (allIn && !hand.folded[p]),
    boardLen: game.boardLen ?? hand.boardLength,
    result: over, resultText: over ? winnersLine(hand, names, heroSeat) : '',
    turn: hand.over ? -1 : hand.actor,
    corner: [
      el('div', { class: 'corner left num' }, el('div', {}, handsWord(s.n)),
        el('strong', {}, `${signed(s.total)} bb`), el('div', {}, `${signed(s.per100, 0)} bb/100`),
        app.saved ? null : el('div', { class: 'nosave' }, 'не сохраняется')),
      el('div', { class: 'corner right' }, el('button', { class: 'btn', type: 'button', id: 'open-settings', onclick: openSettings }, 'Настройки')),
    ],
  };
  const hadFocus = document.activeElement && document.activeElement.id === 'open-settings';
  drawTable($('game-table'), view, game.drawn);
  if (hadFocus) $('open-settings').focus();
  game.drawn = { hand, boardLen: view.boardLen };
  drawPanel(over && settled);
  drawSide(s);
}

function winnersLine(hand, names, hero) {
  const w = names.map((_, p) => p).filter((p) => hand.final[p] > hand.stacks[p]);
  if (w.length > 1) return 'Банк делят';
  if (w[0] === hero) return 'Банк ваш';
  return `Банк: ${names[w[0]]}`;
}

function drawPanel(over) {
  const { hand, heroSeat } = game;
  const mine = !hand.over && hand.actor === heroSeat;
  const legal = mine ? hand.legal() : null;
  $('size').hidden = !(mine && legal.canRaise);
  $('no-raise').hidden = !(mine && !legal.canRaise);
  $('moves').hidden = !mine;
  $('waiting').hidden = mine || over;
  $('do-skip').disabled = game.skip;
  $('after').hidden = !over;
  $('status').hidden = over && !game.errors.length;

  const status = $('status');
  const problem = game.errors[game.errors.length - 1];
  status.classList.toggle('bad', !!problem);
  if (problem) status.textContent = `Сбой бота. ${problem}.`;
  else if (mine) {
    const board = hand.board;
    const have = board.length ? `, у вас ${ownHand(evaluate(hand.holes[heroSeat].concat(board)))}` : '';
    status.textContent = `${positionOf(heroSeat, hand.button, hand.n)}, ваш ход${have}`;
  } else if (!hand.over) status.textContent = `Ходит ${withPos(hand, game.names, hand.actor)}`;
  else status.textContent = 'Открываем оставшиеся карты';

  if (mine) {
    $('do-fold').disabled = !legal.canFold;
    $('do-call').replaceChildren(...(legal.canCheck ? ['Чек'] : [el('small', {}, legal.callAmount === hand.stacks[heroSeat] ? 'Колл, олл-ин' : 'Колл'), chips(legal.callAmount)]));
    $('do-raise').hidden = !legal.canRaise;
    if (legal.canRaise) {
      if (sizing.key !== hand.log.length || sizing.hand !== hand) {
        sizing.key = hand.log.length;
        sizing.hand = hand;
        setAmount(hand.street === 0 ? Math.max(legal.minRaiseTo, 250) : presetAmount('half'));
      }
      drawAmount();
    } else {
      $('no-raise').textContent = legal.callAmount === hand.stacks[heroSeat]
        ? 'Повысить нельзя: колл забирает все ваши фишки.'
        : 'Повысить нельзя: можно только уравнять или спасовать.';
    }
  }
  if (over) {
    const net = hand.net()[heroSeat];
    const s = scoreParts();
    $('after-score').textContent = net > 0 ? `Вы выиграли ${signed(inBb(net)).slice(1)} bb` : net < 0 ? `Вы проиграли ${signed(inBb(net)).slice(1)} bb` : 'Вы остались при своих';
    $('after-why').textContent = outcomeText(hand, game.names, heroSeat);
    $('after-note').textContent = game.elsewhere ? `${ELSEWHERE} ${scoreNote(s)}` : scoreNote(s);
    $('after-note').classList.toggle('unsaved', !app.saved);
  }
}

const ownHand = (rank) => (categoryOf(rank) === 0 ? 'пока нет пары' : describeRank(rank));

function drawSide(s) {
  $('side-score').replaceChildren(
    el('h3', {}, 'Ваш счёт'),
    el('dl', { class: 'facts num' }, el('dt', {}, 'Раздач'), el('dd', {}, chips(s.n)),
      el('dt', {}, 'Итог'), el('dd', {}, `${signed(s.total)} bb`),
      el('dt', {}, 'На 100 раздач'), el('dd', {}, `${signed(s.per100, 0)} bb`)),
    el('p', { class: 'hint' }, scoreNote(s)));
  const { hand, names } = game;
  const items = [];
  let street = -1;
  hand.log.forEach((e, i) => {
    if (e.street !== street) {
      street = e.street;
      items.push(el('li', { class: 'street' }, ['До флопа', 'Флоп', 'Тёрн', 'Ривер'][street]));
    }
    items.push(el('li', { class: 'num' }, `${withPos(hand, names, e.seat)}: ${logText(hand.log, i)}`));
    const x = game.extras[i];
    if (x && x.error) items.push(el('li', { class: 'bad' }, `Сбой бота: ${x.error}`));
  });
  if (!items.length) items.push(el('li', { class: 'hint' }, 'Ходов ещё не было'));
  $('side-log').replaceChildren(...items);
}

function logText(log, i) {
  const e = log[i];
  const word = actWord(log, i);
  const size = e.type === 'raise' ? (word === 'рейз' ? ` до ${chips(e.amount)}` : ` ${chips(e.amount)}`) : e.type === 'call' ? ` ${chips(e.paid)}` : '';
  return word + size + (e.allIn ? ', олл-ин' : '');
}

// ---------- Размер рейза ----------

const sizing = { key: -1, hand: null, amount: 0, preset: '' };

function presetAmount(kind) {
  const { hand } = game;
  const l = hand.legal();
  if (kind === 'min') return l.minRaiseTo;
  if (kind === 'max') return l.maxRaiseTo;
  const to = hand.currentBet + (kind === 'half' ? 0.5 : 1) * (hand.pot + l.callAmount);
  return Math.min(l.maxRaiseTo, Math.max(l.minRaiseTo, Math.round(to / 10) * 10));
}

function setAmount(amount, from = '') {
  sizing.amount = amount;
  sizing.from = from;
}

/** Ползунок растёт по степенному закону: мелкие рейзы удобно выбирать точно. */
function sliderToAmount(v) {
  const l = game.hand.legal();
  if (v <= 0) return l.minRaiseTo;
  if (v >= 1000) return l.maxRaiseTo;
  const x = l.minRaiseTo * (l.maxRaiseTo / l.minRaiseTo) ** (v / 1000);
  const step = x < 2000 ? 10 : 50;
  return Math.min(l.maxRaiseTo, Math.max(l.minRaiseTo, Math.round(x / step) * step));
}

function drawAmount() {
  const { hand } = game;
  const l = hand.legal();
  const a = sizing.amount;
  const ok = !hand.whyIllegal({ type: 'raise', amount: a });
  const slider = $('slider');
  if (sizing.from !== 'slider') {
    slider.value = l.maxRaiseTo === l.minRaiseTo ? 1000
      : Math.round(1000 * clamp01(Math.log(Math.max(a, 1) / l.minRaiseTo) / Math.log(l.maxRaiseTo / l.minRaiseTo)));
  }
  slider.disabled = l.maxRaiseTo === l.minRaiseTo;
  slider.setAttribute('aria-valuetext', `${a} фишек`);
  if (sizing.from !== 'field') $('amount').value = String(a);
  $('amount').setAttribute('aria-invalid', String(!ok));
  document.querySelectorAll('[data-preset]').forEach((b) => b.setAttribute('aria-pressed', String(presetAmount(b.dataset.preset) === a)));
  $('do-raise').disabled = !ok;
  const word = a === l.maxRaiseTo ? 'Олл-ин' : hand.street > 0 && hand.currentBet === 0 ? 'Ставка' : 'Рейз до';
  $('do-raise').replaceChildren(el('small', {}, ok ? word : `От ${chips(l.minRaiseTo)} до`), chips(ok ? a : l.maxRaiseTo));
}

function bindGame() {
  $('do-fold').onclick = () => heroAct({ type: 'fold' });
  $('do-call').onclick = () => heroAct({ type: game.hand.legal()?.canCheck ? 'check' : 'call' });
  $('do-raise').onclick = () => heroAct({ type: 'raise', amount: sizing.amount });
  $('do-skip').onclick = () => { game.skip = true; $('do-skip').disabled = true; };
  $('do-next').onclick = () => newHand();
  $('do-review').onclick = () => { showTab('hands'); setSource('game'); openReplay(app.hands.find((r) => handKey(r) === game.key) ?? app.hands[app.hands.length - 1]); };
  document.querySelectorAll('[data-preset]').forEach((b) => {
    b.onclick = () => { setAmount(presetAmount(b.dataset.preset)); drawAmount(); };
  });
  $('slider').oninput = (e) => { setAmount(sliderToAmount(Number(e.target.value)), 'slider'); drawAmount(); };
  $('amount').oninput = (e) => {
    const digits = e.target.value.replace(/\D/g, '').slice(0, 7);
    if (digits !== e.target.value) e.target.value = digits;
    setAmount(digits ? Number(digits) : NaN, 'field');
    drawAmount();
  };
  $('amount').onfocus = (e) => e.target.select();
  $('amount').onkeydown = (e) => { if (e.key === 'Enter' && !$('do-raise').disabled) $('do-raise').click(); };
}

// ---------- Настройки ----------

function openSettings() {
  const form = $('settings-form');
  const s = app.settings;
  const opts = [{ id: 'mix', name: 'Разные', about: 'Матчастый, Тайтовый и Коллер вместе. Только для шести мест.', available: true, simple: true }, ...BOTS];
  $('bot-options').replaceChildren(...opts.map((b) => el('label', { class: 'choice' },
    el('input', { type: 'radio', name: 'bot', value: b.id, disabled: !b.available }),
    el('span', {}, el('b', {}, b.name), b.simple && b.id !== 'mix' ? ' (простой бот)' : '', el('small', {}, b.about)))));
  form.elements.seats.value = String(s.seats);
  form.elements.speed.value = String(s.speed);
  form.elements.bot.value = s.bot;
  const sync = () => {
    const two = form.elements.seats.value === '2';
    const mix = form.querySelector('input[value="mix"]');
    mix.disabled = two;
    if (two && mix.checked) form.elements.bot.value = 'math';
  };
  form.querySelectorAll('input[name="seats"]').forEach((i) => { i.onchange = sync; });
  sync();
  $('settings').returnValue = 'cancel';
  $('settings').showModal();
}

function bindSettings() {
  $('settings').addEventListener('close', () => {
    if ($('settings').returnValue !== 'apply') return;
    const f = $('settings-form').elements;
    const next = cleanSettings({ seats: Number(f.seats.value), bot: f.bot.value, speed: Number(f.speed.value) });
    const reseat = next.seats !== app.settings.seats || next.bot !== app.settings.bot;
    app.settings = next;
    saveAll();
    if (reseat) {
      dismissBots();
      newHand({ instant: true });
    }
  });
  $('reset-score').onclick = () => {
    syncHistory();
    delete app.scores[scoreKey()];
    app.fresh = app.fresh.filter((f) => f.score !== scoreKey());
    if (game.before) game.before = scoreParts();
    saveAll();
    drawGame(game.revealed);
    toast('Счёт против этих соперников обнулён');
  };
}

// ---------- Матч ботов ----------

const match = { worker: null, running: false, last: null, stop: false, killer: 0, typed: false };

/** Случайный десятизначный номер набора карт для нового матча. */
function randomDeck() {
  const a = new Uint32Array(2);
  let deck;
  do {
    crypto.getRandomValues(a);
    deck = (a[0] & 1) * 2 ** 32 + a[1];
  } while (deck < 1e9);
  return deck;
}

/** Запускает матч в Worker из blob-адреса; если его запретили, считает на странице с паузами. */
function startMatch(config, onProgress, onDone, onFail) {
  const inPage = () => {
    match.worker = null;
    runMatch({ ...config, everyMs: 40, onProgress, shouldStop: () => match.stop, open: workerOpener() }).then(onDone, onFail);
  };
  const core = document.getElementById('core');
  // Боты с памятью считают каждый в своём Worker, а сам матч тогда ведёт страница.
  if (!core || ![config.a, config.b].every((id) => botById(id).stateless)) return inPage();
  let alive = false;
  try {
    const glue = `
      let stop = false;
      onmessage = (e) => {
        if (e.data === 'stop') { stop = true; return; }
        postMessage({ kind: 'alive' });
        runMatch({ ...e.data, onProgress: (p) => postMessage({ kind: 'progress', p }), shouldStop: () => stop })
          .then((r) => postMessage({ kind: 'done', r }), (x) => postMessage({ kind: 'fail', m: String(x && x.message || x) }));
      };`;
    const url = URL.createObjectURL(new Blob([core.textContent, glue], { type: 'text/javascript' }));
    const w = new Worker(url);
    match.worker = w;
    w.onmessage = (e) => {
      if (match.worker !== w) return;
      const d = e.data;
      if (d.kind === 'alive') { alive = true; URL.revokeObjectURL(url); }
      else if (d.kind === 'progress') onProgress(d.p);
      else {
        w.terminate();
        match.worker = null;
        if (d.kind === 'done') onDone(d.r);
        else onFail(new Error(d.m));
      }
    };
    w.onerror = (e) => {
      e.preventDefault();
      if (match.worker !== w) return;
      w.terminate();
      match.worker = null;
      if (alive) onFail(new Error(e.message || 'сбой фонового расчёта'));
      else inPage();
    };
    w.postMessage(config);
  } catch {
    inPage();
  }
}

function bindMatch() {
  for (const [id, value] of [['match-a', 'math'], ['match-b', 'tight']]) {
    $(id).append(...BOTS.map((b) => el('option', { value: b.id, disabled: !b.available },
      b.available ? b.name : `${b.name} (после этапа 4)`)));
    $(id).value = value;
  }
  $('match-seed').value = String(randomDeck());
  $('match-seed').oninput = () => { match.typed = true; };
  $('match-form').onsubmit = (e) => {
    e.preventDefault();
    if (match.running) return;
    const text = $('match-seed').value.trim();
    const problem = $('match-problem');
    problem.hidden = true;
    if (!/^\d{1,10}$/.test(text) || Number(text) > MAX_DECK) {
      problem.textContent = `Номер набора карт: целое число от 0 до ${MAX_DECK}.`;
      problem.hidden = false;
      $('match-seed').focus();
      return;
    }
    Object.assign(match, { running: true, last: null, stop: false });
    setMatchButtons();
    $('match-progress').hidden = false;
    $('match-result').hidden = true;
    drawProgress({ hands: 0, totalPairs: 1, pairs: 0, ms: 0 });
    const config = { a: $('match-a').value, b: $('match-b').value, hands: Number($('match-hands').value), seed: Number(text) };
    startMatch(config, (p) => { match.last = p; drawProgress(p); drawMatch(p); }, endMatch, (err) => {
      match.running = false;
      setMatchButtons();
      problem.textContent = `Матч прервался: ${err.message}. Начните его ещё раз.`;
      problem.hidden = false;
    });
  };
  $('match-stop').onclick = () => {
    match.stop = true;
    $('match-stop').disabled = true;
    const w = match.worker;
    if (!w) return;
    w.postMessage('stop');
    // Если бот завис и не отвечает, расчёт обрывается принудительно.
    match.killer = setTimeout(() => {
      if (match.worker !== w) return;
      w.terminate();
      match.worker = null;
      if (match.last) endMatch({ ...match.last, stopped: true, finished: true, recent: [] });
      else {
        match.running = false;
        setMatchButtons();
        $('match-progress').hidden = true;
        $('match-problem').textContent = 'Бот завис и не отвечал, матч снят без результата.';
        $('match-problem').hidden = false;
      }
    }, 2000);
  };
}

function setMatchButtons() {
  $('match-start').disabled = match.running;
  $('match-stop').disabled = !match.running;
}

function endMatch(r) {
  clearTimeout(match.killer);
  match.running = false;
  setMatchButtons();
  // Следующему матчу новые карты, если номер не вписан вручную. Номер сыгранного остаётся в результате.
  if (!match.typed) $('match-seed').value = String(randomDeck());
  app.matchHands = r.recent || [];
  const { recent, ...rest } = r;
  app.matchResult = rest;
  drawProgress(r);
  drawMatch(r);
}

function drawProgress(p) {
  $('match-bar').style.width = `${(100 * p.pairs) / p.totalPairs}%`;
  $('match-count').textContent = p.hands
    ? `Сыграно ${chips(p.hands)} из ${chips(p.totalPairs * 2)}, ${chips((p.hands / p.ms) * 1000)} раздач в секунду` : 'Начинаем';
}

function matchVerdict(r) {
  const [a, b] = r.names;
  if (r.verdict === 'few') return `Мало раздач для вывода: нужно хотя бы ${chips(MIN_PAIRS * 2)}`;
  if (r.verdict === 'a') return `${a} сильнее`;
  if (r.verdict === 'b') return `${b} сильнее`;
  return 'Разница не доказана';
}

function drawMatch(r) {
  const box = $('match-result');
  box.hidden = false;
  const half = r.half ?? 0;
  const lo = r.bb100 - half, hi = r.bb100 + half;
  const reach = Math.max(Math.abs(lo), Math.abs(hi), 1) * 1.15;
  const at = (x) => 50 + (50 * x) / reach;
  const explain = r.verdict === 'few' ? ''
    : r.verdict === 'unproven' ? 'Интервал накрывает ноль, значит перевес мог получиться случайно. Сыграйте больше раздач.'
      : 'Интервал целиком по одну сторону от нуля, случайностью это почти не объяснить.';
  const interval = r.half === null ? 'пока не считается' : `от ${signed(lo)} до ${signed(hi)}`;
  box.replaceChildren(
    el('p', { class: 'verdict' }, r.finished ? matchVerdict(r) : 'Матч идёт, вывод будет в конце'),
    el('div', {
      class: 'range', role: 'img',
      'aria-label': `Результат бота A ${signed(r.bb100)} bb на 100 раздач, 95% интервал ${interval}`,
    },
    el('span', { class: 'end', style: 'left:12px' }, `${r.names[1]} сильнее`),
    el('span', { class: 'end', style: 'right:12px' }, `${r.names[0]} сильнее`),
    el('i', { class: 'zero' }),
    el('i', { class: 'span', style: `left:${at(lo)}%;width:${at(hi) - at(lo)}%` }),
    el('i', { class: 'dot', style: `left:${at(r.bb100)}%` })),
    el('dl', { class: 'facts num' },
      el('dt', {}, `${r.names[0]}, bb/100`), el('dd', {}, signed(r.bb100)),
      el('dt', {}, '95% интервал'), el('dd', {}, interval),
      el('dt', {}, 'Раздач'), el('dd', {}, `${chips(r.hands)} (${chips(r.pairs)} ${plural(r.pairs, 'расклад', 'расклада', 'раскладов')} дважды)`),
      el('dt', {}, 'Сбоев бота A и B'), el('dd', {}, `${r.errors[0]} и ${r.errors[1]}`),
      el('dt', {}, 'Набор карт'), el('dd', {}, `№ ${r.seed}`)),
    ...(r.finished ? [
      el('p', {}, (r.stopped ? 'Матч остановлен раньше времени. ' : '') + explain),
      app.matchHands.length ? el('div', {}, el('button', {
        class: 'btn', type: 'button', onclick: () => { showTab('hands'); setSource('match'); },
      }, `Посмотреть последние ${chips(app.matchHands.length)}`)) : null,
    ].filter(Boolean) : []));
}

// ---------- Журнал раздач ----------

const review = { source: 'game', record: null, step: 0, drawn: null };
const currentList = () => (review.source === 'game' ? app.hands : app.matchHands);
/** Раздачи для списка: текущая появляется, только когда на столе открыты все её карты. */
const shownList = () => currentList().filter((r) => review.source !== 'game' || game.revealed || !game.hand || handKey(r) !== game.key);

function setSource(source) {
  review.source = source;
  document.querySelector(`input[name="source"][value="${source}"]`).checked = true;
  closeReplay();
}

function drawList() {
  const list = shownList();
  $('copy-all').disabled = !list.length;
  $('hands-hint').textContent = !list.length
    ? (review.source === 'game' ? 'Здесь появятся ваши раздачи. Доиграйте первую на вкладке «Игра».' : 'Здесь появятся последние раздачи матча. Запустите его на вкладке «Матч ботов».')
    : review.source === 'game' ? `Последние ${chips(list.length)}, новые сверху. Нажмите на раздачу, чтобы разобрать её по ходам.`
      : `Последние ${chips(list.length)} раздач матча. Соседние пары сыграны одними картами.`;
  $('hands').replaceChildren(...[...list].reverse().map((r) => {
    const hero = r.hero ?? r.names.length - 1;
    const net = r.final[hero] - r.start[hero];
    const hand = replayRecord(r);
    const errors = r.acts.filter((a) => a.e).length;
    const how = hand.showdown ? 'вскрытие' : ['до флопа', 'на флопе', 'на тёрне', 'на ривере'][hand.street];
    return el('li', {}, el('button', {
      type: 'button', 'aria-current': review.record === r ? 'true' : null, onclick: () => openReplay(r),
    },
    el('span', { class: 'cards' }, cardsFromText(r.holes[hero]).map((c) => cardNode(cardToText(c), 'row'))),
    el('span', { class: 'what num' }, `№ ${r.id}${r.hero === null ? ', ' + r.names[hero] : ''}`, el('br'),
      `${positionOf(hero, hand.button, hand.n)}, `, r.names.length === 2 ? 'один на один, ' : 'шесть мест, ', how,
      errors ? el('span', { class: 'err' }, `, сбоев бота: ${errors}`) : null),
    el('span', { class: 'res num' }, `${signed(inBb(net))} bb`)));
  }));
}

function openReplay(record) {
  if (!record) return;
  review.record = record;
  review.step = 0;
  review.drawn = null;
  const icons = {
    first: 'M4 4h2.5v12H4zM16 4v12L7.5 10z', prev: 'M15 3.5v13L5 10z', next: 'M5 3.5v13L15 10z', last: 'M13.5 4H16v12h-2.5zM4 4v12l8.5-6z',
  };
  const go = (label, path, to) => el('button', { class: 'btn', type: 'button', 'aria-label': label, 'data-go': label, onclick: () => setStep(to()) }, icon(path));
  const root = $('replay');
  root.hidden = false;
  root.replaceChildren(el('div', { class: 'play' },
    el('div', { class: 'stage' }, el('div', { class: 'table', id: 'replay-table' })),
    el('section', { class: 'panel', 'aria-label': 'Разбор раздачи' }, el('div', { class: 'inner' },
      el('div', { class: 'steps' },
        go('В начало', icons.first, () => 0), go('Ход назад', icons.prev, () => review.step - 1),
        el('p', { class: 'num', id: 'step-text' }),
        go('Ход вперёд', icons.next, () => review.step + 1), go('В конец', icons.last, () => record.acts.length)),
      el('div', { class: 'decision', id: 'decision', 'aria-live': 'polite' })))));
  if (window.innerWidth < 900) $('hands-list').hidden = true;
  drawList();
  setStep(0);
}

function closeReplay() {
  review.record = null;
  $('replay').hidden = true;
  $('hands-list').hidden = false;
  drawList();
}

function setStep(step) {
  const r = review.record;
  const total = r.acts.length;
  review.step = Math.min(total, Math.max(0, step));
  const k = review.step;
  const hand = replayRecord(r, k);
  const bottom = r.hero ?? r.names.length - 1;
  const last = k > 0 ? hand.log[k - 1] : null;
  drawTable($('replay-table'), {
    hand, names: r.names, bottom, key: r, open: () => true, result: hand.over,
    resultText: hand.over ? winnersLine(hand, r.names, r.hero ?? -1) : '',
    turn: hand.over ? -1 : hand.actor,
    corner: [
      el('div', { class: 'corner left num' }, el('div', {}, 'Раздача'), el('strong', {}, `№ ${r.id}`)),
      el('div', { class: 'corner right' }, el('button', { class: 'btn', type: 'button', onclick: () => copyText(recordToPhh(r), 'Раздача скопирована') }, 'Скопировать')),
    ],
  }, review.drawn);
  review.drawn = { key: r, boardLen: hand.boardLength };
  $('step-text').textContent = `Ход ${k} из ${total}`;
  document.querySelectorAll('[data-go]').forEach((b) => {
    b.disabled = /назад|начало/.test(b.dataset.go) ? k === 0 : k === total;
  });

  const box = $('decision');
  const parts = [];
  if (!last) {
    parts.push(el('strong', {}, 'Карты розданы, блайнды поставлены'),
      el('p', { class: 'hint' }, 'Открыты карты всех игроков. Во время раздачи боты их не видели.'));
  } else {
    const act = r.acts[k - 1];
    parts.push(el('strong', { class: 'num' }, `${withPos(hand, r.names, last.seat)}: ${logText(hand.log, k - 1)}`));
    if (act.e) parts.push(el('p', { style: 'color:#9c1624;font-weight:600' }, `Сбой бота: ${act.e}`));
    if (act.n) parts.push(el('p', {}, act.n));
    if (Array.isArray(act.p)) {
      const opened = last.street === 0 || hand.log.slice(0, k - 1).some((x) => x.street === last.street && x.type === 'raise');
      const raiseWord = opened ? 'рейз до' : 'ставка';
      for (const [name, v] of act.p) {
        const chosen = act.p.length > 1 && (name === act.t || (act.t === 'raise' && name === `raise ${act.a}`));
        parts.push(el('div', { class: 'prob num' + (chosen ? ' chosen' : '') }, el('span', {}, probName(name, raiseWord)),
          el('span', { class: 'bar' }, el('i', { style: `width:${clamp01(v) * 100}%` })), el('span', {}, `${Math.round(v * 100)}%`)));
      }
    }
    if (hand.over) parts.push(el('p', {}, outcomeText(hand, r.names, r.hero ?? -1)));
  }
  parts.push(el('div', { class: 'row2 back', style: 'margin-top:auto' }, el('button', { class: 'btn quiet', type: 'button', onclick: closeReplay }, 'К списку раздач')));
  box.replaceChildren(...parts);
}

function probName(name, raiseWord) {
  const m = /^raise\s+(\d+)$/.exec(name);
  if (m) return `${raiseWord} ${chips(Number(m[1]))}`;
  return ACT_WORDS[name] || name;
}

function bindHands() {
  document.querySelectorAll('input[name="source"]').forEach((i) => { i.onchange = () => setSource(i.value); });
  $('copy-all').onclick = () => {
    const list = shownList();
    copyText(recordsToPhhs(list), `Скопировано: ${handsWord(list.length)}`);
  };
}

// ---------- Вкладки, сохранение, запуск ----------

function showTab(tab) {
  app.tab = tab;
  for (const t of ['game', 'match', 'hands']) {
    $('tab-' + t).setAttribute('aria-selected', String(t === tab));
    $('tab-' + t).tabIndex = t === tab ? 0 : -1;
    $('view-' + t).hidden = t !== tab;
  }
  if (tab === 'hands') drawList();
}

function bindTabs() {
  const tabs = ['game', 'match', 'hands'];
  tabs.forEach((t, i) => {
    $('tab-' + t).onclick = () => { if (t === 'hands' && window.innerWidth < 900) closeReplay(); showTab(t); };
    $('tab-' + t).onkeydown = (e) => {
      const d = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? 2 : 0;
      if (!d) return;
      const next = tabs[(i + d) % 3];
      showTab(next);
      $('tab-' + next).focus();
    };
  });
}

/** Текущая раздача вместе с составом соперников, чтобы её можно было доиграть. */
function currentGame() {
  return game.hand && {
    key: scoreKey(), button: game.button, done: game.done, revealed: game.revealed,
    record: recordHand(game.hand, { names: game.names, hero: game.heroSeat, extras: game.extras }),
  };
}

/** Всё нужное, чтобы продолжить после перезагрузки страницы, включая незаконченную раздачу. */
function snapshot() {
  return {
    v: 1, tab: app.tab, settings: app.settings, scores: app.scores, nextId: app.nextId,
    counted: app.counted, fresh: app.fresh, hands: app.hands.slice(-STORE_HANDS), matchHands: app.matchHands, matchResult: app.matchResult, game: currentGame(),
  };
}

async function restoreGame(g) {
  const { seats } = app.settings;
  const r = g.record;
  if (!r || r.start.length !== seats || !(g.button >= 0 && g.button < seats)) throw new Error('нет раздачи');
  if (g.key !== undefined && g.key !== scoreKey()) throw new Error('раздача с другими соперниками');
  const hand = replayRecord(r);
  const token = ++game.token;
  game.bots = seatBots();
  game.button = g.button;
  setHand(hand, r.acts.map((a) => (a.p || a.n || a.e ? { probs: a.p, note: a.n, error: a.e } : null)));
  game.done = !!g.done;
  saveAll();
  await pump(token);
}

async function start(saved) {
  if (game.started) return;
  game.started = true;
  const s = saved && saved.v === 1 ? saved : null;
  app.settings = cleanSettings(s ? s.settings : store.read('pz-settings', null));
  const kept = s || store.read('pz-history', null);
  loadHistory(kept);
  if (s) {
    app.fresh = Array.isArray(s.fresh) ? s.fresh : [];
    app.matchHands = (s.matchHands || []).filter(validRecord);
    app.matchResult = s.matchResult || null;
  }
  bindTabs();
  bindGame();
  bindSettings();
  bindMatch();
  bindHands();
  window.addEventListener('storage', onOtherTab);
  if (app.matchResult) {
    try { drawMatch(app.matchResult); } catch { $('match-result').hidden = true; }
  }
  showTab(s && ['game', 'match', 'hands'].includes(s.tab) ? s.tab : 'game');
  try {
    if (!kept || !kept.game) throw new Error('нет раздачи');
    if (!s && kept.game.done === true && kept.game.revealed !== false && kept.game.key === scoreKey() && kept.game.button >= 0 && kept.game.button < app.settings.seats) {
      // Прошлая раздача доиграна и уже в счёте: сдаём следующую, кнопка идёт дальше по кругу.
      game.bots = seatBots();
      game.button = kept.game.button;
      await newHand({ instant: true });
      return;
    }
    await restoreGame(kept.game);
  } catch {
    dismissBots();
    await newHand({ instant: true });
  }
}

window.claude?.hot?.snapshot?.(() => JSON.parse(JSON.stringify(snapshot())));
if (window.claude?.hot?.ready) window.claude.hot.ready(start);
else start(window.claude?.hot?.data ?? {});
