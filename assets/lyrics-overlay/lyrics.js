import {
  DEFAULT_PRESET,
  applyPreset,
  derivePlayback,
  displayStatus,
  estimateTextUnits,
  fitLineScale,
  formatMs,
  lineProgress,
  nextReconnectDelay,
  parseOverlayOptions,
  planLyricsRetry,
  resolveDuration,
  resolvePresetConfig,
  shouldRetryLyrics,
  songTitle,
  wordProgress,
} from './overlay-presets.js';

const hasDom = typeof document !== 'undefined';
const $ = (id) => (hasDom ? document.getElementById(id) : null);
const options =
  hasDom && typeof location !== 'undefined'
    ? parseOverlayOptions(location.search)
    : { preset: null, accent: null, preview: false };
if (hasDom) {
  if (options.preview) document.body.classList.add('preview');
  document.body.dataset.preset = options.preset || DEFAULT_PRESET;
}

const els = {
  status: $('status-pill'),
  eyebrow: $('song-eyebrow'),
  title: $('song-title'),
  artist: $('song-artist'),
  cover: $('song-cover'),
  backdropCover: $('backdrop-cover'),
  durationBadge: $('duration-badge'),
  durationSource: $('duration-source'),
  progressWrap: $('progress-wrap'),
  progressFill: $('progress-fill'),
  timeCurrent: $('time-current'),
  timeTotal: $('time-total'),
  lyricsSource: $('lyrics-source'),
  queueInfo: $('queue-info'),
  playStateNote: $('play-state-note'),
  empty: $('empty-state'),
  emptyTitle: $('empty-title'),
  emptyDetail: $('empty-detail'),
  retry: $('retry-button'),
  viewport: $('lyrics-viewport'),
  track: $('lyrics-track'),
};

let view = null;
let clockOffset = 0;
let lookup = null;
let lookupKey = '';
let lookupRevision = 0;
let lookupSequence = 0;
let lines = [];
let lineElements = [];
let activeLine = -1;
let scrolledLine = -2;
let rafId = 0;
let lastPaintAt = 0;
let requestKey = '';
let activeRequestKey = '';
let lyricsRetryTimer = 0;
let lyricsFailedAttempts = 0;
let reconnectTimer = 0;
let reconnectAttempt = 0;
let lastCoverUrl = null;

const SOURCE_LABELS = {
  netease: '网易云音乐',
  library: '本地曲库',
  'amll-ttml-db': 'AMLL TTML DB',
  amll: 'AMLL TTML DB',
  unknown: '未知',
};

function setText(element, text) {
  if (element && element.textContent !== text) element.textContent = text;
}

function nowMs() {
  return Date.now() + clockOffset;
}

function stateIndicatesStartedPlayback(state) {
  if (!state || state.endedAt) return false;
  const started = state.song?.startedAt != null;
  if (state.status === 'singing') return started;
  return state.status === 'break' && state.break?.resumeTo === 'singing' && started;
}

function nestedPlaybackPosition(playback) {
  const position = playback?.position;
  if (!position || typeof position !== 'object') return null;
  if (!Object.prototype.hasOwnProperty.call(position, 'currentTimeMs')) return null;
  if (!Object.prototype.hasOwnProperty.call(position, 'observedAtMs')) return null;
  if (position.observedAtMs == null || !Number.isFinite(Number(position.observedAtMs))) {
    return null;
  }
  if (
    position.currentTimeMs != null &&
    !Number.isFinite(Number(position.currentTimeMs))
  ) {
    return null;
  }
  return position;
}

