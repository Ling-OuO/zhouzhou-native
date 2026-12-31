import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const overlayDir = path.join(root, 'assets', 'lyrics-overlay');
const config = JSON.parse(readFileSync(path.join(overlayDir, 'presets.json'), 'utf8'));
const css = readFileSync(path.join(overlayDir, 'lyrics.css'), 'utf8');
const html = readFileSync(path.join(overlayDir, 'index.html'), 'utf8');
const script = readFileSync(path.join(overlayDir, 'lyrics.js'), 'utf8');
const presets = await import(pathToFileURL(path.join(overlayDir, 'overlay-presets.js')).href);

const REQUIRED_IDS = ['amll_like', 'clean_transparent', 'ktv_glow', 'soft_neon'];
const REQUIRED_VARIABLES = [
  '--ly-font-size',
  '--ly-align',
  '--ly-active-scale',
  '--ly-accent',
  '--ly-accent-2',
  '--ly-glow-color',
  '--ly-stroke-width',
  '--ly-panel-bg',
  '--ly-card-bg',
  '--ly-fade-top',
  '--ly-fade-bottom',
  '--ly-safe-x',
  '--ly-progress-color',
  '--ly-focus-ratio',
  '--ly-ktv-base',
  '--ly-ktv-fill',
];

function makeTarget() {
  const props = new Map();
  return {
    dataset: {},
    props,
    style: {
      setProperty(name, value) {
        props.set(name, String(value));
      },
      removeProperty(name) {
        props.delete(name);
      },
      getPropertyValue(name) {
        return props.get(name) || '';
      },
    },
  };
}

function testConfigContract() {
  assert.equal(config.version, 1);
  assert.equal(config.defaultPreset, 'amll_like');
  assert.deepEqual(
    config.presets.map((preset) => preset.id),
    REQUIRED_IDS,
  );
  for (const preset of config.presets) {
    assert.ok(preset.label && preset.description, `${preset.id} needs label and description`);
    for (const variable of REQUIRED_VARIABLES) {
      assert.equal(typeof preset.variables[variable], 'string', `${preset.id} missing ${variable}`);
      assert.ok(preset.variables[variable].length > 0, `${preset.id} ${variable} is empty`);
    }
  }
}

function testCssContract() {
  for (const id of REQUIRED_IDS) {
    assert.ok(css.includes(`body[data-preset="${id}"]`), `css missing preset block ${id}`);
  }
  for (const variable of Object.keys(config.presets[0].variables)) {
    assert.ok(css.includes(variable), `css does not reference ${variable}`);
  }
  assert.ok(css.includes('data-amll-role'), 'css should expose data-amll-role hooks');
  assert.ok(css.includes('calc(var(--ly-font-size) * var(--ly-line-scale, 1))'), 'line font must use fit scale');
  assert.ok(css.includes('overflow-wrap: anywhere'), 'long lines must wrap');
  assert.ok(css.includes('white-space: pre-wrap'), 'long lines must preserve spaces and wrap');
  assert.ok(css.includes('--ly-line-progress'), 'ktv sweep needs line progress variable');
  assert.ok(css.includes('--ly-word-progress'), 'word sweep needs word progress variable');
  assert.ok(css.includes('-webkit-text-stroke'), 'ktv/clean presets need text stroke');
  assert.ok(css.includes('--ly-safe-x'), 'safe area variables required');
  assert.ok(css.includes('@media (max-aspect-ratio: 1/1)'), 'vertical OBS layout required');
  assert.ok(css.includes('prefers-reduced-motion'), 'reduced motion support required');
  assert.ok(!css.includes('color-mix('), 'avoid color-mix for older OBS CEF compatibility');
  assert.ok(css.includes('body.preview'), 'preview background must stay available');
}

