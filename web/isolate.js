// Отдельная среда для бота: свой Worker на каждое место. У такого бота нет общей памяти ни с соперником,
// ни с самим собой в повторном розыгрыше того же расклада, а зависший расчёт можно оборвать.
import { makeRng, unitRandom } from './engine.js';
import { botById } from './bots.js';

const START_MS = 30000; // сколько ждать запуска бота, например загрузки WASM

/**
 * Выполняется в Worker до кода ботов: оставляет только имена из списка, остальное закрывает. Список разрешённых,
 * а не запрещённых: новое хранилище или канал связи в следующей версии браузера останется закрытым сам.
 * Вставляется в текст Worker как есть, поэтому не должна ссылаться ни на что снаружи.
 * import() это не имя, а часть языка, отсюда его не убрать (см. README).
 */
export function sealScope(scope) {
  const allowed = new Set(`
    Object Function Array Number Boolean String Symbol Date Promise RegExp Math JSON Intl Temporal BigInt Reflect Proxy
    Error AggregateError EvalError RangeError ReferenceError SyntaxError TypeError URIError SuppressedError
    Map Set WeakMap WeakSet WeakRef FinalizationRegistry Iterator DisposableStack AsyncDisposableStack
    ArrayBuffer SharedArrayBuffer Atomics DataView Int8Array Uint8Array Uint8ClampedArray Int16Array Uint16Array
    Int32Array Uint32Array BigInt64Array BigUint64Array Float16Array Float32Array Float64Array
    Infinity NaN undefined globalThis parseInt parseFloat isFinite isNaN eval escape unescape
    encodeURI encodeURIComponent decodeURI decodeURIComponent
    WebAssembly TextEncoder TextDecoder atob btoa structuredClone crypto performance console
    self postMessage onmessage onmessageerror onerror onunhandledrejection onrejectionhandled
    addEventListener removeEventListener dispatchEvent Event EventTarget MessageEvent ErrorEvent DOMException
    setTimeout clearTimeout setInterval clearInterval queueMicrotask reportError
    isSecureContext crossOriginIsolated constructor`.trim().split(/\s+/));
  const closed = new Set();
  for (let o = scope; o && o !== Object.prototype; o = Object.getPrototypeOf(o)) {
    for (const name of Object.getOwnPropertyNames(o)) {
      if (allowed.has(name)) continue;
      closed.add(name);
      if (Object.getOwnPropertyDescriptor(o, name).configurable) delete o[name];
    }
  }
  for (const name of closed) {
    try { Object.defineProperty(scope, name, { value: undefined, configurable: false }); } catch { /* уже закрыто */ }
  }
}

/** Сторона Worker: принимает create и act, отвечает ready, failed или answer. */
export function botServer(send) {
  let bot = null;
  const text = (e) => String((e && e.message) || e).slice(0, 200);
  send({ kind: 'alive' });
  return async (m) => {
    if (m.kind === 'create') {
      try {
        const random = unitRandom(makeRng(m.seed, m.stream));
        bot = await botById(m.id).create({ ...m.options, random, seats: m.seats });
        send({ kind: 'ready' });
      } catch (e) { send({ kind: 'failed', error: text(e) }); }
      return;
    }
    try {
      const a = await bot.act(m.obs);
      const answer = a && typeof a === 'object' ? { type: a.type, amount: a.amount, probs: a.probs, note: a.note } : null;
      send({ kind: 'answer', n: m.n, answer });
    } catch (e) { send({ kind: 'answer', n: m.n, error: text(e) }); }
  };
}

/**
 * Возвращает функцию, открывающую Worker браузера из текста core.
 * Открытая среда: { post, terminate }, события приходят в onMessage и onError.
 */
export function browserWorkers(coreText) {
  let url = '';
  return (onMessage, onError) => {
    if (!url) {
      // Код завёрнут в функцию: иначе его собственные имена попали бы в общую область и закрылись вместе с остальными.
      url = URL.createObjectURL(new Blob([`(${sealScope})(self);\n(() => {\n`, coreText,
        '\nconst handle = botServer((m) => postMessage(m)); onmessage = (e) => handle(e.data);\n})();'], { type: 'text/javascript' }));
    }
    const w = new Worker(url);
    w.onmessage = (e) => onMessage(e.data);
    w.onerror = (e) => { e.preventDefault(); onError(new Error(e.message || 'сбой отдельной среды')); };
    return { post: (m) => w.postMessage(m), terminate: () => w.terminate() };
  };
}

