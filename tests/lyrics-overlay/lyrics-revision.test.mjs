import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const overlayDir = path.join(root, 'assets', 'lyrics-overlay');
const lyrics = await import(pathToFileURL(path.join(overlayDir, 'lyrics.js')).href);
const presets = await import(pathToFileURL(path.join(overlayDir, 'overlay-presets.js')).href);
const script = readFileSync(path.join(overlayDir, 'lyrics.js'), 'utf8');

function view(overrides = {}) {
  const {
    sessionId = 'sess-A',
    revision = 10,
    lyricsRevision = 2,
    current = {},
    stateExtra = {},
  } = overrides;
  return {
    sessionId,
    revision,
    lyricsRevision,
    state: {
      sessionId,
      current: {
        itemId: 'q1',
        songId: 'lib-A',
        title: '晴天',
        value: '晴天',
        ...current,
      },
      ...stateExtra,
    },
  };
}

function payload(overrides = {}) {
  const song = {
    sessionId: 'sess-A',
    itemId: 'q1',
    songId: 'lib-A',
    rawSongId: 'lib-A',
    title: '晴天',
    ...(overrides.song || {}),
  };
  return {
    ok: true,
    lyricsRevision: 2,
    ...overrides,
    song,
    lookup: overrides.lookup || {
      lyricsStatus: 'found',
      lyrics: { provider: 'local-import', lines: [] },
    },
  };
}

function testResponseIdentity() {
  assert.equal(lyrics.lyricsResponseMatchesState(payload(), view()), true);
  assert.equal(
    lyrics.lyricsResponseMatchesState(payload({ song: { sessionId: 'sess-B' } }), view()),
    false,
    'a response from another session must be rejected',
  );
  assert.equal(
    lyrics.lyricsResponseMatchesState(payload({ song: { sessionId: '' } }), view()),
    false,
    'a response missing sessionId must be rejected',
  );
  assert.equal(
    lyrics.lyricsResponseMatchesState(payload({ song: { itemId: 'q2' } }), view()),
    false,
    'a response for another queue item must be rejected',
  );
  assert.equal(
    lyrics.lyricsResponseMatchesState(
      payload({ song: { itemId: 'q1', songId: 'lib-B', rawSongId: 'lib-B' } }),
      view(),
    ),
    false,
    'a conflicting explicit songId must be rejected',
  );
  assert.equal(
    lyrics.lyricsResponseMatchesState(
      payload({ song: { itemId: 'q1', songId: 'lib-A', rawSongId: null } }),
      view(),
    ),
    false,
    'a response missing rawSongId must not match an explicit queue songId',
  );
  assert.equal(
    lyrics.lyricsResponseMatchesState(
      payload({ song: { itemId: 'q1', songId: 'lib-A', rawSongId: null } }),
      view({ current: { itemId: 'q1', songId: '', title: '晴天', value: '晴天' } }),
    ),
    true,
    'an inferred response is accepted for a queue item without an explicit songId',
  );
  assert.equal(
    lyrics.lyricsResponseMatchesState(payload({ lyricsRevision: 1 }), view()),
    false,
    'an older lyricsRevision must be rejected as stale',
  );
  assert.equal(
    lyrics.lyricsResponseMatchesState(payload({ lyricsRevision: 3 }), view()),
    true,
    'a newer revision is accepted',
  );
  assert.equal(
    lyrics.lyricsResponseMatchesState(
      payload({ lyricsRevision: 1 }),
      view({ lyricsRevision: 2, stateExtra: { lyricsRevision: 0 } }),
    ),
    false,
    'stale root revision is rejected even if nested legacy state carries another number',
  );
  assert.equal(lyrics.lyricsResponseMatchesState(payload(), null), false);
}

function testSongKeyUsesRootIdentity() {
  const base = view();
  assert.notEqual(
    lyrics.currentSongKey(base),
    lyrics.currentSongKey(view({ sessionId: 'sess-B' })),
    'same q_1 in two sessions must not share an overlay key',
  );
  assert.notEqual(
    lyrics.currentSongKey(base),
    lyrics.currentSongKey(view({ lyricsRevision: 3 })),
    'revision change must change the key so reconnect refreshes the same item',
  );
  assert.equal(
    lyrics.currentSongKey(base),
    lyrics.currentSongKey(view({ lyricsRevision: 2, stateExtra: { lyricsRevision: 99 } })),
    'nested state.lyricsRevision must not affect the canonical key',
  );
}

