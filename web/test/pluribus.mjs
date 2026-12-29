// Воспроизводит все опубликованные раздачи Pluribus и сверяет итоговые стеки точно.
import fs from 'node:fs';
import path from 'node:path';
import { parsePhh, replayPhh, recordToPhh } from '../phh.js';
import { recordHand } from '../engine.js';

const dir = process.env.PZ_PLURIBUS_DIR || '/home/claude/data/phh/data/pluribus';
const EXPECTED = 10000;
if (!fs.existsSync(dir)) {
  console.error(`Нет папки с раздачами: ${dir}. Укажите PZ_PLURIBUS_DIR.`);
  process.exit(1);
}
const files = fs.readdirSync(dir, { recursive: true }).filter((f) => f.endsWith('.phh')).sort();
const t0 = performance.now();
let ok = 0, showdowns = 0, split = 0, allIn = 0, roundTrip = 0;
const bad = [];
for (const f of files) {
  try {
    const phh = parsePhh(fs.readFileSync(path.join(dir, f), 'utf8'));
    const hand = replayPhh(phh);
    const same = phh.finishing_stacks.length === hand.final.length
      && phh.finishing_stacks.every((x, i) => x === hand.final[i]);
    if (!same) throw new Error(`стеки ${hand.final} вместо ${phh.finishing_stacks}`);
    ok++;
    if (hand.showdown) showdowns++;
    if (hand.pots.some((p) => p.winners.length > 1)) split++;
    if (hand.log.some((e) => e.allIn)) allIn++;
    // Наша запись той же раздачи должна читаться и давать тот же итог (дробные банки пропускаем:
    // запись стола работает в целых фишках).
    if (hand.runout.length === 5 && hand.final.every(Number.isInteger)) {
      const back = replayPhh(parsePhh(recordToPhh(recordHand(hand, { names: phh.players }))));
      if (back.final.some((x, i) => x !== hand.final[i])) throw new Error('запись PHH исказила итог');
      roundTrip++;
    }
  } catch (e) {
    bad.push(`${f}: ${e.message}`);
  }
}
const ms = performance.now() - t0;
console.log(`Воспроизведено точно: ${ok} из ${files.length} (${(ms / 1000).toFixed(1)} с)`);
console.log(`Из них со вскрытием ${showdowns}, с делёжкой банка ${split}, с олл-ином ${allIn}; запись и чтение PHH: ${roundTrip}`);
if (bad.length) console.log(bad.slice(0, 20).join('\n'));
if (bad.length || ok !== EXPECTED) process.exit(1);
