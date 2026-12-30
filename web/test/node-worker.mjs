// Отдельная среда для Node: тот же botServer, что и в Worker браузера.
import { Worker, isMainThread, parentPort, workerData } from 'node:worker_threads';

export function nodeWorkers(extra = []) {
  return (onMessage, onError) => {
    const w = new Worker(new URL(import.meta.url), { workerData: { extra } });
    w.on('message', onMessage);
    w.on('error', onError);
    return { post: (m) => w.postMessage(m), terminate: () => w.terminate() };
  };
}

if (!isMainThread && workerData?.extra) {
  const queue = [];
  let handle = (m) => queue.push(m);
  parentPort.on('message', (m) => handle(m));
  const { sealScope, botServer } = await import('../isolate.js');
  // Node загружает часть своих модулей при первом обращении к имени; после закрытия им не хватило бы global и process.
  for (const name of Object.getOwnPropertyNames(globalThis)) { try { void globalThis[name]; } catch { /* недоступно */ } }
  sealScope(globalThis);
  for (const file of workerData.extra) await import(file);
  handle = botServer((m) => parentPort.postMessage(m));
  for (const m of queue) handle(m);
}