export function canonicalPlaybackFor(sourceView, now) {
  const state = sourceView?.state;
  const playback = sourceView?.playback;
  const currentId = state?.current?.itemId;
  const nested = nestedPlaybackPosition(playback);
  if (nested) {
    const itemMatches = !nested.itemId || !currentId || nested.itemId === currentId;
    const hasCurrentTime =
      nested.currentTimeMs !== null && nested.currentTimeMs !== undefined;
    const confirmedFlag =
      playback?.confirmed === true ||
      (playback?.confirmed === undefined && stateIndicatesStartedPlayback(state));
    const confirmed = confirmedFlag && itemMatches && hasCurrentTime;
    const paused =
      confirmed &&
      (typeof playback?.paused === 'boolean'
        ? playback.paused
        : state?.status === 'break' && state?.break?.resumeTo === 'singing');
    const stale = nested.stale === true;
    const observedAt = Number(nested.observedAtMs);
    const base = hasCurrentTime ? Math.max(0, Number(nested.currentTimeMs) || 0) : 0;
    const elapsed = confirmed && !paused && !stale ? Math.max(0, now - observedAt) : 0;
    const durationValue =
      nested.durationMs !== undefined ? nested.durationMs : playback?.durationMs;
    const duration = Number(durationValue);
    let songMs = confirmed ? base + elapsed : 0;
    if (confirmed && Number.isFinite(duration) && duration > 0) {
      songMs = Math.min(songMs, duration);
    }
    const seekGeneration = Number(nested.seekGeneration);
    return {
      songMs,
      singing: confirmed && !paused,
      paused,
      started: confirmed,
      source: 'canonical',
      positionSource:
        confirmed && typeof nested.positionSource === 'string'
          ? nested.positionSource
          : 'unknown',
      stale,
      seekGeneration: Number.isFinite(seekGeneration) ? seekGeneration : null,
    };
  }
  if (
    playback &&
    typeof playback === 'object' &&
    playback.currentTimeMs != null &&
    playback.observedAtMs != null &&
    Number.isFinite(Number(playback.currentTimeMs)) &&
    Number.isFinite(Number(playback.observedAtMs))
  ) {
    const itemMatches =
      !playback.itemId || !currentId || playback.itemId === currentId;
    const confirmed = playback.confirmed === true && itemMatches;
    const paused = confirmed && playback.paused === true;
    const stale = playback.stale === true;
    const observedAt = Number(playback.observedAtMs);
    const base = Math.max(0, Number(playback.currentTimeMs) || 0);
    const elapsed = confirmed && !paused && !stale ? Math.max(0, now - observedAt) : 0;
    const duration = Number(playback.durationMs);
    let songMs = confirmed ? base + elapsed : 0;
    if (confirmed && Number.isFinite(duration) && duration > 0) {
      songMs = Math.min(songMs, duration);
    }
    const seekGeneration = Number(playback.seekGeneration);
    return {
      songMs,
      singing: confirmed && !paused,
      paused,
      started: confirmed,
      source: 'canonical',
      positionSource:
        confirmed && typeof playback.positionSource === 'string'
          ? playback.positionSource
          : 'unknown',
      stale,
      seekGeneration: Number.isFinite(seekGeneration) ? seekGeneration : null,
    };
  }
  return {
    ...derivePlayback(sourceView?.state, now),
    source: 'fallback',
    positionSource: 'unknown',
    stale: false,
    seekGeneration: null,
  };
}

function canonicalPlayback(now) {
  return canonicalPlaybackFor(view, now);
}

function sourceLabel(source) {
  if (!source) return '未知';
  return SOURCE_LABELS[source] || source;
}

function currentItem() {
  return view?.state?.current || null;
}

function overlaySessionId(sourceView) {
  return String(sourceView?.sessionId ?? sourceView?.state?.sessionId ?? '');
}

function overlayLyricsRevision(sourceView) {
  const revision = Number(sourceView?.lyricsRevision);
  return Number.isFinite(revision) && revision > 0 ? revision : 0;
}

export function currentSongKey(sourceView) {
  const current = sourceView?.state?.current;
  if (!current) return '';
  const revisionKey = overlayLyricsRevision(sourceView);
  return `${overlaySessionId(sourceView)}|${current.itemId || ''}|${current.songId || ''}|${current.title || ''}|${current.value || ''}|r${revisionKey}`;
}

export function lyricsResponseMatchesState(payload, sourceView) {
  const current = sourceView?.state?.current;
  if (!current || !payload || typeof payload !== 'object') return false;
  const sessionId = overlaySessionId(sourceView);
  if (!sessionId) return false;
  const song = payload.song;
  if (!song || typeof song !== 'object') return false;
  if (String(song.sessionId || '') !== sessionId) return false;
  if (song.itemId !== current.itemId) return false;
  if ((song.rawSongId || '') !== (current.songId || '')) return false;
  if (current.songId && String(song.songId || '') !== String(current.songId)) return false;
  const responseRevision = Number(payload.lyricsRevision);
  const viewRevision = overlayLyricsRevision(sourceView);
  if (!Number.isFinite(responseRevision) || responseRevision < 0) return false;
  if (responseRevision < viewRevision) return false;
  return true;
}