function testLyricsEventDecision() {
  const event = (overrides = {}) => ({
    sessionId: 'sess-A',
    itemId: 'q1',
    lyricsRevision: 3,
    ...overrides,
  });
  assert.equal(lyrics.shouldRefreshLyricsForEvent(event(), view(), 2), true);
  assert.equal(lyrics.shouldRefreshLyricsForEvent(event(), view(), 3), false);
  assert.equal(
    lyrics.shouldRefreshLyricsForEvent(event({ sessionId: 'sess-B' }), view(), 1),
    false,
    'an event for the same q_1 in another session must be ignored',
  );
  assert.equal(lyrics.shouldRefreshLyricsForEvent(event({ itemId: 'q2' }), view(), 1), false);
  assert.equal(
    lyrics.shouldRefreshLyricsForEvent(event({ lyricsRevision: 1 }), view(), 0),
    false,
    'a stale event revision below the root must not trigger a refresh',
  );
  assert.equal(lyrics.shouldRefreshLyricsForEvent(event({ sessionId: '' }), view(), 1), false);
  assert.equal(lyrics.shouldRefreshLyricsForEvent(event({ itemId: '' }), view(), 1), false);
  assert.equal(lyrics.shouldRefreshLyricsForEvent({ itemId: 'q1' }, view(), 1), false);
  assert.equal(lyrics.shouldRefreshLyricsForEvent(event(), null, 1), false);
}

function testReconnectAndStaleRevisionRejection() {
  const current = view({ revision: 12, lyricsRevision: 3, current: { songId: 'lib-B' } });
  const staleState = view({ revision: 11, lyricsRevision: 2, current: { songId: 'lib-A' } });
  const staleSameRevision = view({
    revision: 12,
    lyricsRevision: 2,
    current: { songId: 'lib-A' },
  });
  const staleByState = lyrics.reconcileOverlayView(current, staleState);
  assert.equal(staleByState.accepted, false);
  assert.equal(staleByState.reason, 'stale-state-revision');
  assert.equal(staleByState.view, current);
  assert.equal(staleByState.view.lyricsRevision, 3);
  assert.equal(staleByState.view.state.current.songId, 'lib-B');

  const staleByLyrics = lyrics.reconcileOverlayView(current, staleSameRevision);
  assert.equal(staleByLyrics.accepted, false);
  assert.equal(staleByLyrics.reason, 'stale-lyrics-revision');
  assert.equal(staleByLyrics.view, current);

  const reconnect = view({ revision: 15, lyricsRevision: 4, current: { songId: 'lib-B' } });
  const accepted = lyrics.reconcileOverlayView(current, reconnect);
  assert.equal(accepted.accepted, true);
  assert.equal(accepted.view.lyricsRevision, 4);
  assert.notEqual(
    lyrics.currentSongKey(accepted.view),
    lyrics.currentSongKey(current),
    'new revision after reconnect must force a fresh lookup',
  );

  const event = {
    sessionId: 'sess-A',
    itemId: 'q1',
    lyricsRevision: 4,
    lyricsGlobalRevision: 8,
  };
  const applied = lyrics.reconcileLyricsEvent(current, event, 3);
  assert.equal(applied.accepted, true);
  assert.equal(applied.refresh, true);
  assert.equal(applied.view.lyricsRevision, 4);
  assert.equal(applied.view.state.lyricsRevision, undefined, 'revision must not be nested under state');

  const oldEvent = lyrics.reconcileLyricsEvent(applied.view, { ...event, lyricsRevision: 2 }, 0);
  assert.equal(oldEvent.accepted, false);
  assert.equal(oldEvent.refresh, false);
  assert.equal(oldEvent.view, applied.view);
  assert.equal(oldEvent.view.lyricsRevision, 4);

  const noRefresh = lyrics.reconcileLyricsEvent(applied.view, event, 4);
  assert.equal(noRefresh.accepted, true);
  assert.equal(noRefresh.refresh, false);
}

