// 舟粥电台 · 事件 → 状态（纯函数，前后端共用）
// 对应：FR-02/08/09/11/12/15 · ADR-005/008 · 任务 T-P1-03
// 契约：02-架构/事件契约.md；02-架构/状态机.md
// 状态：已实现 2026-12-27（待 Phase 1 验收 T-P1-08）

// 本文件不得引用 Node 专属 API（浏览器通过 /shared/reducer.mjs 复用）。
// 口径：N = 本场累计通过/手动加入的排队条目总数（只增）；x = 已开始唱数（PROP-01 决议）。
// 计时：只记录时间戳，显示值由 deriveTimers 按当前时间推导（ADR-008）。

import { clipTitle, songTitleLimit, titleLength } from './song-title.mjs';

export const UNDOABLE = new Set([
  'request_in', 'request_auto', 'request_approve', 'request_reject',
  'queue_add', 'queue_remove', 'queue_move', 'queue_rename',
  'song_start', 'song_finish', 'song_skip', 'song_resing', 'blindbox_draw',
  'settings_update',
]);

export const initialState = (settings = {}) => ({
  sessionId: null,
  startedAt: null,           // 开播时刻（session_start，「开始开播」或首次 F1 自动触发）：总时长（墙钟）从此起算，休息不停
  hidden: false,             // 叠层临时隐藏（F9）
  endedAt: null,             // 结束开播时刻（session_end）：之后所有计时冻结
  status: 'idle',            // idle | singing | break（队列空时仍为 idle，用 statusTexts.empty）
  x: 0,                      // 已开始唱数
  N: 0,                      // 累计入队数（只增）
  queue: [], pending: [], current: null, sung: [],
  song: { startedAt: null, pausedAcc: 0, pauseStart: null },
  total: { acc: 0 },         // 已唱完/已归档片段的毫秒数
  break: { startedAt: null, resumeTo: 'idle' },
  pool: { drawn: [] },       // 盲盒已抽 songId
  reveal: null,              // { title, tag, at, roll }
  lastSeq: 0, undone: [],
  locked: false,
  settings,
});

const freshSong = () => ({ startedAt: null, pausedAcc: 0, pauseStart: null });

function makeItem(itemId, kind, value, nick, source, at) {
  return { itemId, kind, value, title: kind === 'song' ? value : '', nick: nick ?? null, source, at, songId: null };
}

function songMsAt(s, now) {
  const { startedAt, pausedAcc, pauseStart } = s.song;
  if (startedAt == null) return 0;
  const end = pauseStart ?? now;
  return Math.max(0, end - startedAt - pausedAcc);
}

function approve(s, requestId, itemId, t) {
  const i = s.pending.findIndex((r) => r.requestId === requestId);
  if (i < 0) return false;
  const r = s.pending.splice(i, 1)[0];
  s.queue.push(makeItem(itemId, r.kind, r.value, r.nick, 'danmaku', t));
  s.N += 1;
  s.current = s.queue[0] ?? null;
  return true;
}

function returnToPool(s, item) {
  if (item && item.songId) s.pool.drawn = s.pool.drawn.filter((id) => id !== item.songId);
}