/** Бот в отдельной среде. Снаружи такой же, как обычный: act(obs). */
export class IsolatedBot {
  #open;
  #spec;
  #env = null;
  #pending = null;
  #n = 0;
  #starts = 0;
  #closed = false;

  constructor(open, spec) {
    this.#open = open;
    this.#spec = spec;
    this.#start();
  }

  #start() {
    const stream = this.#spec.stream + 10000 * this.#starts++;
    let env = null;
    let started = false;
    this.ready = new Promise((resolve, reject) => {
      const timers = [];
      const settle = (fn, value) => { timers.forEach(clearTimeout); started = true; fn(value); };
      const fail = (error) => {
        if (!started) { settle(reject, error); return; }
        if (env !== this.#env) return; // среда уже заменена
        // Среда упала посреди игры: ход пропадает, для следующего запускаем новую.
        this.#pending?.reject(error);
        this.restart();
      };
      const late = (ms) => setTimeout(() => fail(new Error('отдельная среда не запустилась вовремя')), ms);
      timers.push(late(START_MS));
      const alive = late(this.#spec.aliveMs ?? START_MS);
      timers.push(alive);
      try {
        env = this.#open((m) => {
          if (m.kind === 'alive') clearTimeout(alive);
          else if (m.kind === 'ready') settle(resolve);
          else if (m.kind === 'failed') fail(new Error('не запустился: ' + m.error));
          else if (m.kind === 'answer' && this.#pending && m.n === this.#pending.n) {
            const p = this.#pending;
            this.#pending = null;
            if (m.error) p.reject(new Error(m.error));
            else p.resolve(m.answer);
          }
        }, fail);
        const { id, seed, seats, options } = this.#spec;
        env.post({ kind: 'create', id, seed, stream, seats, options });
      } catch (e) { fail(e); }
    });
    this.ready.catch(() => {}); // ошибку получит тот, кто ждёт ready или act
    this.#env = env;
  }

  async act(obs) {
    await this.ready;
    return new Promise((resolve, reject) => {
      this.#pending = { n: ++this.#n, resolve, reject };
      this.#env.post({ kind: 'act', n: this.#n, obs });
    });
  }

  /** Обрывает расчёт и запускает чистую среду. */
  restart() {
    if (this.#closed) return;
    this.#stop();
    this.#start();
  }

  close() {
    this.#closed = true;
    this.#stop();
  }

  #stop() {
    this.#pending = null;
    const env = this.#env;
    this.#env = null;
    env?.terminate();
  }
}

/** Начальное число для среды бота. Номер набора карт боту не передаётся. */
export function botSeed(seed, stream) {
  const r = makeRng(seed, stream);
  return r() * 2097152 + (r() >>> 11);
}

/**
 * Сажает бота за стол. open: способ открыть отдельную среду (null, если его нет).
 * Боты с пометкой stateless не хранят ничего между ходами (это доказывает test/isolation.mjs),
 * их можно запускать без отдельной среды. Остальным она обязательна. always: отдельная среда всем.
 */
export async function seatBot(def, { seed, stream, seats, options = {}, open = null, always = false }) {
  if (open && (always || !def.stateless)) {
    const bot = new IsolatedBot(open, {
      id: def.id, seed: botSeed(seed, stream), stream, seats, options, aliveMs: def.stateless ? 5000 : START_MS,
    });
    try {
      await bot.ready;
      return bot;
    } catch (e) {
      bot.close();
      if (!def.stateless) throw new Error(`бот «${def.name}»: ${e.message}`);
    }
  }
  if (!def.stateless) {
    throw new Error(`боту «${def.name}» нужна отдельная среда (Web Worker), а браузер её не даёт`);
  }
  return def.create({ ...options, random: unitRandom(makeRng(seed, stream)), seats });
}
