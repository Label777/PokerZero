// Чтение и запись раздач в формате PHH (Poker Hand History), только No-Limit Hold'em.
import { Hand, cardsFromText, cardToText, replayRecord } from './engine.js';

/** Разбирает нужное подмножество TOML: строки, числа, true/false, массивы, комментарии. */
export function parsePhh(text) {
  let i = 0;
  const fail = (what) => { throw new Error(`PHH: ожидалось ${what}, позиция ${i}`); };
  const skip = (newlines = true) => {
    while (i < text.length) {
      const c = text[i];
      if (c === '#') while (i < text.length && text[i] !== '\n') i++;
      else if (c === ' ' || c === '\t' || c === '\r' || (newlines && c === '\n')) i++;
      else break;
    }
  };
  const value = () => {
    skip();
    const c = text[i];
    if (c === '"' || c === "'") {
      const end = text.indexOf(c, i + 1);
      if (end < 0) fail('закрывающая кавычка');
      const s = text.slice(i + 1, end);
      i = end + 1;
      return s;
    }
    if (c === '[') {
      i++;
      const items = [];
      for (;;) {
        skip();
        if (text[i] === ']') { i++; return items; }
        items.push(value());
        skip();
        if (text[i] === ',') i++;
        else if (text[i] !== ']') fail('запятая или ]');
      }
    }
    const m = /^[A-Za-z0-9_+.:-]+/.exec(text.slice(i, i + 64));
    if (!m) fail('значение');
    i += m[0].length;
    if (m[0] === 'true' || m[0] === 'false') return m[0] === 'true';
    const num = Number(m[0]);
    return Number.isNaN(num) ? m[0] : num;
  };
  const out = {};
  for (;;) {
    skip();
    if (i >= text.length) return out;
    const m = /^[A-Za-z0-9_-]+/.exec(text.slice(i, i + 64));
    if (!m) fail('имя поля');
    i += m[0].length;
    skip(false);
    if (text[i] !== '=') fail('знак =');
    i++;
    out[m[0]] = value();
  }
}

/** Проигрывает разобранную раздачу через Hand. Ошибка, если запись расходится с правилами. */
export function replayPhh(phh, unit = 0.5) {
  if (phh.variant !== 'NT') throw new Error('PHH: поддерживается только NT');
  if (phh.antes.some((a) => a !== 0)) throw new Error('PHH: анте не поддерживаются');
  const n = phh.starting_stacks.length;
  if (phh.blinds_or_straddles.slice(2).some((b) => b !== 0)) throw new Error('PHH: страддлы не поддерживаются');
  const holes = new Array(n).fill(null);
  const board = [];
  for (const a of phh.actions) {
    const w = a.split(/\s+/);
    if (w[0] === 'd' && w[1] === 'dh') holes[Number(w[2].slice(1)) - 1] = cardsFromText(w[3]);
    if (w[0] === 'd' && w[1] === 'db') board.push(...cardsFromText(w[2]));
  }
  const known = [...holes.flat(), ...board];
  if (new Set(known).size !== known.length) throw new Error('PHH: карта встречается дважды');
  const hand = new Hand({
    stacks: phh.starting_stacks, blinds: phh.blinds_or_straddles.slice(0, 2), holes, board, unit,
  });
  let open = 0;
  for (const a of phh.actions) {
    const w = a.split(/\s+/);
    if (w[0] === 'd') {
      if (w[1] === 'db') {
        open += w[2].length / 2;
        if (open > hand.boardLength) throw new Error('PHH: общие карты открыты раньше конца торговли');
      }
      continue;
    }
    if (w[1] === 'sm') {
      if (!hand.showdown) throw new Error('PHH: вскрытие до конца торговли');
      continue;
    }
    const seat = Number(w[0].slice(1)) - 1;
    if (seat !== hand.actor) throw new Error(`PHH: ходит ${w[0]}, а по правилам p${hand.actor + 1}`);
    if (open !== hand.boardLength) throw new Error('PHH: ход раньше общих карт');
    if (w[1] === 'f') hand.apply({ type: 'fold' });
    else if (w[1] === 'cc') hand.apply({ type: hand.legal().canCheck ? 'check' : 'call' });
    else if (w[1] === 'cbr') hand.apply({ type: 'raise', amount: Number(w[2]) });
    else throw new Error('PHH: неизвестный ход ' + a);
  }
  if (!hand.over) throw new Error('PHH: запись обрывается до конца раздачи');
  return hand;
}

/** Текст раздачи из журнала в формате PHH. */
export function recordToPhh(record) {
  const hand = replayRecord(record);
  const actions = record.holes.map((h, p) => `d dh p${p + 1} ${h}`);
  let open = 0;
  const step = replayRecord(record, 0);
  const deal = (to) => {
    for (const [a, b] of [[0, 3], [3, 4], [4, 5]]) {
      if (open === a && to >= b) {
        actions.push('d db ' + hand.runout.slice(a, b).map(cardToText).join(''));
        open = b;
      }
    }
  };
  for (const act of record.acts) {
    deal(step.boardLength);
    const who = `p${step.actor + 1}`;
    step.apply({ type: act.t, amount: act.a });
    actions.push(act.t === 'fold' ? `${who} f` : act.t === 'raise' ? `${who} cbr ${act.a}` : `${who} cc`);
  }
  deal(step.boardLength);
  if (hand.showdown) {
    record.holes.forEach((h, p) => { if (!hand.folded[p]) actions.push(`p${p + 1} sm ${h}`); });
  }
  const list = (a) => '[' + a.join(', ') + ']';
  const str = (s) => "'" + String(s).replace(/['\\\n\r]/g, ' ') + "'";
  return [
    "variant = 'NT'",
    'ante_trimming_status = true',
    `antes = ${list(record.start.map(() => 0))}`,
    `blinds_or_straddles = ${list(record.start.map((_, p) => record.blinds[p] ?? 0))}`,
    `min_bet = ${record.blinds[1]}`,
    `starting_stacks = ${list(record.start)}`,
    `actions = ${list(actions.map(str))}`,
    `hand = ${record.id}`,
    `players = ${list(record.names.map(str))}`,
    `finishing_stacks = ${list(hand.final)}`,
  ].join('\n') + '\n';
}

/** Несколько раздач одним текстом (.phhs): каждая в своей пронумерованной таблице. */
export function recordsToPhhs(records) {
  return records.map((r, i) => `[${i + 1}]\n${recordToPhh(r)}`).join('\n');
}
