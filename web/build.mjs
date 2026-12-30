// Собирает один самодостаточный файл dist/index.html: node build.mjs
import fs from 'node:fs';
import vm from 'node:vm';

const dir = new URL('./', import.meta.url);
const read = (f) => fs.readFileSync(new URL(f, dir), 'utf8');

/** Превращает модуль в обычный скрипт: убирает import и слово export. */
function plain(file) {
  const code = read(file)
    .replace(/^import\s[\s\S]*?from\s+'\.\/[^']+';\n/gm, '')
    .replace(/^export\s+(?=(async\s+)?(function|class|const|let)\b)/gm, '');
  if (/^\s*(import|export)\b/m.test(code)) throw new Error(`${file}: остался import или export`);
  if (/<\/script|<!--/i.test(code)) throw new Error(`${file}: закрывающий тег внутри кода`);
  return `// ===== ${file} =====\n${code}`;
}

const core = ['engine.js', 'bots.js', 'isolate.js', 'match.js', 'phh.js'].map(plain).join('\n');
const ui = `(() => {\n'use strict';\n${plain('ui.js')}\n})();\n`;
new vm.Script(core, { filename: 'core' }); // проверка синтаксиса и повторов имён
new vm.Script(ui, { filename: 'ui' });

const tag = '<script type="module" src="./ui.js"></script>';
const html = read('index.html');
if (!html.includes(tag)) throw new Error('index.html: не найдена строка подключения ui.js');
// Тот же текст core запускается и на странице, и в Web Worker матча.
const out = html.replace(tag, () => `<script id="core">\n${core}</script>\n<script>\n${ui}</script>`);
fs.mkdirSync(new URL('dist/', dir), { recursive: true });
fs.writeFileSync(new URL('dist/index.html', dir), out);
console.log(`dist/index.html: ${(Buffer.byteLength(out) / 1024).toFixed(0)} КБ`);