function apply(s, e) {
  const t = e.t, p = e.p || {};
  switch (e.type) {
    case 'session_new':
      s.sessionId = p.sessionId ?? s.sessionId;
      s.startedAt = null; s.endedAt = null;
      break;
    case 'overlay_hidden':
      s.hidden = !!p.hidden;
      break;
    case 'session_start':      // 开始开播（PROP-11）
      if (!s.startedAt) s.startedAt = p.at ?? t;
      s.endedAt = null;
      s.locked = false;   // 结束后再开播/继续开播：解锁点歌，否则 locked 会永久拦住新弹幕
      break;
    case 'session_end':        // 结束开播：冻结计时
      if (s.startedAt && !s.endedAt) s.endedAt = p.at ?? t;
      break;
    case 'request_in':
      s.pending.push({ requestId: p.requestId, nick: p.nick, badge: p.badge ?? null, kind: p.kind, value: p.value,
        source: p.source, ts: p.ts, full: !!p.full, at: t, ...(p.dup ? { dup: true } : {}) });
      break;
    case 'request_auto': {
      s.pending.push({ requestId: p.requestId, nick: p.nick, badge: p.badge ?? null, kind: p.kind, value: p.value,
        source: p.source, ts: p.ts, full: false, at: t });
      approve(s, p.requestId, 'q_' + e.seq, t);
      break;
    }
    case 'request_approve':
      approve(s, p.requestId, 'q_' + e.seq, t);
      break;
    case 'request_reject':
      s.pending = s.pending.filter((r) => r.requestId !== p.requestId);
      break;
    case 'queue_add':
      s.queue.push(makeItem(p.itemId || 'q_' + e.seq, p.kind === 'blindbox' ? 'blindbox' : 'song', String(p.value ?? '').trim(), p.nick ?? null, 'manual', t));
      s.N += 1;
      s.current = s.queue[0] ?? null;
      break;
    case 'queue_rename': {
      const it = s.queue.find((q) => q.itemId === p.itemId); if (it) { it.title = String(p.title ?? ''); if (it.kind === 'song') it.value = it.title; }
      break;
    }
    case 'queue_remove': {
      const wasCurrent = s.current && s.current.itemId === p.itemId;
      const before = s.queue.length;
      s.queue = s.queue.filter((it) => it.itemId !== p.itemId);
      if (s.queue.length < before) s.N = Math.max(0, s.N - 1);   // 移除的条目不再计数（用户语义：N = 排队曲目总数）
      if (wasCurrent) {
        if (s.status === 'singing') { s.total.acc += songMsAt(s, t); }
        s.status = 'idle'; s.song = freshSong();
      }
      s.current = s.queue[0] ?? null;
      break;
    }
    case 'queue_move': {
      const i = s.queue.findIndex((it) => it.itemId === p.itemId);
      if (i >= 0) { const [it] = s.queue.splice(i, 1); s.queue.splice(Math.max(0, Math.min(s.queue.length, Number(p.toIndex) || 0)), 0, it); }
      s.current = s.queue[0] ?? null;
      break;
    }
    case 'song_start':
      if (!s.current) break;
      s.status = 'singing'; s.x += 1;
      s.song = { startedAt: t, pausedAcc: 0, pauseStart: null };
      break;
    case 'song_finish': {
      if (!s.current) break;
      const ms = songMsAt(s, t);
      s.sung.push({ itemId: s.current.itemId, title: s.current.title, nick: s.current.nick ?? null, startedAt: s.song.startedAt, ms });   // nick：供「观众点歌统计 / 复制歌单」使用（PROP-10）
      s.total.acc += ms;
      s.queue.shift(); s.current = s.queue[0] ?? null;
      s.status = 'idle'; s.song = freshSong();
      break;
    }
    case 'song_skip':
      if (!s.current) break;
      returnToPool(s, s.current);
      s.queue.shift(); s.current = s.queue[0] ?? null;
      s.N = Math.max(0, s.N - 1);                                 // 跳过 = 未进行，不计入 N
      s.status = 'idle'; s.song = freshSong();
      break;
    case 'song_resing': {
      if (!s.current) break;
      if (s.status === 'singing') s.total.acc += songMsAt(s, t);   // 归档已唱片段，保证整场累计真实
      returnToPool(s, s.current);                                   // 重唱放回盲盒候选（Q-04）
      s.song = { startedAt: t, pausedAcc: 0, pauseStart: null };
      s.status = 'singing';
      break;
    }
    case 'blindbox_draw':
      if (s.current) { s.current.title = p.title; s.current.songId = p.songId; }
      if (p.songId && !s.pool.drawn.includes(p.songId)) s.pool.drawn.push(p.songId);
      s.reveal = { title: p.title, tag: p.tag, at: t, roll: Array.isArray(p.roll) ? p.roll : [] };
      break;
    case 'break_start':
      s.break = { startedAt: t, resumeTo: s.status === 'singing' ? 'singing' : 'idle' };
      s.song.pauseStart = t;
      s.status = 'break';
      break;
    case 'break_end':
      if (s.song.pauseStart != null) { s.song.pausedAcc += t - s.song.pauseStart; s.song.pauseStart = null; }
      s.status = s.break.resumeTo || 'idle';
      s.break.startedAt = null;
      break;
    case 'session_end':
      s.locked = true;
      break;
    case 'session_restore':
      break;
    case 'settings_update':
      s.settings = { ...s.settings, ...(p.patch || {}) };
      break;
    default:
      break; // 未知事件忽略（向前兼容）
  }
}

