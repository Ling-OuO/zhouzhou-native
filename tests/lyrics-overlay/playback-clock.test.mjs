import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const lyricsPath = path.join(root, 'assets', 'lyrics-overlay', 'lyrics.js');
const lyricsSource = readFileSync(lyricsPath, 'utf8');
const { canonicalPlaybackFor, resolveCanonicalDuration } = await import(
  pathToFileURL(lyricsPath).href
);

function viewWith(playback, state = { current: { itemId: 'q_1' } }) {
  return { state, playback };
}

function testQueuedIsNotPlayback() {
  const view = viewWith({
    confirmed: false,
    paused: false,
    currentTimeMs: 0,
    durationMs: 269_000,
    positionSource: 'unknown',
    observedAtMs: 8_000,
    itemId: 'q_1',
  });
  const playback = canonicalPlaybackFor(view, 20_000);
  assert.equal(playback.singing, false);
  assert.equal(playback.started, false);
  assert.equal(playback.songMs, 0);
  assert.equal(playback.source, 'canonical');
  assert.equal(playback.positionSource, 'unknown');
}

function testSingingExtrapolatesFromCanonicalClock() {
  const view = viewWith({
    confirmed: true,
    paused: false,
    currentTimeMs: 5_000,
    durationMs: 269_000,
    positionSource: 'host-clock',
    observedAtMs: 8_000,
    itemId: 'q_1',
  });
  const playback = canonicalPlaybackFor(view, 10_000);
  assert.equal(playback.singing, true);
  assert.equal(playback.started, true);
  assert.equal(playback.paused, false);
  assert.equal(playback.songMs, 7_000);
  assert.equal(playback.source, 'canonical');
  assert.equal(playback.positionSource, 'host-clock');
}

function testPausedFreezesAtCanonicalPosition() {
  const view = viewWith({
    confirmed: true,
    paused: true,
    currentTimeMs: 6_000,
    durationMs: 269_000,
    positionSource: 'host-clock',
    observedAtMs: 15_000,
    itemId: 'q_1',
  });
  const playback = canonicalPlaybackFor(view, 30_000);
  assert.equal(playback.paused, true);
  assert.equal(playback.singing, false);
  assert.equal(playback.started, true);
  assert.equal(playback.songMs, 6_000);
}

function testMismatchedItemAndEndedStateAreNotPlayback() {
  const mismatch = viewWith(
    {
      confirmed: true,
      paused: false,
      currentTimeMs: 5_000,
      durationMs: 269_000,
      positionSource: 'host-clock',
      observedAtMs: 8_000,
      itemId: 'old-item',
    },
    { current: { itemId: 'q_1' } },
  );
  const stale = canonicalPlaybackFor(mismatch, 10_000);
  assert.equal(stale.singing, false);
  assert.equal(stale.started, false);
  assert.equal(stale.songMs, 0);
  assert.equal(stale.positionSource, 'unknown');

  const ended = viewWith(
    {
      confirmed: false,
      paused: false,
      currentTimeMs: 0,
      durationMs: 269_000,
      positionSource: 'unknown',
      observedAtMs: 25_000,
      itemId: 'q_1',
    },
    { current: { itemId: 'q_1' }, endedAt: 19_000 },
  );
  const afterEnd = canonicalPlaybackFor(ended, 30_000);
  assert.equal(afterEnd.singing, false);
  assert.equal(afterEnd.started, false);
  assert.equal(afterEnd.songMs, 0);
}

function testUnknownDurationAndKnownDurationClamp() {
  const unknownView = viewWith({
    confirmed: true,
    paused: false,
    currentTimeMs: 297_000,
    durationMs: null,
    positionSource: 'host-clock',
    observedAtMs: 300_000,
    itemId: 'q_1',
  });
  const unknown = canonicalPlaybackFor(unknownView, 300_000);
  assert.equal(unknown.songMs, 297_000);
  assert.ok(unknown.songMs > 240_000, 'unknown duration must not clamp at 4:00');
  assert.equal(resolveCanonicalDuration(null, {}, unknownView.playback).ms, null);

  const clampedView = viewWith({
    confirmed: true,
    paused: false,
    currentTimeMs: 6_000,
    durationMs: 6_000,
    positionSource: 'host-clock',
    observedAtMs: 20_000,
    itemId: 'q_1',
  });
  const clamped = canonicalPlaybackFor(clampedView, 30_000);
  assert.equal(clamped.songMs, 6_000);
}