export function shouldRefreshLyricsForEvent(payload, sourceView, displayedRevision) {
  const current = sourceView?.state?.current;
  if (!current || !payload || typeof payload !== 'object') return false;
  const sessionId = overlaySessionId(sourceView);
  if (!sessionId || String(payload.sessionId || '') !== sessionId) return false;
  if (!payload.itemId || payload.itemId !== current.itemId) return false;
  const revision = Number(payload.lyricsRevision);
  if (!Number.isFinite(revision)) return false;
  const rootRevision = overlayLyricsRevision(sourceView);
  const displayed = Number(displayedRevision || 0);
  return revision > displayed && revision >= rootRevision;
}

export function reconcileOverlayView(currentView, incomingView) {
  if (!incomingView || typeof incomingView !== 'object') {
    return { accepted: false, view: currentView, reason: 'invalid-view' };
  }
  if (currentView && typeof currentView === 'object') {
    const currentSession = overlaySessionId(currentView);
    const incomingSession = overlaySessionId(incomingView);
    if (currentSession && incomingSession && currentSession === incomingSession) {
      const currentRevision = Number(currentView.revision);
      const incomingRevision = Number(incomingView.revision);
      if (
        Number.isFinite(currentRevision) &&
        Number.isFinite(incomingRevision) &&
        incomingRevision < currentRevision
      ) {
        return { accepted: false, view: currentView, reason: 'stale-state-revision' };
      }
      const currentItemId = currentView.state?.current?.itemId || '';
      const incomingItemId = incomingView.state?.current?.itemId || '';
      if (
        currentItemId &&
        incomingItemId &&
        currentItemId === incomingItemId &&
        overlayLyricsRevision(incomingView) < overlayLyricsRevision(currentView)
      ) {
        return { accepted: false, view: currentView, reason: 'stale-lyrics-revision' };
      }
    }
  }
  return { accepted: true, view: incomingView, reason: '' };
}

export function reconcileLyricsEvent(currentView, payload, displayedRevision) {
  const current = currentView?.state?.current;
  const sessionId = overlaySessionId(currentView);
  if (
    !current ||
    !sessionId ||
    !payload ||
    typeof payload !== 'object' ||
    String(payload.sessionId || '') !== sessionId ||
    payload.itemId !== current.itemId
  ) {
    return { accepted: false, view: currentView, refresh: false };
  }
  const revision = Number(payload.lyricsRevision);
  if (!Number.isFinite(revision) || revision < 0) {
    return { accepted: false, view: currentView, refresh: false };
  }
  const rootRevision = overlayLyricsRevision(currentView);
  if (revision < rootRevision) {
    return { accepted: false, view: currentView, refresh: false };
  }
  const nextView =
    revision > rootRevision ? { ...currentView, lyricsRevision: revision } : currentView;
  const refresh = revision > Number(displayedRevision || 0);
  return { accepted: true, view: nextView, refresh };
}

export function normalizeLyricsPayload(payload) {
  const base =
    payload?.lookup && typeof payload.lookup === 'object' ? payload.lookup : payload || {};
  return {
    ...base,
    source: payload?.source || base.source,
  };
}

export function resolveCanonicalDuration(lookupValue, current, playback) {
  const resolved = resolveDuration(lookupValue, current);
  if (resolved.ms) return resolved;
  const canonical = Number(playback?.durationMs);
  if (Number.isFinite(canonical) && canonical > 0) {
    return {
      ms: canonical,
      source: current?.durationSource || 'library',
      status: 'known',
      note: '',
    };
  }
  return resolved;
}

function resolvedDuration() {
  const playback = view?.playback;
  const position = playback?.position;
  const canonical =
    position &&
    typeof position === 'object' &&
    Object.prototype.hasOwnProperty.call(position, 'durationMs')
      ? position
      : playback;
  return resolveCanonicalDuration(lookup, currentItem(), canonical);
}

function artistText(item) {
  const metadataArtists = lookup?.metadata?.artists;
  if (Array.isArray(metadataArtists) && metadataArtists.length) return metadataArtists.join(' / ');
  if (item?.credit?.artist) return item.credit.artist;
  if (item?.artist) return item.artist;
  return '—';
}

