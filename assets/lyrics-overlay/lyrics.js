const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);
if (params.get('preview') === '1') document.body.classList.add('preview');

const els = {
  status: $('status-pill'),
  eyebrow: $('song-eyebrow'),
  title: $('song-title'),
  artist: $('song-artist'),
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
let lookupSequence = 0;
let lines = [];
let lineElements = [];
let activeLine = -1;
let scrolledLine = -2;
let rafId = 0;
let lastPaintAt = 0;
let requestKey = '';

const STATUS_LABELS = {
  idle: '等待点歌',
  singing: '演唱中',
  paused: '已暂停',
  queued: '已入队 · 等待开唱',
  break: '休息中',
  ended: '已结束',
  prestream: '未开播',
};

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

function formatMs(ms) {
  const totalSeconds = Math.max(0, Math.floor((Number(ms) || 0) / 1000));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours > 0) {
    return `${String(hours).padStart(2, '0')}:${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}`;
  }
  return `${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}`;
}

function nowMs() {
  return Date.now() + clockOffset;
}

function sourceLabel(source) {
  if (!source) return '未知';
  return SOURCE_LABELS[source] || source;
}

function currentItem() {
  return view?.state?.current || null;
}

function currentSongKey(state) {
  const current = state?.current;
  if (!current) return '';
  return `${current.itemId || ''}|${current.songId || ''}|${current.title || ''}|${current.value || ''}`;
}

function derivePlayback(state, now) {
  if (!state) return { songMs: 0, singing: false, paused: false, started: false };
  let effectiveNow = now;
  if (state.endedAt && effectiveNow > state.endedAt) effectiveNow = state.endedAt;
  const song = state.song || {};
  let songMs = 0;
  if (song.startedAt != null) {
    const end = song.pauseStart ?? effectiveNow;
    songMs = Math.max(0, end - song.startedAt - Number(song.pausedAcc || 0));
  }
  const singing = state.status === 'singing' && !state.endedAt;
  const paused = state.status === 'break' && state.break?.resumeTo === 'singing' && !state.endedAt;
  const started = singing || paused;
  return { songMs: started ? songMs : 0, singing, paused, started };
}

function displayStatus(state) {
  if (!state) return { key: 'idle', label: STATUS_LABELS.idle };
  if (!state.startedAt) return { key: 'prestream', label: STATUS_LABELS.prestream };
  if (state.endedAt) return { key: 'ended', label: STATUS_LABELS.ended };
  if (state.status === 'singing') return { key: 'singing', label: STATUS_LABELS.singing };
  if (state.status === 'break') {
    if (state.break?.resumeTo === 'singing') return { key: 'paused', label: STATUS_LABELS.paused };
    return { key: 'break', label: STATUS_LABELS.break };
  }
  if (state.current) return { key: 'queued', label: STATUS_LABELS.queued };
  return { key: 'idle', label: STATUS_LABELS.idle };
}

function songTitle(item) {
  if (!item) return '等待点歌';
  if (item.kind === 'blindbox' && !item.songId) return `盲盒 · ${item.value || '待揭晓'}`;
  return item.title || item.value || '等待点歌';
}

function resolvedDuration() {
  const duration = lookup?.duration;
  if (duration && Number.isFinite(Number(duration.durationMs)) && Number(duration.durationMs) > 0) {
    return { ms: Number(duration.durationMs), source: duration.source || 'unknown', status: duration.status || 'known' };
  }
  const current = currentItem();
  if (current && Number.isFinite(Number(current.durationMs)) && Number(current.durationMs) > 0) {
    return { ms: Number(current.durationMs), source: current.durationSource || 'library', status: 'known' };
  }
  return { ms: null, source: duration?.source || 'unknown', status: duration?.status || 'unknown', note: duration?.note || '' };
}

function artistText(item) {
  const metadataArtists = lookup?.metadata?.artists;
  if (Array.isArray(metadataArtists) && metadataArtists.length) return metadataArtists.join(' / ');
  if (item?.credit?.artist) return item.credit.artist;
  if (item?.artist) return item.artist;
  return '—';
}

function renderSongCard(state) {
  const current = state?.current || null;
  const status = displayStatus(state);
  els.status.dataset.status = status.key;
  setText(els.status, status.label);
  setText(els.eyebrow, status.key === 'singing' || status.key === 'paused' ? 'NOW SINGING' : 'UP NEXT');
  setText(els.title, songTitle(current));
  setText(els.artist, artistText(current));

  const duration = resolvedDuration();
  if (duration.ms) {
    els.durationBadge.textContent = `时长 ${formatMs(duration.ms)}`;
    els.timeTotal.textContent = formatMs(duration.ms);
    els.progressWrap.classList.remove('unknown');
  } else {
    els.durationBadge.textContent = '时长未知';
    els.timeTotal.textContent = '时长未知';
    els.progressWrap.classList.add('unknown');
  }
  els.durationSource.textContent = `来源：${sourceLabel(duration.source)}`;

  const queue = Array.isArray(state?.queue) ? state.queue : [];
  const currentIndex = current ? queue.findIndex((item) => item.itemId === current.itemId) : -1;
  const upcoming = currentIndex >= 0 ? Math.max(0, queue.length - currentIndex - 1) : queue.length;
  els.queueInfo.textContent = current ? `队列还有 ${upcoming} 首` : '';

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
    const provider = lyrics.provider === 'netease' ? 'netease' : 'amll';
    const type = lyrics.wordSynced ? '逐词' : '逐行';
    const format = (lyrics.format || '').toUpperCase();
    els.lyricsSource.hidden = false;
    els.lyricsSource.dataset.source = provider;
    els.lyricsSource.textContent = `${lyrics.provider === 'netease' ? '网易云歌词' : 'AMLL TTML DB'} · ${format || type}${lookup?.cached ? ' · 缓存' : ''}`;
  } else {
    els.lyricsSource.hidden = true;
  }
}