function testLegacyFallbackStillWorks() {
  const legacy = {
    state: {
      status: 'singing',
      startedAt: 1_000,
      current: { itemId: 'q_1' },
      song: { startedAt: 5_000, pausedAcc: 1_000 },
    },
  };
  const playback = canonicalPlaybackFor(legacy, 10_000);
  assert.equal(playback.source, 'fallback');
  assert.equal(playback.singing, true);
  assert.equal(playback.songMs, 4_000);
  assert.equal(playback.positionSource, 'unknown');
}

function testDurationResolutionAndSourceContract() {
  const unknown = resolveCanonicalDuration(
    { duration: { durationMs: null, source: 'unknown', status: 'unknown' } },
    {},
    { durationMs: null },
  );
  assert.equal(unknown.ms, null);
  assert.notEqual(unknown.ms, 240_000);

  const fromCanonical = resolveCanonicalDuration(null, {}, { durationMs: 269_000 });
  assert.equal(fromCanonical.ms, 269_000);
  assert.equal(fromCanonical.status, 'known');

  const fromLookup = resolveCanonicalDuration(
    { duration: { durationMs: 186_000, source: 'netease', status: 'known' } },
    { durationMs: 269_000 },
    { durationMs: 269_000 },
  );
  assert.equal(fromLookup.ms, 186_000);
  assert.equal(fromLookup.source, 'netease');

  for (const token of ['currentTimeMs', 'observedAtMs', 'positionSource', 'durationMs', 'playbackSource']) {
    assert.ok(lyricsSource.includes(token), `lyrics.js must consume canonical ${token}`);
  }
  assert.ok(lyricsSource.includes('positionStale'), 'lyrics.js must mark stale playback');
  assert.ok(lyricsSource.includes('seekGeneration'), 'lyrics.js must expose seek generation');
  assert.ok(
    lyricsSource.includes('dataset.positionStale') &&
      lyricsSource.includes('dataset.seekGeneration'),
    'lyrics.js must write stale and seek generation datasets',
  );
  assert.ok(!lyricsSource.includes('240000') && !lyricsSource.includes('240_000'));
  assert.ok(!lyricsSource.includes('audio-clock'), 'overlay must not claim an audio clock');
}

function testNestedPositionTakesPriority() {
  const view = viewWith({
    confirmed: true,
    paused: false,
    currentTimeMs: 0,
    durationMs: 999_000,
    positionSource: 'unknown',
    observedAtMs: 1_000,
    itemId: 'q_1',
    position: {
      itemId: 'q_1',
      songId: 'library-1',
      currentTimeMs: 5_000,
      durationMs: 269_000,
      positionSource: 'host-clock',
      observedAtMs: 10_000,
      seekGeneration: 4,
      stale: false,
      seekSupported: false,
    },
  });
  const playback = canonicalPlaybackFor(view, 13_000);
  assert.equal(playback.source, 'canonical');
  assert.equal(playback.songMs, 8_000);
  assert.equal(playback.positionSource, 'host-clock');
  assert.equal(playback.seekGeneration, 4);
  assert.equal(playback.stale, false);
}

function testNestedStaleDoesNotExtrapolate() {
  const view = viewWith({
    confirmed: true,
    paused: false,
    position: {
      itemId: 'q_1',
      currentTimeMs: 5_000,
      durationMs: 269_000,
      positionSource: 'host-clock',
      observedAtMs: 10_000,
      seekGeneration: 2,
      stale: true,
      seekSupported: false,
    },
  });
  const playback = canonicalPlaybackFor(view, 30_000);
  assert.equal(playback.source, 'canonical');
  assert.equal(playback.songMs, 5_000);
  assert.equal(playback.stale, true);
  assert.equal(playback.started, true);
  assert.equal(playback.singing, true);
}