export function fold(events, settings = {}, library) {
  const undone = new Set();
  for (const e of events) if (e && e.type === 'undo' && e.p && typeof e.p.targetSeq === 'number') undone.add(e.p.targetSeq);
  const s = initialState(settings);
  for (const e of events) {
    if (!e || typeof e.seq !== 'number') continue;
    if (e.seq > s.lastSeq) s.lastSeq = e.seq;
    if (undone.has(e.seq)) {
      // 撤销自动通过 → 退回待确认（粉丝的点歌不能凭空消失），其余被撤销事件直接跳过
      if (e.type === 'request_auto') apply(s, { ...e, type: 'request_in' });
      continue;
    }
    apply(s, e);
  }
  s.undone = [...undone];
  return s;
}

// ---- 计时推导（ADR-008） ----
export function deriveTimers(s, now = Date.now()) {
  if (s.endedAt && now > s.endedAt) now = s.endedAt;   // 结束开播后冻结（PROP-11）
  const songMs = songMsAt(s, now);
  const singingNow = s.status === 'singing';
  const frozenSinging = s.status === 'break' && s.break.resumeTo === 'singing';
  return {
    songMs: singingNow || frozenSinging ? songMs : 0,
    totalMs: s.total.acc + (singingNow || frozenSinging ? songMs : 0),      // 纯唱累计（不含休息）
    wallMs: s.startedAt ? Math.max(0, now - s.startedAt) : 0,               // 整场总时长（墙钟，含休息）——PROP-05 决议：中央大计时
    breakMs: s.break.startedAt ? Math.max(0, now - s.break.startedAt) : 0,
    isEmpty: s.status === 'idle' && s.queue.length === 0,
  };
}

// ---- 动作 → 事件（状态机 §2/§3） ----
const err = (error) => ({ ok: false, error });
const ev = (type, p = {}) => ({ type, p });