function testSourceEnvelopePreserved() {
  const normalized = lyrics.normalizeLyricsPayload({
    source: { kind: 'ambiguous', label: '同名歌曲待选择（未查询来源）' },
    lookup: { lyricsStatus: 'not_found', lyrics: null },
  });
  assert.equal(normalized.source.kind, 'ambiguous');
  assert.equal(normalized.lyricsStatus, 'not_found');
  const message = lyrics.emptyMessage('ambiguous', true, { ms: 185000 }, normalized.source);
  assert.match(message.title, /同名歌曲待选择/);
}

function testTruthfulEmptyMessages() {
  const duration = { ms: 185000 };
  const timeout = lyrics.emptyMessage('timeout', true, duration);
  assert.match(timeout.title, /超时/);
  assert.match(timeout.detail, /暂时性失败/);
  assert.match(timeout.detail, /自动短间隔重试/);

  const rate = lyrics.emptyMessage('rate_limited', true, duration);
  assert.match(rate.title, /繁忙/);
  assert.match(rate.detail, /暂时性失败/);

  const unauthorized = lyrics.emptyMessage('unauthorized', true, duration);
  assert.match(unauthorized.title, /授权/);
  assert.match(unauthorized.detail, /不支持第三方账号登录或扫码授权/);

  const localMiss = lyrics.emptyMessage('local-miss', true, duration);
  assert.match(localMiss.title, /本地未导入/);
  assert.match(localMiss.detail, /导入 LRC\/文本/);

  const ambiguous = lyrics.emptyMessage('ambiguous', true, duration);
  assert.match(ambiguous.title, /同名歌曲待选择/);
  assert.match(ambiguous.detail, /未自动选取/);

  const bindingInvalid = lyrics.emptyMessage('binding-invalid', true, duration);
  assert.match(bindingInvalid.title, /歌曲绑定失效/);

  const notFound = lyrics.emptyMessage('not-found', true, duration);
  assert.match(notFound.title, /来源未收录/);

  const legacyNotFound = lyrics.emptyMessage('not_found', true, duration);
  assert.match(legacyNotFound.title, /暂未找到/);

  const waiting = lyrics.emptyMessage('', false, duration);
  assert.equal(waiting.title, '等待点歌');
}

function testRetryClassification() {
  for (const status of ['timeout', 'rate_limited', 'unavailable', 'http_5xx', 'network_error']) {
    assert.equal(presets.shouldRetryLyrics(status), true, `${status} should be retried`);
  }
  for (const status of ['unauthorized', 'not_found', 'local-miss', 'ambiguous', 'binding-invalid', 'invalid']) {
    assert.equal(presets.shouldRetryLyrics(status), false, `${status} must not be retried`);
  }
  assert.equal(presets.planLyricsRetry('unauthorized', 1), null);
  assert.equal(presets.planLyricsRetry('timeout', 3), null, 'retries stay bounded');
}

function testScriptWiring() {
  assert.ok(script.includes("addEventListener('lyrics'"), 'overlay must listen for lyrics revision events');
  assert.ok(script.includes('lyricsRevision'), 'overlay request key must include lyricsRevision');
  assert.ok(script.includes('lyricsResponseMatchesState('), 'overlay must reject stale responses');
  assert.ok(script.includes('reconcileOverlayView('), 'overlay must reject stale state views on reconnect');
  assert.ok(script.includes('reconcileLyricsEvent('), 'overlay must reconcile SSE lyrics revisions');
  assert.ok(script.includes('normalizeLyricsPayload('), 'overlay must preserve the top-level source envelope');
  assert.ok(!script.includes('view.state.lyricsRevision ='), 'overlay must not write revision into nested state');
  assert.ok(script.includes('本地导入（仅本机）'), 'local imports must not be mislabeled as AMLL');
}

const tests = [
  ['response identity and revision', testResponseIdentity],
  ['session-scoped song key from root fields', testSongKeyUsesRootIdentity],
  ['lyrics event decision', testLyricsEventDecision],
  ['reconnect and stale revision rejection', testReconnectAndStaleRevisionRejection],
  ['source envelope preservation', testSourceEnvelopePreserved],
  ['truthful empty messages', testTruthfulEmptyMessages],
  ['retry classification', testRetryClassification],
  ['overlay script wiring', testScriptWiring],
];

for (const [name, run] of tests) {
  run();
  console.log(`ok - ${name}`);
}
console.log(`\n${tests.length} lyrics overlay revision tests passed`);
