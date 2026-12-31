export const PRESET_IDS = ['amll_like', 'clean_transparent', 'ktv_glow', 'soft_neon'];
export const DEFAULT_PRESET = 'amll_like';
export const DEFAULT_RETRY_POLICY = Object.freeze({
  maxAttempts: 3,
  baseMs: 1000,
  maxMs: 8000,
});

const PRESET_ALIASES = {
  amll: 'amll_like',
  'amll-like': 'amll_like',
  apple: 'amll_like',
  clean: 'clean_transparent',
  'clean-transparent': 'clean_transparent',
  transparent: 'clean_transparent',
  obs: 'clean_transparent',
  ktv: 'ktv_glow',
  'ktv-glow': 'ktv_glow',
  neon: 'soft_neon',
  'soft-neon': 'soft_neon',
};

const STATUS_LABELS = {
  idle: '等待点歌',
  singing: '演唱中',
  paused: '已暂停',
  queued: '已入队 · 等待开唱',
  break: '休息中',
  ended: '已结束',
  prestream: '未开播',
};

const CJK_PATTERN = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe4f\uff00-\uff60\uffe0-\uffe6]/;
const HEX_COLOR_PATTERN = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i;
const appliedVariables = new WeakMap();
const RETRYABLE_LYRICS_STATUSES = new Set([
  'timeout',
  'rate_limited',
  'unavailable',
  'network',
  'network_error',
  'http_5xx',
  'server_error',
]);

export function normalizePresetId(value) {
  if (typeof value !== 'string') return null;
  const normalized = value.trim().toLowerCase().replace(/[\s-]+/g, '_');
  if (!normalized) return null;
  if (PRESET_IDS.includes(normalized)) return normalized;
  const alias = PRESET_ALIASES[value.trim().toLowerCase()];
  return alias || null;
}

export function normalizeAccent(value) {
  if (typeof value !== 'string') return null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  const candidate = trimmed.startsWith('#') ? trimmed : `#${trimmed}`;
  if (!HEX_COLOR_PATTERN.test(candidate)) return null;
  if (candidate.length === 4) {
    const [, red, green, blue] = candidate.toLowerCase();
    return `#${red}${red}${green}${green}${blue}${blue}`;
  }
  return candidate.toLowerCase();
}

export function shouldRetryLyrics(status) {
  if (typeof status !== 'string') return false;
  return RETRYABLE_LYRICS_STATUSES.has(status.trim().toLowerCase());
}

function positiveNumber(value, fallback) {
  const number = Number(value);
  return Number.isFinite(number) && number > 0 ? number : fallback;
}

export function exponentialBackoff(failedAttempt, options = {}) {
  const attempt = Math.max(1, Math.trunc(Number(failedAttempt) || 1));
  const baseMs = positiveNumber(options.baseMs, 1000);
  const maxMs = Math.max(baseMs, positiveNumber(options.maxMs, 8000));
  const exponent = Math.min(attempt - 1, 30);
  return Math.min(maxMs, Math.round(baseMs * 2 ** exponent));
}

export function nextRetryDelay(failedAttempt, options = {}) {
  const attempt = Math.max(1, Math.trunc(Number(failedAttempt) || 1));
  const rawMaxAttempts = Number(options.maxAttempts);
  const maxAttempts = Number.isFinite(rawMaxAttempts)
    ? Math.max(0, Math.trunc(rawMaxAttempts))
    : DEFAULT_RETRY_POLICY.maxAttempts;
  if (maxAttempts <= 1 || attempt >= maxAttempts) return null;
  return exponentialBackoff(attempt, options);
}

export function planLyricsRetry(status, failedAttempt, options = {}) {
  if (!shouldRetryLyrics(status)) return null;
  return nextRetryDelay(failedAttempt, options);
}

export function nextReconnectDelay(failedAttempt, options = {}) {
  return exponentialBackoff(failedAttempt, {
    baseMs: 1000,
    maxMs: 10000,
    ...options,
  });
}

export function parseOverlayOptions(search) {
  const params = new URLSearchParams(search || '');
  return {
    preset: normalizePresetId(params.get('preset')),
    accent: normalizeAccent(params.get('accent')),
    preview: params.get('preview') === '1',
  };
}

export function resolvePresetConfig(config, requestedId) {
  const presets = Array.isArray(config?.presets)
    ? config.presets.filter((preset) => preset && typeof preset.id === 'string' && preset.id)
    : [];
  const requested = normalizePresetId(requestedId);
  const fallbackId = normalizePresetId(config?.defaultPreset) || DEFAULT_PRESET;
  const preset =
    presets.find((entry) => entry.id === requested) ||
    presets.find((entry) => entry.id === fallbackId) ||
    presets[0] || { id: requested || fallbackId, variables: {} };
  return { defaultPreset: fallbackId, presets, preset };
}

