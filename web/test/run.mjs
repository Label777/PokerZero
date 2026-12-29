import { count } from './helpers.mjs';
await import('./rules.mjs');
await import('./bots.mjs');
console.log('Случайные раздачи');
await import('./fuzz.mjs');
console.log('Раздачи Pluribus');
await import('./pluribus.mjs');
console.log(process.exitCode ? 'ЕСТЬ ОШИБКИ' : `Все проверки пройдены (${count()} именованных тестов, случайные раздачи и Pluribus)`);