export function applyAction(s, name, args = {}, opts = {}) {
  switch (name) {
    case 'renameItem': {
      const v = String(args.title ?? '').trim(); if (!v) return err('empty');
      if (titleLength(v) > songTitleLimit) return err('title-too-long');
      const it = s.queue.find((q) => q.itemId === args.itemId); if (!it) return err('not-found');
      return { ok: true, events: [ev('queue_rename', { itemId: args.itemId, title: v })] };
    }
    case 'toggleHidden':
      return { ok: true, events: [ev('overlay_hidden', { hidden: !s.hidden })] };
    case 'startStream':
      if (s.endedAt) return { ok: true, events: [ev('session_start', {})] };   // 结束后再点 = 继续开播
      return { ok: true, events: [ev('session_start', {})] };
    case 'endStream':
      if (!s.startedAt || s.endedAt) return err('not-live');
      return { ok: true, events: [ev('session_end', {})] };
    case 'F1':
      if (s.status === 'break') return err('break');
      if (s.status === 'singing') return { ok: true, events: [ev('song_finish', { itemId: s.current?.itemId })] };
      if (!s.current) return err('queue-empty');
      return { ok: true, events: [...(!s.startedAt || s.endedAt ? [ev('session_start', {})] : []), ev('song_start', { itemId: s.current.itemId })] };   // 首次开唱/结束后再唱 = 自动开始开播
    case 'F2':
      return { ok: true, events: [s.status === 'break' ? ev('break_end') : ev('break_start')] };
    case 'F3': {
      if (s.status !== 'idle') return err('not-idle');
      if (!s.current || s.current.kind !== 'blindbox') return err('not-blindbox');
      if (s.current.songId) return err('already-drawn');   // 一个盲盒条目只抽一次；再按 F3 无效（想换歌：F5 跳过后会放回候选）
      const r = typeof opts.draw === 'function' ? opts.draw(s.current.value, s.pool.drawn, opts.library) : { ok: false, reason: 'no-match' };
      if (!r.ok) return err(r.reason || 'no-match');
      return { ok: true, events: [ev('blindbox_draw', { itemId: s.current.itemId, tag: s.current.value, songId: r.song.id, title: clipTitle(r.song.title), roll: r.roll || [] })] };
    }
    case 'F4': {
      if (s.status === 'break') return err('break');
      const events = opts.events || [];
      // undoLevels = 允许连续撤销的级数：日志末尾连续的 undo 事件数已达上限 → 不再回溯
      let trailingUndos = 0;
      for (let i = events.length - 1; i >= 0 && events[i].type === 'undo'; i--) trailingUndos++;
      if (trailingUndos >= (s.settings.undoLevels ?? 1)) return err('nothing-to-undo');
      for (let i = events.length - 1 - trailingUndos; i >= 0; i--) {
        const e = events[i];
        if (e.type === 'undo') break;   // 不越过上一轮撤销继续回溯
        if (UNDOABLE.has(e.type) && !s.undone.includes(e.seq)) return { ok: true, events: [ev('undo', { targetSeq: e.seq })] };
      }
      return err('nothing-to-undo');
    }
    case 'F5':
      if (s.status === 'singing') return { ok: true, events: [ev('song_resing', { itemId: s.current?.itemId })] };
      if (s.status === 'idle' && s.current) return { ok: true, events: [ev('song_skip', { itemId: s.current.itemId })] };
      return err(s.status === 'break' ? 'break' : 'queue-empty');
    case 'F6':
    case 'approve': {
      const r = args.requestId ? s.pending.find((x) => x.requestId === args.requestId) : s.pending[0];
      if (!r) return err('no-pending');
      return { ok: true, events: [ev('request_approve', { requestId: r.requestId })] };
    }
    case 'F7':
    case 'reject': {
      const r = args.requestId ? s.pending.find((x) => x.requestId === args.requestId) : s.pending[0];
      if (!r) return err('no-pending');
      return { ok: true, events: [ev('request_reject', { requestId: r.requestId })] };
    }
    case 'addSong':
    case 'addBlindbox': {
      const v = String(args.value ?? '').trim();
      if (!v) return err('empty');
      if (name === 'addSong' && titleLength(v) > songTitleLimit) return err('title-too-long');
      const item = name === 'addBlindbox' ? { kind: 'blindbox', value: v.slice(0, 40) } : { kind: 'song', value: v };
      return { ok: true, events: [ev('queue_add', item)] };
    }
    case 'removeItem':
      return { ok: true, events: [ev('queue_remove', { itemId: args.itemId })] };
    case 'moveItem':
      return { ok: true, events: [ev('queue_move', { itemId: args.itemId, toIndex: Number(args.toIndex) || 0 })] };
    case 'endSession':
      return { ok: true, events: [ev('session_end')] };
    case 'updateSettings':
      return { ok: true, events: [ev('settings_update', { patch: args.patch || {} })] };
    default:
      return { ok: false, error: 'unknown-action', name };
  }
}

export const fmt = {
  mmss: (ms) => { const t = Math.max(0, Math.floor(ms / 1000)); return String(Math.floor(t / 60)).padStart(2, '0') + ':' + String(t % 60).padStart(2, '0'); },
  clock: (ms) => { const t = Math.max(0, Math.floor(ms / 1000)); const h = Math.floor(t / 3600), m = Math.floor(t % 3600 / 60), sec = t % 60; return (h > 0 ? String(h).padStart(2, '0') + ':' : '') + String(m).padStart(2, '0') + ':' + String(sec).padStart(2, '0'); },
  hms: (ms) => { const t = Math.max(0, Math.floor(ms / 1000)); return String(Math.floor(t / 3600)).padStart(2, '0') + '时' + String(Math.floor(t % 3600 / 60)).padStart(2, '0') + '分' + String(t % 60).padStart(2, '0') + '秒'; },
};
