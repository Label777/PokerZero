// Проверка стола глазами игрока: собранный dist/index.html в jsdom, боты в worker_threads (без закрытия имён,
// отдельные среды проверяют isolation.mjs и browser.mjs). Нужен jsdom: npm install jsdom или папка в PZ_JSDOM.
// node test/play.mjs [раздач] [файл страницы]
import fs from 'node:fs';
import { createRequire } from 'node:module';
import { Worker as NodeWorker } from 'node:worker_threads';
import { webcrypto } from 'node:crypto';

const req = createRequire(process.env.PZ_JSDOM ? process.env.PZ_JSDOM.replace(/\/?$/, '/') : import.meta.url);
const { JSDOM } = req('jsdom');
const HANDS = Number(process.argv[2] || 150);
const file = process.argv[3] || new URL('../dist/index.html', import.meta.url).pathname;
const html = fs.readFileSync(file, 'utf8');
const errors = [];
const blobs = new Map();
const prelude = `const { parentPort } = require('node:worker_threads');
globalThis.self = globalThis; globalThis.postMessage = (m) => parentPort.postMessage(m);
for (const n of Object.getOwnPropertyNames(globalThis)) { try { void globalThis[n]; } catch {} }
parentPort.on('message', (m) => globalThis.onmessage && globalThis.onmessage({ data: m }));\n`;
const workers = new Set();
let opened = 0;