function testHtmlAndScriptContract() {
  assert.ok(html.includes('data-preset="amll_like"'), 'html defaults to amll_like');
  for (const role of ['now-playing', 'cover', 'song-title', 'artist', 'progress', 'lyrics-panel', 'lyrics-track', 'empty-state']) {
    assert.ok(html.includes(`data-amll-role="${role}"`), `html missing data-amll-role=${role}`);
  }
  assert.ok(html.includes('./lyrics.js'));
  assert.ok(html.includes('./lyrics.css'));
  assert.ok(script.includes("from './overlay-presets.js'"));
  assert.ok(script.includes('/lyrics/config'));
  assert.ok(script.includes('./presets.json'));
  assert.ok(script.includes("dataset.amllRole = 'lyric-line'"));
  assert.ok(script.includes("dataset.amllRole = 'lyric-word'"));
  assert.ok(script.includes("dataset.amllRole = 'translation'"));
  assert.ok(script.includes("dataset.amllRole = 'roman'"));
  assert.ok(script.includes('fitLines()'));
  assert.ok(script.includes('lineProgress('));
  assert.ok(script.includes('wordProgress('));
  assert.ok(script.includes('planLyricsRetry('), 'transient lyrics failures need bounded retry');
  assert.ok(script.includes('nextReconnectDelay('), 'SSE reconnect needs bounded backoff');
  assert.ok(script.includes('shouldRetryLyrics('), 'retry status classification must be shared');
  assert.ok(!script.includes('setTimeout(connect, 2000)'), 'SSE reconnect must not use a fixed delay');
  assert.ok(script.includes('时长未知'));
  assert.ok(script.includes('/lyrics/current'));
  assert.ok(!script.includes('240000') && !script.includes('240_000'), 'must not fabricate a 4:00 default duration');

  const referencedIds = [...script.matchAll(/\$\('([^']+)'\)/g)].map((match) => match[1]);
  assert.ok(referencedIds.length >= 15, 'expected DOM lookups in lyrics.js');
  for (const id of referencedIds) {
    assert.ok(html.includes(`id="${id}"`), `lyrics.js references missing element #${id}`);
  }
  for (const className of ['active', 'past', 'near', 'overlay-hidden', 'has-image', 'unknown']) {
    assert.ok(css.includes(`.${className}`), `css missing .${className} used by lyrics.js`);
  }

  const oldOverlayHtml = readFileSync(path.join(root, 'assets', 'overlay', 'index.html'), 'utf8');
  const oldOverlayCss = readFileSync(path.join(root, 'assets', 'overlay', 'overlay.css'), 'utf8');
  assert.ok(oldOverlayHtml.includes('walkman-svg'), 'legacy overlay html must remain intact');
  assert.ok(!oldOverlayHtml.includes('lyrics-overlay'), 'legacy overlay must not include new overlay');
  assert.ok(!oldOverlayCss.includes('--ly-'), 'legacy overlay css must not be coupled to new preset variables');
}

function testPresetResolution() {
  assert.equal(presets.normalizePresetId('ktv_glow'), 'ktv_glow');
  assert.equal(presets.normalizePresetId('KTV-GLOW'), 'ktv_glow');
  assert.equal(presets.normalizePresetId('neon'), 'soft_neon');
  assert.equal(presets.normalizePresetId('clean-transparent'), 'clean_transparent');
  assert.equal(presets.normalizePresetId('amll'), 'amll_like');
  assert.equal(presets.normalizePresetId('unknown'), null);
  assert.equal(presets.normalizePresetId(''), null);
  assert.equal(presets.normalizePresetId(null), null);

  const byRequest = presets.resolvePresetConfig(config, 'ktv_glow');
  assert.equal(byRequest.preset.id, 'ktv_glow');
  assert.equal(byRequest.defaultPreset, 'amll_like');
  assert.equal(presets.resolvePresetConfig(config, null).preset.id, 'amll_like');
  assert.equal(presets.resolvePresetConfig(config, 'not-a-preset').preset.id, 'amll_like');
  assert.equal(presets.resolvePresetConfig(config, 'neon').preset.id, 'soft_neon');
  const customDefault = { defaultPreset: 'soft_neon', presets: config.presets };
  assert.equal(presets.resolvePresetConfig(customDefault, null).preset.id, 'soft_neon');
  assert.equal(presets.resolvePresetConfig(null, null).preset.id, 'amll_like');
}

function testOptionsAndAccent() {
  assert.equal(presets.normalizeAccent('#ff4fa3'), '#ff4fa3');
  assert.equal(presets.normalizeAccent('FF4FA3'), '#ff4fa3');
  assert.equal(presets.normalizeAccent('#f0a'), '#ff00aa');
  assert.equal(presets.normalizeAccent('red'), null);
  assert.equal(presets.normalizeAccent('#12345'), null);
  assert.equal(presets.normalizeAccent('url(x)'), null);

  const options = presets.parseOverlayOptions('?preset=clean-transparent&preview=1&accent=%23ff4fa3');
  assert.equal(options.preset, 'clean_transparent');
  assert.equal(options.preview, true);
  assert.equal(options.accent, '#ff4fa3');
  assert.deepEqual(presets.parseOverlayOptions('?preset=../../etc&accent=red'), {
    preset: null,
    accent: null,
    preview: false,
  });
  assert.deepEqual(presets.parseOverlayOptions(''), { preset: null, accent: null, preview: false });
}

function testApplyPreset() {
  const target = makeTarget();
  const amll = config.presets.find((preset) => preset.id === 'amll_like');
  const ktv = config.presets.find((preset) => preset.id === 'ktv_glow');

  presets.applyPreset(target, amll, {});
  assert.equal(target.dataset.preset, 'amll_like');
  assert.equal(target.props.get('--ly-accent'), amll.variables['--ly-accent']);
  assert.equal(target.props.get('--ly-align'), 'center');
  assert.equal(target.props.size, Object.keys(amll.variables).length);

  presets.applyPreset(target, ktv, { accent: '#ff4fa3' });
  assert.equal(target.dataset.preset, 'ktv_glow');
  assert.equal(target.props.get('--ly-accent'), '#ff4fa3');
  assert.equal(target.props.get('--ly-ktv-base'), ktv.variables['--ly-ktv-base']);

  const custom = { id: 'amll_like', variables: { '--ly-accent': '#111111', '--ly-temp': '1', 'not-a-var': 'x' } };
  const next = { id: 'soft_neon', variables: { '--ly-accent': '#222222' } };
  const switching = makeTarget();
  presets.applyPreset(switching, custom, {});
  assert.equal(switching.props.get('--ly-temp'), '1');
  assert.equal(switching.props.has('not-a-var'), false);
  presets.applyPreset(switching, next, {});
  assert.equal(switching.dataset.preset, 'soft_neon');
  assert.equal(switching.props.get('--ly-accent'), '#222222');
  assert.equal(switching.props.has('--ly-temp'), false, 'previous preset variables must be cleared');
}

function testPlaybackAndStatus() {
  const queued = {
    status: 'idle',
    startedAt: 1000,
    current: { itemId: 'a', title: '晴天' },
    queue: [{ itemId: 'a', title: '晴天' }],
    song: {},
  };
  assert.deepEqual(presets.displayStatus(queued), { key: 'queued', label: '已入队 · 等待开唱' });
  assert.equal(presets.derivePlayback(queued, 99999).singing, false);
  assert.equal(presets.derivePlayback(queued, 99999).started, false);
  assert.equal(presets.derivePlayback(queued, 99999).songMs, 0);

  const singing = {
    status: 'singing',
    startedAt: 1000,
    current: { itemId: 'a' },
    song: { startedAt: 5000, pausedAcc: 1000 },
  };
  assert.deepEqual(presets.displayStatus(singing), { key: 'singing', label: '演唱中' });
  const live = presets.derivePlayback(singing, 10000);
  assert.equal(live.singing, true);
  assert.equal(live.paused, false);
  assert.equal(live.started, true);
  assert.equal(live.songMs, 4000);

  const paused = {
    status: 'break',
    break: { resumeTo: 'singing' },
    startedAt: 1000,
    current: { itemId: 'a' },
    song: { startedAt: 5000, pauseStart: 8000, pausedAcc: 500 },
  };
  assert.deepEqual(presets.displayStatus(paused), { key: 'paused', label: '已暂停' });
  const frozen = presets.derivePlayback(paused, 20000);
  assert.equal(frozen.paused, true);
  assert.equal(frozen.singing, false);
  assert.equal(frozen.started, true);
  assert.equal(frozen.songMs, 2500, 'pause must freeze progress at pauseStart');

  const unstarted = { status: 'singing', startedAt: 1000, current: { itemId: 'a' }, song: {} };
  assert.equal(presets.derivePlayback(unstarted, 5000).singing, false, 'singing without startedAt is not confirmed');
  assert.equal(presets.displayStatus(unstarted).key, 'queued');

  const ended = {
    status: 'singing',
    endedAt: 9000,
    startedAt: 1000,
    current: { itemId: 'a' },
    song: { startedAt: 5000, pausedAcc: 0 },
  };
  const afterEnd = presets.derivePlayback(ended, 20000);
  assert.equal(afterEnd.singing, false);
  assert.equal(afterEnd.started, false, 'ended show is no longer active playback');
  assert.equal(afterEnd.songMs, 0);
  assert.equal(presets.displayStatus(ended).key, 'ended');
  assert.equal(presets.displayStatus(null).key, 'idle');
  assert.equal(presets.displayStatus({ startedAt: 0 }).key, 'prestream');
  assert.equal(
    presets.displayStatus({ status: 'break', startedAt: 1000, break: {} }).label,
    '休息中',
  );
}

function testDurationUnknownFallback() {
  assert.deepEqual(presets.resolveDuration(null, null), {
    ms: null,
    source: 'unknown',
    status: 'unknown',
    note: '',
  });
  const unknown = presets.resolveDuration({ duration: { durationMs: null, source: 'unknown', status: 'unknown' } }, {});
  assert.equal(unknown.ms, null);
  assert.notEqual(unknown.ms, 240000, 'must not fall back to a fake 4:00 duration');

  const fromLookup = presets.resolveDuration(
    { duration: { durationMs: 269000, source: 'netease', status: 'known' } },
    { durationMs: 1000 },
  );
  assert.equal(fromLookup.ms, 269000);
  assert.equal(fromLookup.source, 'netease');

  const fromCurrent = presets.resolveDuration(null, { durationMs: 186000, durationSource: 'library' });
  assert.equal(fromCurrent.ms, 186000);
  assert.equal(fromCurrent.source, 'library');
  assert.equal(presets.resolveDuration(null, { durationMs: 0 }).ms, null);
}

function testLongLineFit() {
  assert.equal(presets.estimateTextUnits('晴天'), 4);
  assert.equal(presets.estimateTextUnits('abc'), 3);
  assert.equal(presets.estimateTextUnits('a b'), 2.5);
  assert.equal(presets.estimateTextUnits(''), 0);

  const short = presets.fitLineScale(presets.estimateTextUnits('晴天'), 1080);
  assert.deepEqual(short, { scale: 1, level: 'normal' });

  const long = presets.fitLineScale(presets.estimateTextUnits('从出生那年就飘着'.repeat(6)), 1080);
  assert.ok(long.scale < 1, 'long line should shrink');
  assert.ok(long.scale >= 0.58, 'long line must stay readable');
  assert.equal(long.level, 'xlong');
  assert.equal(long.scale, Math.round(long.scale * 100) / 100);

  const medium = presets.fitLineScale(60, 1080);
  assert.equal(medium.level, 'long');
  assert.ok(medium.scale >= 0.8 && medium.scale < 1);

  const extreme = presets.fitLineScale(500, 1080);
  assert.equal(extreme.scale, 0.58);
  assert.equal(extreme.level, 'xlong');

  const narrow = presets.fitLineScale(60, 360);
  assert.ok(narrow.scale < medium.scale, 'narrow viewport needs stronger fit');
  assert.equal(presets.fitLineScale(0, 1080).scale, 1);

  const lineElement = makeTarget();
  lineElement.dataset.fit = long.level;
  lineElement.style.setProperty('--ly-line-scale', String(long.scale));
  assert.equal(lineElement.props.get('--ly-line-scale'), String(long.scale));
}

function testProgressHelpers() {
  const line = { startMs: 1000, endMs: 3000 };
  assert.equal(presets.lineProgress(line, 500), 0);
  assert.equal(presets.lineProgress(line, 2000), 50);
  assert.equal(presets.lineProgress(line, 5000), 100);
  assert.equal(presets.lineProgress({ startMs: 1000, endMs: 1000 }, 1000), 0);

  const wordLine = {
    startMs: 1000,
    endMs: 5000,
    words: [
      { startMs: 2000, endMs: 3000 },
      { startMs: 3000, endMs: 4000 },
    ],
  };
  assert.equal(presets.lineProgress(wordLine, 3000), 50);
  assert.equal(presets.lineProgress(wordLine, 1000), 0);
  assert.equal(presets.lineProgress(wordLine, 9000), 100);

  assert.equal(presets.wordProgress({ startMs: 1000, endMs: 2000 }, 500), 0);
  assert.equal(presets.wordProgress({ startMs: 1000, endMs: 2000 }, 1500), 50);
  assert.equal(presets.wordProgress({ startMs: 1000, endMs: 2000 }, 2500), 100);
  assert.equal(presets.wordProgress({ startMs: 1000, endMs: 1000 }, 1500), 100);
}

function testFormatting() {
  assert.equal(presets.formatMs(0), '00:00');
  assert.equal(presets.formatMs(269000), '04:29');
  assert.equal(presets.formatMs(3661000), '01:01:01');
  assert.equal(presets.formatMs(-5), '00:00');
  assert.equal(presets.songTitle(null), '等待点歌');
  assert.equal(presets.songTitle({ kind: 'blindbox', value: '' }), '盲盒 · 待揭晓');
  assert.equal(presets.songTitle({ kind: 'blindbox', value: '周杰伦' }), '盲盒 · 周杰伦');
  assert.equal(presets.songTitle({ kind: 'song', title: '晴天', value: '晴天' }), '晴天');
}

function testRetryPolicy() {
  assert.equal(presets.shouldRetryLyrics('timeout'), true);
  assert.equal(presets.shouldRetryLyrics('rate_limited'), true);
  assert.equal(presets.shouldRetryLyrics('unavailable'), true);
  assert.equal(presets.shouldRetryLyrics('network_error'), true);
  assert.equal(presets.shouldRetryLyrics('http_5xx'), true);
  assert.equal(presets.shouldRetryLyrics('not_found'), false);
  assert.equal(presets.shouldRetryLyrics('invalid'), false);
  assert.equal(presets.shouldRetryLyrics('found'), false);
  assert.equal(presets.shouldRetryLyrics(''), false);
  assert.equal(presets.shouldRetryLyrics(null), false);

  assert.equal(presets.exponentialBackoff(1, { baseMs: 1000, maxMs: 8000 }), 1000);
  assert.equal(presets.exponentialBackoff(2, { baseMs: 1000, maxMs: 8000 }), 2000);
  assert.equal(presets.exponentialBackoff(3, { baseMs: 1000, maxMs: 8000 }), 4000);
  assert.equal(presets.exponentialBackoff(4, { baseMs: 1000, maxMs: 8000 }), 8000);
  assert.equal(presets.exponentialBackoff(10, { baseMs: 1000, maxMs: 3000 }), 3000);
  assert.equal(presets.exponentialBackoff(0, { baseMs: 250, maxMs: 1000 }), 250);

  assert.equal(presets.nextRetryDelay(1), 1000);
  assert.equal(presets.nextRetryDelay(2), 2000);
  assert.equal(presets.nextRetryDelay(3), null, 'default policy is limited to three attempts');
  assert.equal(presets.nextRetryDelay(1, { maxAttempts: 1 }), null);
  assert.equal(presets.nextRetryDelay(1, { maxAttempts: 0 }), null);
  assert.equal(
    presets.nextRetryDelay(3, { maxAttempts: 4, baseMs: 100, maxMs: 1000 }),
    400,
  );
  assert.equal(
    presets.nextRetryDelay(5, { maxAttempts: 8, baseMs: 100, maxMs: 500 }),
    500,
  );

  assert.equal(presets.planLyricsRetry('timeout', 1), 1000);
  assert.equal(presets.planLyricsRetry('rate_limited', 2), 2000);
  assert.equal(presets.planLyricsRetry('timeout', 3), null);
  assert.equal(presets.planLyricsRetry('not_found', 1), null);
  assert.equal(presets.planLyricsRetry('invalid', 1), null);
  assert.equal(
    presets.planLyricsRetry('unavailable', 1, { baseMs: 500, maxMs: 1500, maxAttempts: 3 }),
    500,
  );

  assert.equal(presets.nextReconnectDelay(1), 1000);
  assert.equal(presets.nextReconnectDelay(2), 2000);
  assert.equal(presets.nextReconnectDelay(10), 10000);
}

const tests = [
  ['presets.json contract', testConfigContract],
  ['css contract', testCssContract],
  ['html and script contract', testHtmlAndScriptContract],
  ['preset resolution', testPresetResolution],
  ['options and accent', testOptionsAndAccent],
  ['apply preset CSS variables', testApplyPreset],
  ['playback and status', testPlaybackAndStatus],
  ['unknown duration fallback', testDurationUnknownFallback],
  ['long line fit', testLongLineFit],
  ['progress helpers', testProgressHelpers],
  ['formatting', testFormatting],
  ['retry policy', testRetryPolicy],
];

for (const [name, run] of tests) {
  run();
  console.log(`ok - ${name}`);
}
console.log(`\n${tests.length} lyrics-overlay preset tests passed`);
