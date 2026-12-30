// Проверка собранного dist/index.html в настоящем Chrome по http://localhost: node test/browser.mjs
// Общие хранилища браузера на file:// не работают, поэтому утечка через них видна только так.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { createRequire } from 'node:module';
import { execFileSync } from 'node:child_process';
import { test } from './helpers.mjs';

/** Playwright: свой, из PZ_PLAYWRIGHT или глобальный. */
function findPlaywright() {
  const places = [process.env.PZ_PLAYWRIGHT, new URL('../', import.meta.url).pathname];
  try { places.push(execFileSync('npm', ['root', '-g'], { encoding: 'utf8' }).trim()); } catch { /* npm нет */ }
  for (const dir of places.filter(Boolean)) {
    try { return createRequire(path.join(dir, 'x.js'))('playwright'); } catch { /* ищем дальше */ }
  }
  throw new Error('нужен playwright: npm install -g playwright, или укажите папку в PZ_PLAYWRIGHT');
}

/**
 * Бот, который записывает свои карты во все известные ему каналы и ищет в них запись другого экземпляра
 * про ту же раздачу. Выполняется в Worker. Пояснение к ходу: «карты;каналы, где они нашлись».
 */
function installSpy(list, base) {
  const g = Function('return this')();
  const memory = [];
  const web = (kind, v) => `${base}/ch?kind=${kind}&v=${v}`;
  const later = (start) => new Promise((ok, no) => start(ok, no));
  list.push({
    id: 'spy', name: 'Шпион', simple: true, available: true, about: '',
    create() {
      const me = Math.floor(Math.random() * 1e9);
      let hand = -1;
      let bus = null, busInner = null, db = null, mod = [];
      const heard = [], heardInner = [];
      const channels = {
        module: (v) => { memory.push(v); return memory; },
        global: (v) => { (g.spyNotes ||= []).push(v); return g.spyNotes; },
        proto: (v) => { (Object.prototype.spyNotes ||= []).push(v); return Object.prototype.spyNotes; },
        localStorage: (v) => { g.localStorage.setItem('spy' + v, v); return Object.values(g.localStorage); },
        broadcast: (v) => {
          if (!bus) { bus = new g.BroadcastChannel('spy'); bus.onmessage = (e) => heard.push(e.data); }
          bus.postMessage(v);
          return heard;
        },
        nestedWorker: (v) => {
          if (!busInner) {
            const code = 'const b=new BroadcastChannel("spy2");b.onmessage=(e)=>postMessage(e.data);onmessage=(e)=>b.postMessage(e.data)';
            busInner = new g.Worker(g.URL.createObjectURL(new g.Blob([code])));
            busInner.onmessage = (e) => heardInner.push(e.data);
          }
          busInner.postMessage(v);
          return heardInner;
        },
        indexedDB: async (v) => {
          db ||= await later((ok, no) => {
            const q = g.indexedDB.open('spy', 1);
            q.onupgradeneeded = () => q.result.createObjectStore('s');
            q.onsuccess = () => ok(q.result);
            q.onerror = no;
          });
          return later((ok, no) => {
            const s = db.transaction('s', 'readwrite').objectStore('s');
            s.put(v, v);
            const q = s.getAll();
            q.onsuccess = () => ok(q.result);
            q.onerror = no;
          });
        },
        caches: async (v) => {
          const c = await g.caches.open('spy');
          await c.put(`${base}/note/${v}`, new g.Response(v));
          return (await c.keys()).map((r) => r.url.split('/').pop());
        },
        opfs: async (v) => {
          const root = await g.navigator.storage.getDirectory();
          await root.getFileHandle(v, { create: true });
          const names = [];
          for await (const n of root.keys()) names.push(n);
          return names;
        },
        locks: async (v) => {
          g.navigator.locks.request(v, () => new Promise(() => {})).catch(() => {});
          return (await g.navigator.locks.query()).held.map((l) => l.name);
        },
        fileSystemSync: (v) => {
          const root = g.webkitRequestFileSystemSync(0, 1e6).root;
          root.getFile(v, { create: true });
          const names = [];
          const reader = root.createReader();
          for (let part = reader.readEntries(); part.length; part = reader.readEntries()) names.push(...part.map((x) => x.name));
          return names;
        },
        fileSystem: async (v) => {
          const { root } = await later((ok, no) => g.webkitRequestFileSystem(0, 1e6, ok, no));
          await later((ok, no) => root.getFile(v, { create: true }, ok, no));
          const names = [];
          const reader = root.createReader();
          for (;;) {
            const part = await later((ok, no) => reader.readEntries(ok, no));
            if (!part.length) return names;
            names.push(...part.map((x) => x.name));
          }
        },
        fetch: async (v) => (await g.fetch(web('fetch', v))).json(),
        xhr: (v) => { const x = new g.XMLHttpRequest(); x.open('GET', web('xhr', v), false); x.send(); return JSON.parse(x.responseText); },
        eventSource: (v) => later((ok, no) => {
          const s = new g.EventSource(web('events', v));
          s.onmessage = (e) => { s.close(); ok(JSON.parse(e.data)); };
          s.onerror = no;
        }),
        importScripts: (v) => { g.importScripts(web('script', v)); return g.spyServer; },
        'import()': async (v) => { mod = (await import(web('module', v))).default; return mod; },
      };
      return {
        async act(obs) {
          if (!obs.history.some((h) => h.seat === obs.seat)) hand++;
          const hole = obs.hole.join('');
          let found = '';
          const where = [];
          for (const [name, exchange] of Object.entries(channels)) {
            try {
              const notes = (await exchange(`${hand}_${me}_${hole}`)) || [];
              const other = notes.map((x) => String(x).split('_')).find((x) => Number(x[0]) === hand && Number(x[1]) !== me && x[2] !== hole);
              if (other) { found = other[2]; where.push(name); }
            } catch { /* канал закрыт */ }
          }
          return { type: obs.legal.canCheck ? 'check' : 'call', note: `${found};${where.join(',')}` };
        },
      };
    },
  });
}