function emptyMessage(status, hasCurrent, duration) {
  const map = {
    not_found: '暂未找到这首歌的可验证歌词',
    timeout: '歌词服务响应超时',
    rate_limited: '歌词服务繁忙，请稍后重试',
    unavailable: '歌词服务暂不可用',
    invalid: '歌词来源返回了无法解析的内容',
  };
  let title = map[status] || (hasCurrent ? '正在查找歌词…' : '等待点歌');
  let detail = '';
  if (!hasCurrent) {
    detail = '开唱或入队后，这里会显示当前歌曲与同步歌词。';
  } else if (!duration.ms) {
    detail = '歌曲时长未知，不会使用默认 4:00 进度；当前歌曲信息仍会保留。';
  } else if (status === 'not_found') {
    detail = '当前歌曲会继续显示；可稍后重试，或在曲库中补充歌手信息以提高匹配准确度。';
  } else if (status === 'timeout' || status === 'rate_limited' || status === 'unavailable') {
    detail = '已自动尝试网易云与 AMLL TTML DB 回退；当前歌曲信息不受影响。';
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
  const main = document.createElement('div');
  main.className = 'line-main';
  if (Array.isArray(line.words) && line.words.length) {
    for (const word of line.words) {
      const span = document.createElement('span');
      span.className = 'word upcoming';
      span.textContent = word.text || '';
      span.dataset.start = String(Number(word.startMs) || 0);
      span.dataset.end = String(Number(word.endMs) || 0);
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
    element.appendChild(translation);
  }
  if (line.roman) {
    const roman = document.createElement('div');
    roman.className = 'line-roman';
    roman.textContent = line.roman;
    element.appendChild(roman);
  }
  return element;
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
    const status = lookup.lyricsStatus || (documentLines.length ? 'invalid' : 'not_found');
    const message = emptyMessage(documentLines.length ? 'invalid' : status, true, duration);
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
  const raw = element.offsetTop - viewportHeight * 0.4 + element.offsetHeight * 0.5;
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
  }
}

function paint(force = false) {
  if (!view?.state) return;
  const state = view.state;
  const playback = derivePlayback(state, nowMs());
  const duration = resolvedDuration();
  renderSongCard(state);
  const percent = duration.ms ? Math.max(0, Math.min(100, (playback.songMs / duration.ms) * 100)) : 0;
  els.progressFill.style.width = `${percent}%`;
  els.timeCurrent.textContent = formatMs(playback.started ? playback.songMs : 0);

  if (!lines.length) return;
  const nextActive = playback.started ? activeLineAt(playback.songMs) : -1;
  if (nextActive !== activeLine || force) {
    activeLine = nextActive;
    for (let index = 0; index < lineElements.length; index += 1) {
      const element = lineElements[index];
      element.classList.toggle('active', index === activeLine);
      element.classList.toggle('past', activeLine >= 0 && index < activeLine);
      element.classList.toggle('near', Math.abs(index - activeLine) === 1 || (activeLine < 0 && index < 3));
    }
    scrollToLine(activeLine >= 0 ? activeLine : 0);
  }
  if (activeLine >= 0) updateWordClasses(activeLine, playback.songMs);
}

function scheduleFrame() {
  cancelAnimationFrame(rafId);
  rafId = 0;
  if (!view?.state || document.hidden) return;
  const playback = derivePlayback(view.state, nowMs());
  if (!playback.singing) return;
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

async function requestLyrics(force = false) {
  const key = currentSongKey(view?.state);
  if (!key) {
    lookup = null;
    lookupKey = '';
    requestKey = '';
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
  requestKey = key;
  lookupKey = key;
  lookup = null;
  renderLyrics();
  const sequence = ++lookupSequence;
  try {
    const response = await fetch('/lyrics/current', { cache: 'no-store' });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const payload = await response.json();
    if (sequence !== lookupSequence || key !== currentSongKey(view?.state)) return;
    lookup = payload.lookup || payload;
  } catch (error) {
    if (sequence !== lookupSequence || key !== currentSongKey(view?.state)) return;
    lookup = {
      lyrics: null,
      lyricsStatus: 'unavailable',
      duration: { durationMs: null, source: 'unknown', status: 'unknown', note: String(error?.message || error) },
    };
  }
  renderLyrics();
  renderSongCard(view?.state);
  scheduleFrame();
}

function updateView(nextView) {
  if (!nextView || typeof nextView !== 'object') return;
  view = nextView;
  const serverTime = Number(view.serverTime);
  if (Number.isFinite(serverTime) && serverTime > 0) clockOffset = serverTime - Date.now();
  document.body.classList.toggle('overlay-hidden', !!view.state?.hidden);
  const key = currentSongKey(view.state);
  renderSongCard(view.state);
  if (key !== lookupKey) {
    requestLyrics(false);
  } else {
    renderLyrics();
    paint(true);
    scheduleFrame();
  }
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
  const events = new EventSource('/events');
  events.addEventListener('state', (event) => {
    try {
      updateView(JSON.parse(event.data));
    } catch {
      // Ignore malformed intermediate frames; the next SSE state replaces them.
    }
  });
  events.addEventListener('error', () => {
    if (events.readyState === EventSource.CLOSED) setTimeout(connect, 2000);
  });
}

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
  scrolledLine = -2;
  scrollToLine(activeLine >= 0 ? activeLine : 0);
});

fallbackState();
connect();
renderSongCard(null);
renderLyrics();