export function applyPreset(target, preset, options = {}) {
  const id = normalizePresetId(preset?.id) || DEFAULT_PRESET;
  const previous = appliedVariables.get(target) || [];
  for (const name of previous) {
    target.style.removeProperty(name);
  }
  const applied = [];
  const variables = preset?.variables && typeof preset.variables === 'object' ? preset.variables : {};
  for (const [name, value] of Object.entries(variables)) {
    if (!name.startsWith('--ly-') || value == null || value === '') continue;
    target.style.setProperty(name, String(value));
    applied.push(name);
  }
  if (options.accent) {
    target.style.setProperty('--ly-accent', options.accent);
    if (!applied.includes('--ly-accent')) applied.push('--ly-accent');
  }
  appliedVariables.set(target, applied);
  target.dataset.preset = id;
  return { id, variables: applied };
}

export function formatMs(ms) {
  const totalSeconds = Math.max(0, Math.floor((Number(ms) || 0) / 1000));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours > 0) {
    return `${String(hours).padStart(2, '0')}:${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}`;
  }
  return `${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}`;
}

export function songTitle(item) {
  if (!item) return '等待点歌';
  if (item.kind === 'blindbox' && !item.songId) return `盲盒 · ${item.value || '待揭晓'}`;
  return item.title || item.value || '等待点歌';
}

export function displayStatus(state) {
  if (!state) return { key: 'idle', label: STATUS_LABELS.idle };
  if (!state.startedAt) return { key: 'prestream', label: STATUS_LABELS.prestream };
  if (state.endedAt) return { key: 'ended', label: STATUS_LABELS.ended };
  const started = state.song?.startedAt != null;
  if (state.status === 'singing' && started) return { key: 'singing', label: STATUS_LABELS.singing };
  if (state.status === 'break') {
    if (started && state.break?.resumeTo === 'singing') return { key: 'paused', label: STATUS_LABELS.paused };
    return { key: 'break', label: STATUS_LABELS.break };
  }
  if (state.current) return { key: 'queued', label: STATUS_LABELS.queued };
  return { key: 'idle', label: STATUS_LABELS.idle };
}

export function derivePlayback(state, now) {
  if (!state) return { songMs: 0, singing: false, paused: false, started: false };
  let effectiveNow = now;
  if (state.endedAt && effectiveNow > state.endedAt) effectiveNow = state.endedAt;
  const song = state.song || {};
  let songMs = 0;
  if (song.startedAt != null) {
    const end = song.pauseStart ?? effectiveNow;
    songMs = Math.max(0, end - song.startedAt - Number(song.pausedAcc || 0));
  }
  const started = song.startedAt != null;
  const singing = state.status === 'singing' && started && !state.endedAt;
  const paused = state.status === 'break' && state.break?.resumeTo === 'singing' && started && !state.endedAt;
  const active = singing || paused;
  return { songMs: active ? songMs : 0, singing, paused, started: active };
}

export function resolveDuration(lookup, current) {
  const duration = lookup?.duration;
  const fromLookup = Number(duration?.durationMs);
  if (Number.isFinite(fromLookup) && fromLookup > 0) {
    return {
      ms: fromLookup,
      source: duration.source || 'unknown',
      status: duration.status || 'known',
      note: duration.note || '',
    };
  }
  const fromCurrent = Number(current?.durationMs);
  if (Number.isFinite(fromCurrent) && fromCurrent > 0) {
    return {
      ms: fromCurrent,
      source: current.durationSource || 'library',
      status: 'known',
      note: '',
    };
  }
  return {
    ms: null,
    source: duration?.source || 'unknown',
    status: duration?.status || 'unknown',
    note: duration?.note || '',
  };
}

export function estimateTextUnits(text) {
  let units = 0;
  for (const character of String(text ?? '')) {
    if (/\s/.test(character)) units += 0.5;
    else if (CJK_PATTERN.test(character)) units += 2;
    else units += 1;
  }
  return units;
}

export function fitLineScale(units, viewportWidth) {
  const width = Math.max(160, Number(viewportWidth) || 0);
  const baseFont = Math.min(54, Math.max(22, width * 0.034));
  const available = width * 0.92;
  const estimated = Math.max(0, Number(units) || 0) * baseFont * 0.5;
  if (estimated <= available || estimated <= 0) return { scale: 1, level: 'normal' };
  const raw = available / estimated;
  const scale = Math.round(Math.min(0.94, Math.max(0.58, raw)) * 100) / 100;
  return { scale, level: scale < 0.8 ? 'xlong' : 'long' };
}

export function lineProgress(line, songMs) {
  if (!line) return 0;
  const words = Array.isArray(line.words) ? line.words : [];
  const timed = words.filter((word) => Number(word?.endMs) > Number(word?.startMs));
  const start = Number(timed.length ? timed[0].startMs : line.startMs) || 0;
  const end = Number(timed.length ? timed[timed.length - 1].endMs : line.endMs) || 0;
  if (!(end > start)) return 0;
  return Math.max(0, Math.min(100, ((Number(songMs) - start) / (end - start)) * 100));
}

export function wordProgress(word, songMs) {
  const start = Number(word?.startMs) || 0;
  const end = Number(word?.endMs) || 0;
  if (!(end > start)) return Number(songMs) >= start ? 100 : 0;
  return Math.max(0, Math.min(100, ((Number(songMs) - start) / (end - start)) * 100));
}