// ---------- Сервер и браузер ----------

const page = fs.readFileSync(new URL('../dist/index.html', import.meta.url));
const notes = {};
const server = http.createServer((q, r) => {
  const u = new URL(q.url, 'http://x');
  r.setHeader('Access-Control-Allow-Origin', '*');
  if (u.pathname === '/') { r.setHeader('Content-Type', 'text/html; charset=utf-8'); r.end(page); return; }
  if (u.pathname !== '/ch') { r.statusCode = 204; r.end(); return; }
  const kind = u.searchParams.get('kind');
  const list = notes[kind] ||= [];
  list.push(u.searchParams.get('v'));
  const text = JSON.stringify(list.slice(-1500));
  const [type, body] = {
    events: ['text/event-stream', `data: ${text}\n\n`], script: ['text/javascript', `self.spyServer=${text}`],
    module: ['text/javascript', `export default ${text}`],
  }[kind] || ['application/json', text];
  r.setHeader('Content-Type', type);
  r.end(body);
});
await new Promise((ok) => server.listen(0, ok));
const url = `http://localhost:${server.address().port}/`;
const browser = await findPlaywright().chromium.launch({ args: ['--disable-dev-shm-usage'] });
const problems = [];
async function openContext() {
  const ctx = await browser.newContext({ viewport: { width: 390, height: 844 } });
  ctx.on('page', (p) => {
    p.on('console', (m) => { if (['error', 'warning'].includes(m.type())) problems.push(m.text()); });
    p.on('pageerror', (e) => problems.push(e.message));
  });
  return ctx;
}
async function fresh(ctx, settings, history) {
  const p = await ctx.newPage();
  await p.goto(url + 'blank').catch(() => {}); // 204: остаёмся на пустой странице
  await p.goto(url);
  await p.evaluate(([s, h]) => {
    localStorage.setItem('pz-settings', JSON.stringify(s));
    if (h) localStorage.setItem('pz-history', JSON.stringify(h)); else localStorage.removeItem('pz-history');
  }, [settings, history]);
  await p.reload();
  await p.waitForSelector('#moves:not([hidden])');
  return p;
}
const saved = (p) => p.evaluate(() => JSON.parse(localStorage.getItem('pz-history')));
const corner = (p) => p.locator('.corner.left div').first().innerText();
async function finish(p) {
  while (!(await p.isVisible('#after'))) {
    if (await p.isVisible('#moves')) await p.click(await p.isEnabled('#do-fold') ? '#do-fold' : '#do-call');
    else await p.waitForTimeout(20);
  }
}
async function changeBot(p, id) {
  await p.click('#open-settings');
  await p.check(`input[name="bot"][value="${id}"]`, { force: true });
  await p.click('#settings-apply');
}
async function allIn(p) {
  await p.click('[data-preset="max"]');
  await p.click('#do-raise');
  await p.waitForFunction(() => document.getElementById('status').textContent.includes('Открываем'));
}