function testNestedAudioClockPassesThrough() {
  const view = viewWith({
    confirmed: true,
    paused: false,
    position: {
      itemId: 'q_1',
      currentTimeMs: 18_342,
      durationMs: 269_000,
      positionSource: 'audio-clock',
      observedAtMs: 10_000,
      seekGeneration: 9,
      stale: false,
      seekSupported: false,
    },
  });
  const playback = canonicalPlaybackFor(view, 12_000);
  assert.equal(playback.songMs, 20_342);
  assert.equal(playback.positionSource, 'audio-clock');
  assert.equal(playback.seekGeneration, 9);
  assert.equal(playback.stale, false);
}

function testNestedNullPositionIsNotPlayback() {
  const view = viewWith({
    confirmed: true,
    paused: false,
    currentTimeMs: 5_000,
    observedAtMs: 10_000,
    positionSource: 'host-clock',
    itemId: 'q_1',
    position: {
      itemId: 'q_1',
      currentTimeMs: null,
      durationMs: null,
      positionSource: 'unknown',
      observedAtMs: 10_000,
      seekGeneration: 3,
      stale: false,
      seekSupported: false,
    },
  });
  const playback = canonicalPlaybackFor(view, 12_000);
  assert.equal(playback.source, 'canonical');
  assert.equal(playback.singing, false);
  assert.equal(playback.started, false);
  assert.equal(playback.songMs, 0);
  assert.equal(playback.positionSource, 'unknown');
}

function testNestedItemMismatchIsRejected() {
  const view = viewWith({
    confirmed: true,
    paused: false,
    position: {
      itemId: 'old-item',
      currentTimeMs: 5_000,
      durationMs: 269_000,
      positionSource: 'host-clock',
      observedAtMs: 10_000,
      stale: false,
    },
  });
  const playback = canonicalPlaybackFor(view, 12_000);
  assert.equal(playback.singing, false);
  assert.equal(playback.started, false);
  assert.equal(playback.songMs, 0);
  assert.equal(playback.positionSource, 'unknown');
}

function testNestedUnknownDurationIsNotClamped() {
  const position = {
    itemId: 'q_1',
    currentTimeMs: 297_000,
    durationMs: null,
    positionSource: 'host-clock',
    observedAtMs: 300_000,
    stale: false,
  };
  const view = viewWith({
    confirmed: true,
    paused: false,
    position,
  });
  const playback = canonicalPlaybackFor(view, 300_000);
  assert.equal(playback.songMs, 297_000);
  assert.ok(playback.songMs > 240_000, 'unknown duration must not clamp at 4:00');
  assert.equal(resolveCanonicalDuration(null, {}, position).ms, null);
}

const tests = [
  ['queued is not playback', testQueuedIsNotPlayback],
  ['singing canonical clock', testSingingExtrapolatesFromCanonicalClock],
  ['paused canonical clock', testPausedFreezesAtCanonicalPosition],
  ['mismatched item and ended state', testMismatchedItemAndEndedStateAreNotPlayback],
  ['unknown duration and clamp', testUnknownDurationAndKnownDurationClamp],
  ['legacy fallback', testLegacyFallbackStillWorks],
  ['duration resolution and source contract', testDurationResolutionAndSourceContract],
  ['nested position takes priority', testNestedPositionTakesPriority],
  ['nested stale does not extrapolate', testNestedStaleDoesNotExtrapolate],
  ['nested audio clock passes through', testNestedAudioClockPassesThrough],
  ['nested null position is not playback', testNestedNullPositionIsNotPlayback],
  ['nested item mismatch is rejected', testNestedItemMismatchIsRejected],
  ['nested unknown duration is not clamped', testNestedUnknownDurationIsNotClamped],
];

for (const [name, test] of tests) {
  test();
  console.log(`ok - ${name}`);
}
console.log(`${tests.length} playback clock tests passed`);
