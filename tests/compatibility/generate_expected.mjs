// Regenerates the pinned compatibility baseline from the original JavaScript reducer.
// Run from the repository root with Node 20+:
//   node tests/compatibility/generate_expected.mjs > fixture.json
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, resolve } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const casesPath = resolve(here, 'differential_cases.json');
const originalRepo = process.env.ORIGINAL_REPO || resolve(here, '../../../zhouzhou-radio-pig');
const reducerPath = resolve(originalRepo, '使用/server/lib/reducer.mjs');
const { fold, deriveTimers } = await import(new URL(`file:///${reducerPath.replaceAll('\\', '/')}`));
const cases = JSON.parse(readFileSync(casesPath, 'utf8'));
const fixture = cases.map(({ name, settings, events, now }) => {
  const state = fold(events, settings);
  return { name, settings, events, now, expected: { state, timers: deriveTimers(state, now) } };
});
process.stdout.write(JSON.stringify(fixture, null, 2) + '\n');