function safeCoverUrl(value) {
  if (typeof value !== 'string') return '';
  const trimmed = value.trim();
  if (!/^(https?:\/\/|\/|data:image\/)/.test(trimmed)) return '';
  return trimmed.replace(/["\\\r\n]/g, '');
}

function renderCover(current) {
  if (!els.cover) return;
  const url = safeCoverUrl(current?.cover);
  if (url === lastCoverUrl) return;
  lastCoverUrl = url;
  if (url) {
    const cssUrl = `url("${url}")`;
    els.cover.style.backgroundImage = cssUrl;
    els.cover.classList.add('has-image');
    if (els.backdropCover) {
      els.backdropCover.style.setProperty('--ly-cover-image', cssUrl);
      els.backdropCover.classList.add('has-image');
    }
  } else {
    els.cover.style.backgroundImage = '';
    els.cover.classList.remove('has-image');
    if (els.backdropCover) {
      els.backdropCover.style.removeProperty('--ly-cover-image');
      els.backdropCover.classList.remove('has-image');
    }
  }
}

function renderSongCard(state) {
  const current = state?.current || null;
  const status = displayStatus(state);
  els.status.dataset.status = status.key;
  setText(els.status, status.label);
  setText(els.eyebrow, status.key === 'singing' || status.key === 'paused' ? 'NOW SINGING' : 'UP NEXT');
  setText(els.title, songTitle(current));
  setText(els.artist, artistText(current));
  renderCover(current);

  const duration = resolvedDuration();
  if (duration.ms) {
    setText(els.durationBadge, `时长 ${formatMs(duration.ms)}`);
    setText(els.timeTotal, formatMs(duration.ms));
    els.progressWrap.classList.remove('unknown');
  } else {
    setText(els.durationBadge, '时长未知');
    setText(els.timeTotal, '时长未知');
    els.progressWrap.classList.add('unknown');
  }
  setText(els.durationSource, `来源：${sourceLabel(duration.source)}`);

  const queue = Array.isArray(state?.queue) ? state.queue : [];
  const currentIndex = current ? queue.findIndex((item) => item.itemId === current.itemId) : -1;
  const upcoming = currentIndex >= 0 ? Math.max(0, queue.length - currentIndex - 1) : queue.length;
  setText(els.queueInfo, current ? `队列还有 ${upcoming} 首` : '');

  let note = '';
  if (current && !status.key.match(/singing|paused/)) {
    note = '当前只是已入队，尚未开唱；歌词将在实际开唱后按进度高亮。';
  } else if (status.key === 'paused') {
    note = '演唱已暂停，歌词高亮停留在暂停位置。';
  } else if (current && duration.ms === null) {
    note = '未获取到可验证的歌曲时长，因此不显示虚假的总时长或进度比例。';
  }
  els.playStateNote.hidden = !note;
  setText(els.playStateNote, note);

  const lyrics = lookup?.lyrics;
  if (lyrics) {
    const isLocal = lyrics.provider === 'local-import';
    const isNetease = lyrics.provider === 'netease';
    const provider = isLocal ? 'local-import' : isNetease ? 'netease' : 'amll';
    const providerLabel = isLocal ? '本地导入（仅本机）' : isNetease ? '网易云歌词' : 'AMLL TTML DB';
    const type = lyrics.wordSynced ? '逐词' : '逐行';
    const format = (lyrics.format || '').toUpperCase();
    els.lyricsSource.hidden = false;
    els.lyricsSource.dataset.source = provider;
    setText(
      els.lyricsSource,
      `${providerLabel} · ${format || type}${lookup?.cached ? ' · 缓存' : ''}`,
    );
  } else {
    els.lyricsSource.hidden = true;
  }
}

export function emptyMessage(status, hasCurrent, duration, source) {
  const kind = String(status || '').trim().toLowerCase();
  const map = {
    not_found: '暂未找到这首歌的可验证歌词',
    'not-found': '来源未收录这首歌的可验证歌词',
    local_miss: '本地未导入歌词',
    'local-miss': '本地未导入歌词',
    ambiguous: '同名歌曲待选择',
    'binding-invalid': '歌曲绑定失效',
    unauthorized: '歌词来源需要授权',
    timeout: '歌词服务响应超时',
    rate_limited: '歌词服务繁忙，请稍后重试',
    'rate-limited': '歌词服务繁忙，请稍后重试',
    unavailable: '歌词服务暂不可用',
    http_5xx: '歌词服务暂不可用',
    http_4xx: '歌词服务暂不可用',
    invalid: '歌词来源返回了无法解析的内容',
  };
  let title = map[kind] || (hasCurrent ? '正在查找歌词…' : '等待点歌');
  let detail = '';
  if (!hasCurrent) {
    detail = '开唱或入队后，这里会显示当前歌曲与同步歌词。';
  } else if (!duration.ms) {
    detail = '歌曲时长尚未获取，暂不显示总进度；当前歌词仍可继续使用';
  } else if (kind === 'not_found' || kind === 'not-found') {
    detail = '当前歌曲会继续显示；可稍后重试，或在曲库中补充歌手信息以提高匹配准确度。';
  } else if (kind === 'local_miss' || kind === 'local-miss') {
    detail = '当前歌曲还没有本地导入歌词；可在舟粥电台导入 LRC/文本，或点击重试查询公共只读来源。';
  } else if (kind === 'ambiguous') {
    detail = '曲库中有多首同名歌曲，未自动选取；请在原生控制台选择候选后重试。';
  } else if (kind === 'binding-invalid') {
    detail = '队列中的 songId 在曲库中未找到；请在原生控制台重新绑定歌曲。';
  } else if (kind === 'unauthorized') {
    detail = '当前版本不支持第三方账号登录或扫码授权，请使用本地导入或公共只读来源。';
  } else if (
    kind === 'timeout' ||
    kind === 'rate_limited' ||
    kind === 'rate-limited' ||
    kind === 'unavailable' ||
    kind === 'http_5xx' ||
    kind === 'http_4xx' ||
    kind === 'network' ||
    kind === 'network_error'
  ) {
    detail = '这是暂时性失败，会自动短间隔重试；当前歌曲信息不受影响。';
  } else {
    detail = '歌词为空或缺少可用的时间轴，无法进行同步高亮。';
  }
  return { title, detail };
}

function showEmpty(title, detail, retry) {
  els.viewport.hidden = true;
  els.empty.hidden = false;
  setText(els.emptyTitle, title);
  setText(els.emptyDetail, detail);
  els.retry.hidden = !retry;
  els.track.replaceChildren();
  lineElements = [];
  lines = [];
  activeLine = -1;
  scrolledLine = -2;
}

function buildLineElement(line, index) {
  const element = document.createElement('div');
  element.className = 'lyric-line';
  element.dataset.index = String(index);
  element.dataset.amllRole = 'lyric-line';
  const main = document.createElement('div');
  main.className = 'line-main';
  main.dataset.amllRole = 'lyric-main';
  if (Array.isArray(line.words) && line.words.length) {
    for (const word of line.words) {
      const span = document.createElement('span');
      span.className = 'word upcoming';
      span.textContent = word.text || '';
      span.dataset.start = String(Number(word.startMs) || 0);
      span.dataset.end = String(Number(word.endMs) || 0);
      span.dataset.amllRole = 'lyric-word';
      main.appendChild(span);
    }
  } else {
    main.textContent = line.text || '';
  }
  element.appendChild(main);
  if (line.translation) {
    const translation = document.createElement('div');
    translation.className = 'line-translation';
    translation.textContent = line.translation;
    translation.dataset.amllRole = 'translation';
    element.appendChild(translation);
  }
  if (line.roman) {
    const roman = document.createElement('div');
    roman.className = 'line-roman';
    roman.textContent = line.roman;
    roman.dataset.amllRole = 'roman';
    element.appendChild(roman);
  }
  return element;
}

function fitLines() {
  if (!lineElements.length) return;
  const width = els.viewport.clientWidth || window.innerWidth || 1080;
  for (let index = 0; index < lineElements.length; index += 1) {
    const element = lineElements[index];
    const text = lines[index]?.text || element.querySelector('.line-main')?.textContent || '';
    const fit = fitLineScale(estimateTextUnits(text), width);
    element.dataset.fit = fit.level;
    element.style.setProperty('--ly-line-scale', String(fit.scale));
  }
  scrolledLine = -2;
}

function renderLyrics() {
  const current = currentItem();
  const duration = resolvedDuration();
  const documentLines = Array.isArray(lookup?.lyrics?.lines) ? lookup.lyrics.lines : [];
  const timed = documentLines.some((line) => Number(line.endMs) > Number(line.startMs));
  if (!current) {
    const message = emptyMessage('', false, duration);
    showEmpty(message.title, message.detail, false);
    return;
  }
  if (!lookup) {
    showEmpty('正在查找歌词…', '正在按规范化歌名与歌手查询歌词和歌曲信息。', false);
    return;
  }
  if (!documentLines.length || !timed) {
    const sourceKind = lookup?.source?.kind;
    const baseStatus = lookup.lyricsStatus || (documentLines.length ? 'invalid' : 'not_found');
    const status =
      sourceKind && !['none', 'provider', 'fixture', 'empty'].includes(sourceKind)
        ? sourceKind
        : baseStatus;
    const message = emptyMessage(
      documentLines.length ? 'invalid' : status,
      true,
      duration,
      lookup?.source,
    );
    showEmpty(message.title, message.detail, true);
    return;
  }
  lines = documentLines
    .map((line) => ({
      ...line,
      startMs: Math.max(0, Number(line.startMs) || 0),
      endMs: Math.max(0, Number(line.endMs) || 0),
    }))
    .sort((left, right) => left.startMs - right.startMs);
  els.empty.hidden = true;
  els.viewport.hidden = false;
  els.track.replaceChildren(...lines.map(buildLineElement));
  lineElements = Array.from(els.track.children);
  activeLine = -1;
  scrolledLine = -2;
  fitLines();
  paint(true);
}

function activeLineAt(songMs) {
  let found = -1;
  for (let index = 0; index < lines.length; index += 1) {
    if (lines[index].startMs <= songMs) found = index;
    else break;
  }
  return found;
}

function scrollToLine(index) {
  if (index === scrolledLine) return;
  scrolledLine = index;
  if (index < 0 || !lineElements[index]) {
    els.track.style.transform = 'translate3d(0, 0, 0)';
    return;
  }
  const element = lineElements[index];
  const viewportHeight = els.viewport.clientHeight;
  const maxScroll = Math.max(0, els.track.scrollHeight - viewportHeight);
  const styles = getComputedStyle(els.viewport);
  const focus = Number.parseFloat(styles.getPropertyValue('--ly-focus-ratio')) || 0.46;
  const raw = element.offsetTop - viewportHeight * focus + element.offsetHeight * 0.5;
  const target = Math.max(0, Math.min(maxScroll, raw));
  els.track.style.transform = `translate3d(0, ${-target}px, 0)`;
}

function updateWordClasses(lineIndex, songMs) {
  if (lineIndex < 0) return;
  const element = lineElements[lineIndex];
  if (!element) return;
  const words = element.querySelectorAll('.word');
  for (const word of words) {
    const start = Number(word.dataset.start) || 0;
    const end = Number(word.dataset.end) || 0;
    let state = 'upcoming';
    if (end > 0 && songMs >= end) state = 'past';
    else if (songMs >= start) state = 'active';
    if (!word.classList.contains(state)) {
      word.classList.remove('past', 'active', 'upcoming');
      word.classList.add(state);
    }
    const progress = state === 'past' ? 100 : state === 'active' ? wordProgress({ startMs: start, endMs: end }, songMs) : 0;
    word.style.setProperty('--ly-word-progress', `${progress.toFixed(1)}%`);
  }
}

function paint(force = false) {
  if (!view?.state) return;
  const state = view.state;
  const playback = canonicalPlayback(nowMs());
  const duration = resolvedDuration();
  const songMs = duration.ms ? Math.min(playback.songMs, duration.ms) : playback.songMs;
  document.body.dataset.playbackSource = playback.source;
  document.body.dataset.positionSource = playback.positionSource || 'unknown';
  document.body.dataset.positionStale = playback.stale === true ? 'true' : 'false';
  document.body.dataset.seekGeneration =
    playback.seekGeneration == null ? '0' : String(playback.seekGeneration);
  renderSongCard(state);
  const percent = duration.ms ? Math.max(0, Math.min(100, (songMs / duration.ms) * 100)) : 0;
  els.progressFill.style.width = `${percent}%`;
  els.timeCurrent.textContent = formatMs(playback.started ? songMs : 0);

  if (!lines.length) return;
  const nextActive = playback.started ? activeLineAt(songMs) : -1;
  if (nextActive !== activeLine || force) {
    activeLine = nextActive;
    for (let index = 0; index < lineElements.length; index += 1) {
      const element = lineElements[index];
      const isActive = index === activeLine;
      element.classList.toggle('active', isActive);
      element.classList.toggle('past', activeLine >= 0 && index < activeLine);
      element.classList.toggle('near', Math.abs(index - activeLine) === 1 || (activeLine < 0 && index < 3));
      if (!isActive) element.style.setProperty('--ly-line-progress', '0%');
    }
    scrollToLine(activeLine >= 0 ? activeLine : 0);
  }
  if (activeLine >= 0) {
    updateWordClasses(activeLine, songMs);
    const activeElement = lineElements[activeLine];
    if (activeElement) {
      activeElement.style.setProperty('--ly-line-progress', `${lineProgress(lines[activeLine], songMs).toFixed(1)}%`);
    }
  }
}

function scheduleFrame() {
  cancelAnimationFrame(rafId);
  rafId = 0;
  if (!view?.state || document.hidden) return;
  const playback = canonicalPlayback(nowMs());
  if (!playback.singing || playback.stale) return;
  const tick = (timestamp) => {
    if (!view?.state || document.hidden) {
      rafId = 0;
      return;
    }
    if (timestamp - lastPaintAt >= 33) {
      lastPaintAt = timestamp;
      paint(false);
    }
    rafId = requestAnimationFrame(tick);
  };
  rafId = requestAnimationFrame(tick);
}

function clearLyricsRetry() {
  if (!lyricsRetryTimer) return;
  clearTimeout(lyricsRetryTimer);
  lyricsRetryTimer = 0;
}

function resetLyricsRetry() {
  clearLyricsRetry();
  lyricsFailedAttempts = 0;
}

function lyricsStatusFromHttp(status) {
  if (status === 408) return 'timeout';
  if (status === 429) return 'rate_limited';
  if (status >= 500) return 'http_5xx';
  if (status >= 400 && status < 500) return 'http_4xx';
  return 'unavailable';
}

function scheduleLyricsRetry(status, key) {
  if (!shouldRetryLyrics(status)) {
    resetLyricsRetry();
    return;
  }
  const nextAttempt = lyricsFailedAttempts + 1;
  const delay = planLyricsRetry(status, nextAttempt);
  clearLyricsRetry();
  lyricsFailedAttempts = nextAttempt;
  if (delay == null) return;
  lyricsRetryTimer = setTimeout(() => {
    lyricsRetryTimer = 0;
    if (key !== currentSongKey(view)) return;
    requestLyrics(true, true);
  }, delay);
}

async function requestLyrics(force = false, auto = false) {
  const key = currentSongKey(view);
  if (!key) {
    resetLyricsRetry();
    lookup = null;
    lookupKey = '';
    requestKey = '';
    activeRequestKey = '';
    renderSongCard(view?.state);
    renderLyrics();
    scheduleFrame();
    return;
  }
  if (!force && key === lookupKey && lookup) {
    renderLyrics();
    return;
  }
  if (!force && key === requestKey) return;
  if (auto && activeRequestKey === key) return;
  const keyChanged = key !== lookupKey;
  if (keyChanged || (force && !auto)) resetLyricsRetry();
  requestKey = key;
  if (!auto && (keyChanged || force)) {
    lookupKey = key;
    lookup = null;
    lookupRevision = 0;
    renderLyrics();
  } else {
    lookupKey = key;
  }
  const sequence = ++lookupSequence;
  activeRequestKey = key;
  try {
    const response = await fetch('/lyrics/current', { cache: 'no-store' });
    if (!response.ok) {
      const error = new Error(`HTTP ${response.status}`);
      error.lyricsStatus = lyricsStatusFromHttp(response.status);
      throw error;
    }
    const payload = await response.json();
    if (sequence !== lookupSequence || key !== currentSongKey(view)) return;
    if (!lyricsResponseMatchesState(payload, view)) return;
    const revision = Number(payload.lyricsRevision);
    if (!Number.isFinite(revision) || revision < lookupRevision) return;
    lookup = normalizeLyricsPayload(payload);
    lookupRevision = revision;
    if (revision > overlayLyricsRevision(view)) {
      view = { ...view, lyricsRevision: revision };
      lookupKey = currentSongKey(view);
      requestKey = lookupKey;
    }
    const status = lookup?.lyricsStatus || '';
    if (lookup?.lyrics || status === 'found') {
      resetLyricsRetry();
    } else {
      scheduleLyricsRetry(status, currentSongKey(view));
    }
  } catch (error) {
    if (sequence !== lookupSequence || key !== currentSongKey(view)) return;
    const status = error?.lyricsStatus || 'unavailable';
    lookup = {
      lyrics: null,
      lyricsStatus: status,
      duration: { durationMs: null, source: 'unknown', status: 'unknown', note: String(error?.message || error) },
    };
    scheduleLyricsRetry(status, currentSongKey(view));
  } finally {
    if (sequence === lookupSequence) activeRequestKey = '';
  }
  renderLyrics();
  renderSongCard(view?.state);
  scheduleFrame();
}

function updateView(nextView) {
  const reconciled = reconcileOverlayView(view, nextView);
  if (!reconciled.accepted) return;
  view = reconciled.view;
  const serverTime = Number(view.serverTime ?? view.playback?.observedAtMs);
  if (Number.isFinite(serverTime) && serverTime > 0) clockOffset = serverTime - Date.now();
  document.body.classList.toggle('overlay-hidden', !!view.state?.hidden);
  const key = currentSongKey(view);
  renderSongCard(view.state);
  if (key !== lookupKey) {
    requestLyrics(false);
  } else {
    renderLyrics();
    paint(true);
    scheduleFrame();
  }
}

async function loadPresetConfig() {
  for (const url of ['/lyrics/config', './presets.json']) {
    try {
      const response = await fetch(url, { cache: 'no-store' });
      if (!response.ok) continue;
      const config = await response.json();
      if (config && Array.isArray(config.presets)) return config;
    } catch {
      // Fall through to the static config or the CSS preset defaults.
    }
  }
  return null;
}

async function setupPreset() {
  const config = await loadPresetConfig();
  const resolved = resolvePresetConfig(config, options.preset);
  applyPreset(document.body, resolved.preset, { accent: options.accent });
  document.body.dataset.preset = resolved.preset.id;
  scrolledLine = -2;
  scrollToLine(activeLine >= 0 ? activeLine : 0);
}

async function fallbackState() {
  if (view) return;
  try {
    const response = await fetch('/state', { cache: 'no-store' });
    if (response.ok) updateView(await response.json());
  } catch {
    showEmpty('无法连接到主程序', '请确认舟粥电台已启动，然后刷新此叠层。', true);
  }
}

function connect() {
  if (reconnectTimer) {
    clearTimeout(reconnectTimer);
    reconnectTimer = 0;
  }
  const events = new EventSource('/events');
  events.addEventListener('open', () => {
    reconnectAttempt = 0;
  });
  events.addEventListener('state', (event) => {
    reconnectAttempt = 0;
    try {
      updateView(JSON.parse(event.data));
    } catch {
      // Ignore malformed intermediate frames; the next SSE state replaces them.
    }
  });
  events.addEventListener('lyrics', (event) => {
    reconnectAttempt = 0;
    let payload;
    try {
      payload = JSON.parse(event.data);
    } catch {
      return;
    }
    const reconciled = reconcileLyricsEvent(view, payload, lookupRevision);
    if (!reconciled.accepted) return;
    view = reconciled.view;
    if (!reconciled.refresh) return;
    resetLyricsRetry();
    requestLyrics(true, true);
  });
  events.addEventListener('error', () => {
    if (events.readyState !== EventSource.CLOSED) return;
    events.close();
    if (reconnectTimer) return;
    const delay = nextReconnectDelay(++reconnectAttempt);
    reconnectTimer = setTimeout(() => {
      reconnectTimer = 0;
      connect();
    }, delay);
  });
}

if (hasDom && typeof window !== 'undefined') {
  els.retry.addEventListener('click', () => {
    requestLyrics(true);
  });

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    } else {
      paint(true);
      scheduleFrame();
    }
  });

  window.addEventListener('resize', () => {
    fitLines();
    scrollToLine(activeLine >= 0 ? activeLine : 0);
  });

  setupPreset();
  fallbackState();
  connect();
  renderSongCard(null);
  renderLyrics();
}
