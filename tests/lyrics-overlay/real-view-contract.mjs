import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const lyrics = await import(
  pathToFileURL(path.join(root, 'assets', 'lyrics-overlay', 'lyrics.js')).href
);
const bundle = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const { initialState, httpInitialState, finalState, lyricsEvent, oldLookup, newLookup } =
  bundle;

assert.equal(typeof initialState.sessionId, 'string');
assert.ok(initialState.sessionId.length > 0, 'real SSE state must carry root sessionId');
assert.equal(initialState.state.sessionId, initialState.sessionId);
assert.equal(initialState.state.lyricsRevision, undefined, 'revision is root-only');
assert.equal(initialState.lyricsRevision, 0);
assert.ok(Number.isFinite(initialState.revision), 'real state must carry root state revision');

assert.equal(httpInitialState.sessionId, initialState.sessionId);
assert.equal(httpInitialState.lyricsRevision, 0);
assert.equal(
  lyrics.currentSongKey(httpInitialState),
  lyrics.currentSongKey(initialState),
  'GET /state and initial SSE state must produce the same overlay key',
);

assert.equal(finalState.sessionId, initialState.sessionId);
assert.equal(finalState.state.current.itemId, initialState.state.current.itemId);
assert.equal(finalState.state.lyricsRevision, undefined, 'revision is root-only after import');
assert.equal(finalState.lyricsRevision, 1);

assert.equal(
  lyricsEvent.sessionId,
  initialState.sessionId,
  'real SSE lyrics event must carry sessionId',
);
assert.equal(lyricsEvent.itemId, initialState.state.current.itemId);
assert.equal(lyricsEvent.lyricsRevision, finalState.lyricsRevision);
assert.equal(lyricsEvent.lyricsRevision, newLookup.lyricsRevision);

assert.equal(lyrics.lyricsResponseMatchesState(oldLookup, initialState), true);
assert.equal(
  lyrics.lyricsResponseMatchesState(oldLookup, finalState),
  false,
  'a pre-import response with an old revision must not replace the current view',
);
assert.equal(lyrics.lyricsResponseMatchesState(newLookup, finalState), true);

const initialKey = lyrics.currentSongKey(initialState);
const finalKey = lyrics.currentSongKey(finalState);
assert.notEqual(initialKey, finalKey, 'revision bump must force a new overlay lookup');

const eventApplied = lyrics.reconcileLyricsEvent(initialState, lyricsEvent, 0);
assert.equal(eventApplied.accepted, true);
assert.equal(eventApplied.refresh, true);
assert.equal(eventApplied.view.lyricsRevision, finalState.lyricsRevision);
assert.equal(eventApplied.view.state.lyricsRevision, undefined);

const staleEvent = lyrics.reconcileLyricsEvent(
  eventApplied.view,
  { ...lyricsEvent, lyricsRevision: 0 },
  0,
);
assert.equal(staleEvent.accepted, false, 'stale old SSE lyrics event must be ignored');
assert.equal(staleEvent.refresh, false);
assert.equal(staleEvent.view.lyricsRevision, finalState.lyricsRevision);

const reconnect = lyrics.reconcileOverlayView(initialState, finalState);
assert.equal(
  reconnect.accepted,
  true,
  'reconnect state with a newer root revision must be accepted',
);
assert.notEqual(lyrics.currentSongKey(reconnect.view), initialKey);
assert.equal(reconnect.view.lyricsRevision, finalState.lyricsRevision);

const staleStateAfterEvent = lyrics.reconcileOverlayView(eventApplied.view, initialState);
assert.equal(
  staleStateAfterEvent.accepted,
  false,
  'an old state frame must not lower lyricsRevision',
);
assert.equal(staleStateAfterEvent.view.lyricsRevision, finalState.lyricsRevision);
assert.equal(lyrics.currentSongKey(staleStateAfterEvent.view), finalKey);

const reconnectedOldState = lyrics.reconcileOverlayView(finalState, initialState);
assert.equal(reconnectedOldState.accepted, false);

const otherSession = {
  ...finalState,
  sessionId: 'other-session',
  state: { ...finalState.state, sessionId: 'other-session' },
};
assert.notEqual(
  lyrics.currentSongKey(finalState),
  lyrics.currentSongKey(otherSession),
  'q_N identity in another session must produce a distinct overlay key',
);

assert.equal(lyrics.shouldRefreshLyricsForEvent(lyricsEvent, initialState, 0), true);
assert.equal(lyrics.shouldRefreshLyricsForEvent(lyricsEvent, finalState, 1), false);
assert.equal(
  lyrics.shouldRefreshLyricsForEvent({ ...lyricsEvent, lyricsRevision: 0 }, finalState, 0),
  false,
);

console.log(
  'ok - real serialized server View/SSE payloads satisfy overlay JS revision contract',
);