function makeDom(storage) {
  const dom = new JSDOM(html, {
    url: 'http://localhost/', runScripts: 'dangerously', pretendToBeVisual: true,
    beforeParse(w) {
      if (storage) for (const [k, v] of Object.entries(storage)) w.localStorage.setItem(k, v);
      Object.defineProperty(w, 'crypto', { value: webcrypto });
      w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
      w.HTMLDialogElement.prototype.showModal = function () { this.open = true; };
      w.HTMLDialogElement.prototype.close = function () { this.open = false; this.dispatchEvent(new w.Event('close')); };
      { const B = w.Blob; w.Blob = class extends B { constructor(p, o) { super(p, o); this.parts = p; } text() { return Promise.resolve(this.parts.join('')); } }; }
      w.URL.createObjectURL = (blob) => { const id = 'blob:' + blobs.size; blobs.set(id, blob); return id; };
      w.Worker = class {
        constructor(url) {
          this.onmessage = null; this.onerror = null;
          const queue = [];
          this.ready = blobs.get(url).text().then((code) => {
            const nw = new NodeWorker(prelude + code, { eval: true });
            workers.add(nw); opened++;
            nw.on('message', (data) => this.onmessage?.({ data }));
            nw.on('error', (e) => this.onerror?.({ message: e.message, preventDefault() {} }));
            this.nw = nw; queue.forEach((m) => nw.postMessage(m));
          });
          this.queue = queue;
        }
        postMessage(m) { if (this.nw) this.nw.postMessage(m); else this.queue.push(m); }
        terminate() { this.ready.then(() => { this.nw.terminate(); workers.delete(this.nw); }); }
      };
      w.console.error = (...a) => errors.push(a.join(' '));
      w.addEventListener('error', (e) => errors.push(String(e.error?.stack || e.message)));
      w.addEventListener('unhandledrejection', (e) => errors.push('rejection: ' + String(e.reason?.stack || e.reason)));
    },
  });
  dom.virtualConsole?.on?.('jsdomError', (e) => errors.push(String(e.stack || e)));
  return dom;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const check = (ok, what) => { console.log((ok ? '  ок  ' : '  ОШИБКА  ') + what); if (!ok) process.exitCode = 1; };

async function waitFor(fn, ms = 20000) {
  const t = Date.now();
  while (Date.now() - t < ms) { const v = fn(); if (v) return v; await sleep(5); }
  throw new Error("не дождались: status=" + doc.getElementById("status").textContent + " after=" + shown("after") + " moves=" + shown("moves") + " errors=" + errors.slice(0,3).join(" | "));
}

const settings = JSON.stringify({ seats: 6, bot: 'mix', speed: 0 });
let dom = makeDom({ 'pz-settings': settings });
let doc = dom.window.document;
const $ = (id) => doc.getElementById(id);
const shown = (id) => !$(id).hidden && !$(id).closest('[hidden]');

let played = 0, moves = 0, raises = 0, folds = 0;
const statuses = new Set();
let rnd = 12345;
const next = () => ((rnd = (rnd * 1103515245 + 12345) % 2147483648) / 2147483648);

while (played < HANDS) {
  const state = await waitFor(() => (shown('after') ? 'after' : shown('moves') && !$('do-call').disabled ? 'move' : null));
  if (state === 'after') {
    played++;
    $('do-next').click();
    await waitFor(() => !shown('after'));
    continue;
  }
  statuses.add($('status').textContent.split(',')[0]);
  const r = next();
  const btn = r < 0.2 && !$('do-fold').disabled && !$('do-fold').hidden ? 'do-fold'
    : r < 0.35 && !$('do-raise').disabled && !$('do-raise').hidden ? 'do-raise' : 'do-call';
  if (btn === 'do-raise') raises++; if (btn === 'do-fold') folds++;
  const before = $('side-log').querySelectorAll('li').length;
  $(btn).click(); moves++;
  await waitFor(() => $('side-log').querySelectorAll('li').length > before || shown('after'));
}

const hist = JSON.parse(dom.window.localStorage.getItem('pz-history'));
const score = hist.scores['6:mix'];
console.log(`Сыграно ${played} раздач, ходов игрока ${moves} (рейзов ${raises}, пасов ${folds})`);
check(score && score.n === played, `счёт: ${score?.n} раздач в счёте из ${played}`);
check(opened >= 5, `боты в отдельных средах: открыто ${opened}`);
check(hist.hands.length === Math.min(played, 60), `журнал между визитами: ${hist.hands.length} записей из ${played}`);
check([...statuses].every((s) => /^(BTN|SB|BB|UTG|HJ|CO)$/.test(s)), `позиции в строке хода: ${[...statuses].join(' ')}`);
// Подписи SB и BB стоят у тех, кто поставил 50 и 100: смотрим раздачу, где игрок на UTG ходит первым.
{
  let seen = '';
  for (let i = 0; i < 12 && !seen; i++) {
    if (shown('after')) { played++; $('do-next').click(); }
    await waitFor(() => (shown('moves') && !$('do-call').disabled) || shown('after'));
    if (shown('moves') && $('status').textContent.startsWith('UTG') && $('side-log').querySelector('.hint')) {
      const blind = (pos) => {
        const seat = [...$('game-table').querySelectorAll('.seat')].find((x) => x.querySelector('.pos')?.textContent === pos);
        const n = [...seat.classList].find((c) => /^p\d$/.test(c)).slice(1);
        return $('game-table').querySelector(`.b${n} b`)?.textContent.replace(/\D/g, '');
      };
      seen = `SB ${blind('SB')}, BB ${blind('BB')}`;
    } else if (shown('moves')) {
      const n = $('side-log').querySelectorAll('li').length;
      $('do-fold').disabled ? $('do-call').click() : $('do-fold').click();
      await waitFor(() => $('side-log').querySelectorAll('li').length > n || shown('after'));
    }
  }
  check(seen === 'SB 50, BB 100', `блайнды у подписей SB и BB: ${seen || 'раздача на UTG не попалась'}`);
}
const logItems = $('side-log').querySelectorAll('li').length;
check(logItems > 0, `ход раздачи справа: ${logItems} строк`);

// Вкладка «Раздачи»: столько же строк, сколько записей.
$('tab-hands').click();
await sleep(50);
const rows = $('hands').querySelectorAll('li').length;
check(rows === played, `вкладка «Раздачи»: ${rows} строк из ${played}`);
$('hands').querySelector('button').click();
await sleep(50);
check(!$('replay').hidden, 'разбор раздачи открывается');
$('tab-game').click();

// Перезагрузка посреди раздачи: та же раздача и тот же счёт.
await waitFor(() => (shown('moves') && !$('do-call').disabled) || shown('after'));
if (shown('after')) { $('do-next').click(); await waitFor(() => shown('moves') && !$('do-call').disabled); }
const mine = [...$('game-table').querySelectorAll('.p0 .card')].map((c) => c.getAttribute('aria-label')).join(' ');
const saved = { 'pz-settings': dom.window.localStorage.getItem('pz-settings'), 'pz-history': dom.window.localStorage.getItem('pz-history') };
dom.window.close();
dom = makeDom(saved); doc = dom.window.document;
await waitFor(() => (shown('moves') && !$('do-call').disabled) || shown('after'));
const mine2 = [...$('game-table').querySelectorAll('.p0 .card')].map((c) => c.getAttribute('aria-label')).join(' ');
check(mine && mine === mine2, `после перезагрузки те же карты: ${mine2}`);
const hist2 = JSON.parse(dom.window.localStorage.getItem('pz-history'));
check(hist2.scores['6:mix'].n === played, 'после перезагрузки счёт тот же');

// Олл-ин с открытием карт по одной: пока карты не открыты, раздачи нет на вкладке «Раздачи».
{
  const set = JSON.parse(dom.window.localStorage.getItem('pz-settings'));
  const keep = { 'pz-settings': JSON.stringify({ ...set, speed: 450 }), 'pz-history': dom.window.localStorage.getItem('pz-history') };
  dom.window.close();
  dom = makeDom(keep); doc = dom.window.document;
  let early = 0, tries = 0, hidden = 0, later = 0;
  while (early < 3 && tries < 60) {
    tries++;
    const state = await waitFor(() => (shown('after') ? 'after' : shown('moves') && !$('do-call').disabled ? 'move' : null), 60000);
    if (state === 'after') { $('do-next').click(); await waitFor(() => !shown('after'), 60000); continue; }
    if (!$('do-raise').hidden && !$('do-raise').disabled) { doc.querySelector('[data-preset="max"]').click(); $('do-raise').click(); }
    else $('do-call').click();
    // Ждём, пока раздача закончится и начнут открываться карты.
    const t = Date.now();
    while (Date.now() - t < 30000 && !$('status').textContent.startsWith('Открываем') && !shown('after') && !(shown('moves') && !$('do-call').disabled)) await sleep(5);
    if (!$('status').textContent.startsWith('Открываем')) continue;
    early++;
    $('tab-hands').click(); await sleep(20);
    const listed = $('hands').querySelectorAll('li').length;
    const mineKey = [...$('game-table').querySelectorAll('.p0 .card')].map((c) => c.getAttribute('aria-label')).join(' ');
    const top = $('hands').querySelector('li .cards');
    const topCards = top ? [...top.querySelectorAll('.card')].map((c) => c.getAttribute('aria-label')).join(' ') : '';
    if (topCards !== mineKey) hidden++;
    await waitFor(() => $('hands').querySelectorAll('li').length === listed + 1, 30000).then(() => later++, () => {});
    $('tab-game').click();
  }
  check(early > 0 && hidden === early, `олл-ин: пока открываются карты, раздача скрыта в списке (${hidden} из ${early})`);
  check(later === early, `олл-ин: после открытия карт раздача появляется в списке (${later} из ${early})`);
}

check(errors.length === 0, `ошибок страницы: ${errors.length}${errors.length ? '\n' + errors.slice(0, 5).join('\n') : ''}`);
dom.window.close();
for (const w of workers) w.terminate();
setTimeout(() => process.exit(process.exitCode || 0), 200);