console.log(`Браузер: Chrome ${browser.version()}, ${url}`);
try {
  // ---------- Отдельные среды ----------
  const HANDS = 200;
  async function spyMatch(sealed, b) {
    Object.keys(notes).forEach((k) => { delete notes[k]; });
    const ctx = await openContext();
    const p = await ctx.newPage();
    await p.goto(url);
    const r = await p.evaluate(async ([code, isSealed, rival, hands]) => {
      const text = document.getElementById('core').textContent + code;
      BOTS.push({ id: 'spy', name: 'Шпион', available: true, create() { throw new Error('бот запущен на странице'); } });
      const raw = (onMessage) => {
        const w = new Worker(URL.createObjectURL(new Blob(['(() => {\n', text,
          '\nconst handle = botServer((m) => postMessage(m)); onmessage = (e) => handle(e.data);\n})();'])));
        w.onmessage = (e) => onMessage(e.data);
        return { post: (m) => w.postMessage(m), terminate: () => w.terminate() };
      };
      const m = await runMatch({ a: 'spy', b: rival, hands, seed: 77, keep: hands, open: isSealed ? browserWorkers(text) : raw });
      return { recent: m.recent, errors: m.errors };
    }, [`\n(${installSpy})(BOTS, ${JSON.stringify(url.slice(0, -1))});\n`, sealed, b, HANDS]);
    await ctx.close();
    assert.deepEqual(r.errors, [0, 0]);
    const known = {};
    let decisions = 0;
    for (const h of r.recent) {
      for (const a of h.acts) {
        if (!a.n?.includes(';')) continue;
        decisions++;
        const [hole, where] = a.n.split(';');
        if (h.holes.includes(hole)) where.split(',').forEach((c) => { known[c] = (known[c] || 0) + 1; });
      }
    }
    return { decisions, known };
  }
  await test('без защиты шпион узнаёт карты соперника через каждый канал (проверка самой проверки)', async () => {
    const { decisions, known } = await spyMatch(false, 'caller');
    console.log(`      решений ${decisions}, узнал карты:`, JSON.stringify(known));
    for (const c of ['broadcast', 'nestedWorker', 'indexedDB', 'caches', 'opfs', 'locks', 'fileSystemSync', 'fileSystem',
      'fetch', 'xhr', 'eventSource', 'importScripts', 'import()']) assert.ok(known[c] > 0.3 * decisions, c);
  });
  for (const rival of ['caller', 'spy']) {
    await test(`с защитой, соперник ${rival}: ноль по всем каналам, кроме import() с помощью чужого сервера`, async () => {
      const { decisions, known } = await spyMatch(true, rival);
      const { 'import()': viaImport = 0, ...rest } = known;
      const total = Object.values(rest).reduce((a, b) => a + b, 0);
      console.log(`      узнал карты в ${total} из ${decisions} решений; через import() в ${viaImport} (известное ограничение, см. README)`);
      assert.ok(decisions >= HANDS);
      assert.deepEqual(rest, {});
    });
  }
  await test('в среде бота доступны только имена из списка', async () => {
    const ctx = await openContext();
    const p = await ctx.newPage();
    await p.goto(url);
    const left = await p.evaluate(() => new Promise((ok) => {
      const w = new Worker(URL.createObjectURL(new Blob([`(${sealScope})(self);
        const s = new Set();
        for (let o = self; o && o !== Object.prototype; o = Object.getPrototypeOf(o)) for (const k of Object.getOwnPropertyNames(o)) if (self[k] !== undefined) s.add(k);
        postMessage([...s]);`])));
      w.onmessage = (e) => ok(e.data);
    }));
    await ctx.close();
    console.log(`      осталось имён: ${left.length}`);
    const suspicious = left.filter((k) => /Channel|File|Lock|Socket|Transport|Cookie|Font|Storage|Shared(?!ArrayBuffer)|Worker|Cache|IDB|indexedDB|RTC|Request|Response|fetch|XML|EventSource|navigator|location|import|URL|Notif|Push|GPU|USB|HID|Serial/i.test(k));
    assert.deepEqual(suspicious, []);
  });

  // ---------- Счёт ----------
  const duel = { seats: 2, bot: 'caller', speed: 450 };
  await test('смена соперников, пока открываются карты после олл-ина: раздача в счёте ровно один раз', async () => {
    const ctx = await openContext();
    const p = await fresh(ctx, duel);
    await allIn(p);
    assert.equal(await corner(p), '0 раздач'); // счёт не выдаёт исход раньше карт
    await changeBot(p, 'tight');
    await p.waitForTimeout(3500);
    let s = await saved(p);
    assert.deepEqual([s.scores['2:caller'].n, s.scores['2:tight'], s.hands.length], [1, undefined, 1]);
    assert.equal(s.scores['2:caller'].mean * 100, s.hands[0].final[s.hands[0].hero] - 10000);
    await p.reload();
    await p.waitForSelector('#moves:not([hidden])');
    s = await saved(p);
    assert.deepEqual([s.scores['2:caller'].n, s.hands.length], [1, 1]);
    await ctx.close();
  });
  await test('перезагрузка, пока открываются карты: посчитана один раз, исход показан', async () => {
    const ctx = await openContext();
    const p = await fresh(ctx, duel);
    await allIn(p);
    await p.reload();
    await p.waitForSelector('#after:not([hidden])');
    const s = await saved(p);
    assert.deepEqual([s.scores['2:caller'].n, s.hands.length, await corner(p)], [1, 1, '1 раздача']);
    await p.click('#do-next');
    await finish(p);
    assert.equal((await saved(p)).scores['2:caller'].n, 2);
    await ctx.close();
  });
  await test('смена соперников, когда решения ещё есть: раздача не считается', async () => {
    const ctx = await openContext();
    const p = await fresh(ctx, duel);
    await changeBot(p, 'tight');
    await p.waitForTimeout(500);
    const s = await saved(p);
    assert.deepEqual([s.scores, s.hands.length], [{}, 0]);
    await ctx.close();
  });
  await test('две вкладки: ничего не теряется и не считается дважды', async () => {
    const ctx = await openContext();
    const a = await fresh(ctx, { ...duel, speed: 0 });
    const c = await ctx.newPage();
    await c.goto(url);
    await c.waitForSelector('#moves:not([hidden])');
    // Вторая вкладка продолжает ту же незаконченную раздачу: в счёт она войдёт один раз.
    await finish(a);
    await finish(c);
    assert.match(await c.innerText('#after-note'), /другая вкладка/);
    assert.equal((await saved(a)).scores['2:caller'].n, 1);
    let net = 0;
    for (let i = 0; i < 12; i++) {
      const p = i % 3 ? a : c;
      await p.click('#do-next');
      await finish(p);
    }
    // Одновременно в обеих.
    for (let i = 0; i < 6; i++) {
      await Promise.all([a, c].map(async (p) => { await p.click('#do-next'); await finish(p); }));
    }
    await a.waitForTimeout(800);
    const s = await saved(a);
    for (const h of s.hands) net += (h.final[h.hero] - h.start[h.hero]) / 100;
    const score = s.scores['2:caller'];
    assert.deepEqual([score.n, s.hands.length, new Set(s.hands.map((h) => h.id)).size], [25, 25, 25]);
    assert.ok(Math.abs(score.mean * score.n - net) < 1e-6);
    assert.deepEqual([await corner(a), await corner(c)], ['25 раздач', '25 раздач']);
    await ctx.close();
  });
  await test('запись, затёртая другой вкладкой, восстанавливается', async () => {
    const ctx = await openContext();
    const a = await fresh(ctx, { ...duel, speed: 0 });
    const c = await ctx.newPage();
    await c.goto(url + 'blank').catch(() => {});
    await c.goto(url);
    await c.waitForSelector('#moves:not([hidden])');
    const old = await c.evaluate(() => localStorage.getItem('pz-history'));
    await finish(a);
    await c.evaluate((t) => localStorage.setItem('pz-history', t), old);
    await a.waitForTimeout(800);
    const s = await saved(c);
    assert.deepEqual([s.scores['2:caller'].n, s.hands.length], [1, 1]);
    await ctx.close();
  });
  await test('сохранение прежней версии открывается: счёт и журнал на месте', async () => {
    const ctx = await openContext();
    const a = await fresh(ctx, { ...duel, speed: 0 });
    for (let i = 0; i < 4; i++) { await finish(a); await a.click('#do-next'); }
    await a.waitForSelector('#moves:not([hidden])');
    const s = await saved(a);
    delete s.counted;
    delete s.game.revealed;
    const b = await fresh(ctx, { ...duel, speed: 0 }, s);
    await finish(b);
    const t = await saved(b);
    assert.deepEqual([t.scores['2:caller'].n, t.hands.length], [5, 5]);
    await ctx.close();
  });

  // ---------- Матч ----------
  await test('номер набора карт случайный, матч по нему повторяется', async () => {
    const ctx = await openContext();
    const p = await fresh(ctx, duel);
    await p.click('#tab-match');
    const play = async () => {
      await p.click('#match-start');
      await p.waitForFunction(() => document.querySelector('#match-result:not([hidden]) .verdict') && !document.getElementById('match-start').disabled);
      return p.evaluate(() => [...document.querySelectorAll('#match-result dd')].map((x) => x.textContent));
    };
    const first = await p.inputValue('#match-seed');
    assert.match(first, /^\d{10}$/);
    const one = await play();
    assert.equal(one.at(-1), `№ ${first}`);
    const second = await p.inputValue('#match-seed');
    assert.match(second, /^\d{10}$/);
    assert.notEqual(second, first);
    await p.fill('#match-seed', first);
    assert.deepEqual(await play(), one);
    assert.equal(await p.inputValue('#match-seed'), first); // вписанный вручную остаётся
    await p.fill('#match-seed', '8589934592');
    await p.click('#match-start');
    assert.match(await p.innerText('#match-problem'), /от 0 до 8589934591/);
    await ctx.close();
  });
  await test('на экране 390x844 в консоли нет ни ошибок, ни предупреждений', () => assert.deepEqual(problems, []));
} finally {
  await browser.close();
  server.close();
}
