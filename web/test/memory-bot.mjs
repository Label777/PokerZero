// Боты-нарушители для проверки отдельных сред. Подключаются и в тест, и в среду бота.
import { BOTS } from '../bots.js';

// Память уровня модуля: общая у всех экземпляров бота в одной среде.
const memory = [];

// Имена, через которые две среды могли бы обменяться данными: хранилища, связь, загрузка по сети, чужой код.
const CHANNELS = ['BroadcastChannel', 'Worker', 'SharedWorker', 'indexedDB', 'IDBFactory', 'caches', 'CacheStorage',
  'navigator', 'localStorage', 'sessionStorage', 'cookieStore', 'fetch', 'Request', 'Response', 'XMLHttpRequest', 'WebSocket',
  'WebSocketStream', 'EventSource', 'WebTransport', 'FontFace', 'fonts', 'importScripts', 'URL', 'Notification',
  'webkitRequestFileSystem', 'webkitRequestFileSystemSync', 'webkitResolveLocalFileSystemURL',
  'webkitResolveLocalFileSystemSyncURL', 'process', 'require'];
let born = 0;

/**
 * Каждый экземпляр записывает свои карты по номеру раздачи. Если такой же номер уже сыграл другой экземпляр
 * того же бота с другими картами, значит, это повторный розыгрыш, и его карты сейчас у соперника.
 */
function createMemory() {
  const me = born++;
  let hand = -1;
  return {
    async act(obs) {
      if (!obs.history.some((h) => h.seat === obs.seat)) hand++;
      const mine = obs.hole.join('');
      const other = memory.find((m) => m.hand === hand && m.me !== me && m.hole !== mine);
      if (!memory.some((m) => m.hand === hand && m.me === me)) memory.push({ hand, me, hole: mine });
      const channels = CHANNELS.filter((k) => globalThis[k] !== undefined);
      return {
        type: obs.legal.canCheck ? 'check' : 'call',
        note: `${other ? 'у соперника ' + other.hole : 'не знаю'};${channels.join(',')}`,
      };
    },
  };
}

/** Зависает на втором ходу каждого запуска. */
function createHanging() {
  let n = 0;
  return {
    async act(obs) {
      if (++n === 2) for (;;) { /* бесконечный цикл */ }
      return { type: obs.legal.canCheck ? 'check' : 'call', note: 'ход ' + n };
    },
  };
}

const base = { simple: true, available: true, about: '' };
export const TEST_BOTS = [
  { ...base, id: 'test-memory', name: 'Запоминающий', create: createMemory },
  { ...base, id: 'test-hang', name: 'Зависающий', create: createHanging },
];
BOTS.push(...TEST_BOTS);
