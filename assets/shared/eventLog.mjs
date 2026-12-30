// 舟粥电台 · 事件日志（JSONL，唯一真相源）
// 对应：FR-14 · ADR-005 · 任务 T-P1-02
// 契约：02-架构/事件契约.md §1/§5
// 状态：已实现 2026-12-27（待 Phase 1 验收 T-P1-08）

import { appendFile, readFile, mkdir, readdir, rename, copyFile, stat } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { mkdirSync, writeFileSync } from 'node:fs';

export const DATA_DIR = fileURLToPath(new URL('../data/', import.meta.url));
const SESSIONS = join(DATA_DIR, 'sessions');
const ARCHIVE = join(SESSIONS, 'archive');
const DISMISSED = join(SESSIONS, '.last-dismissed');   // 用户点过「忽略」的上一场 id（重启后不再弹）
function markDismissed(id) { try { mkdirSync(SESSIONS, { recursive: true }); writeFileSync(DISMISSED, String(id || ''), 'utf8'); } catch {} }

let chain = Promise.resolve();   // 串行化写入
let current = null;              // { sessionId, path, events }
let last = null;                 // { sessionId, path, events, summary } 上一场（可恢复）

const serialize = (op) => (chain = chain.then(op, op));

export async function init(now = Date.now()) {
  await mkdir(ARCHIVE, { recursive: true });
  const dismissed = await readFile(DISMISSED, 'utf8').then((x) => x.trim()).catch(() => '');
  // 启动即「新一场」：已有活动场次 → 归档为上一场（FR-14）
  const files = (await readdir(SESSIONS).catch(() => [])).filter((f) => f.endsWith('.jsonl')).sort();
  if (files.length) {
    const f = files[files.length - 1];
    const path = join(SESSIONS, f);
    const events = await readAll(path);
    if (events.length) {
      const sessionId = events[0].p?.sessionId || f.replace('.jsonl', '');
      const lastEv = events[events.length - 1];
      const fresh = lastEv.type !== 'session_end' && (now - lastEv.t) < 2 * 3600 * 1000;   // 未结束且 2h 内有活动 → 续接（直播中重启服务不清场，PROP-16）
      if (fresh) {
        current = { sessionId, path, events };
        if (!last) {   // 续接时也把最近一场归档作为「上一场」保留，重启服务不丢「恢复」
          const arch = (await readdir(ARCHIVE).catch(() => [])).filter((x) => x.endsWith('.jsonl')).sort();
          for (const af of arch.reverse()) {
            const evs = await readAll(join(ARCHIVE, af));
            if (evs.length > 1) {
              const sm = summarize(evs); const sid = evs[0].p?.sessionId || af.replace(/\.jsonl$/, '');
              if (sid !== dismissed && (sm.sung > 0 || sm.totalMs > 0)) last = { sessionId: sid, path: join(ARCHIVE, af), events: evs, summary: sm };
              break;   // 只看最近一场；空场或被忽略就不再拿更早的旧场次打扰
            }
          }
        }
        return { current, last };
      }
      const archived = join(ARCHIVE, f);
      await rename(path, archived).catch(() => {});
      const sm = summarize(events);
      if (sessionId !== dismissed && (sm.sung > 0 || sm.totalMs > 0)) last = { sessionId, path: archived, events, summary: sm };
    }
    for (const extra of files.slice(0, -1)) await rename(join(SESSIONS, extra), join(ARCHIVE, extra)).catch(() => {});
  }
  const sessionId = newSessionId(now);
  current = { sessionId, path: join(SESSIONS, sessionId + '.jsonl'), events: [] };
  await append('session_new', { sessionId, startedAt: now }, now);
  return { current, last };
}

export function newSessionId(now = Date.now()) {
  const d = new Date(now);
  const p = (n) => String(n).padStart(2, '0');
  return d.getFullYear() + '-' + p(d.getMonth() + 1) + '-' + p(d.getDate()) + '_' + p(d.getHours()) + p(d.getMinutes()) + p(d.getSeconds());
}

export function readAll(path) {
  return readFile(path, 'utf8').then((txt) => txt.split(/\r?\n/).filter(Boolean).map((l) => { try { return JSON.parse(l); } catch { return null; } }).filter(Boolean)).catch(() => []);
}

export function append(type, p = {}, t = Date.now()) {
  return serialize(async () => {
    if (!current) throw new Error('eventLog 未初始化');
    // seq 单调递增且不复用：undo 事件本身也占号，所以 seq = 已有行数 + 1
    const event = { seq: current.events.length + 1, t, type, p };
    current.events.push(event);
    await appendFile(current.path, JSON.stringify(event) + '\n');
    return event;
  });
}

export function appendAll(list) {
  return serialize(async () => {
    const out = [];
    for (const { type, p } of list) {
      const event = { seq: current.events.length + 1, t: Date.now(), type, p };
      current.events.push(event);
      await appendFile(current.path, JSON.stringify(event) + '\n');
      out.push(event);
    }
    return out;
  });
}

export function get() { return current; }
export function getLast() { return last; }
export function dismissLast() { const id = last?.sessionId; last = null; if (id) markDismissed(id); }

export function summarize(events, settings = {}) {
  const x = events.filter((e) => e.type === 'song_start').length;
  const t = foldTotalMs(events);
  const st = events.find((e) => e.type === 'session_start'); const en = [...events].reverse().find((e) => e.type === 'session_end');
  const startedAt = st ? st.t : null, endedAt = en ? en.t : null;
  return { sung: x, totalMs: t, startedAt, endedAt, wallMs: startedAt ? Math.max(0, (endedAt ?? events.at(-1)?.t ?? startedAt) - startedAt) : 0 };
}

// 本地最小折叠：只算总纯唱时长（不依赖 reducer，避免循环引用）
export function foldTotalMs(events) {
  let acc = 0, startedAt = null, pauseStart = null, pausedAcc = 0;
  const undone = new Set(events.filter((e) => e.type === 'undo').map((e) => e.p?.targetSeq));
  for (const e of events) {
    if (undone.has(e.seq)) continue;
    const t = e.t;
    switch (e.type) {
      case 'song_start': startedAt = t; pausedAcc = 0; pauseStart = null; break;
      case 'song_finish': if (startedAt != null) { acc += Math.max(0, (pauseStart ?? t) - startedAt - pausedAcc); } startedAt = null; break;
      case 'song_resing': if (startedAt != null) acc += Math.max(0, (pauseStart ?? t) - startedAt - pausedAcc); startedAt = t; pausedAcc = 0; pauseStart = null; break;
      case 'break_start': pauseStart = t; break;
      case 'break_end': if (pauseStart != null) { pausedAcc += t - pauseStart; pauseStart = null; } break;
      default: break;
    }
  }
  return acc;
}

export async function reset(now = Date.now(), { keepLast = false } = {}) {
  return serialize(async () => {
    if (current) {
      const oldId = current.sessionId; const sm = summarize(current.events);
      last = (sm.sung > 0 || sm.totalMs > 0) ? { sessionId: oldId, path: current.path, events: current.events, summary: sm } : null;
      const archived = join(ARCHIVE, oldId + '.jsonl');
      await rename(current.path, archived).catch(() => {});
      if (last) last.path = archived;
      if (!keepLast) markDismissed(oldId);   // 重置后重启也不再弹旧场
    }
    const sessionId = newSessionId(now);
    current = { sessionId, path: join(SESSIONS, sessionId + '.jsonl'), events: [] };
    const event = { seq: 1, t: now, type: 'session_new', p: { sessionId, startedAt: now } };
    current.events.push(event);
    await appendFile(current.path, JSON.stringify(event) + '\n');
    if (!keepLast) last = null;   // 重置后不再提示恢复（用户已明确放弃）；keepLast：结束后开新一场，上一场仍可「恢复」
    return current;
  });
}

export async function restore(now = Date.now()) {
  return serialize(async () => {
    if (!last) throw new Error('没有可恢复的上一场');
    // 当前场归档
    if (current) {
      await rename(current.path, join(ARCHIVE, current.sessionId + '.jsonl')).catch(() => {});
    }
    const sessionId = newSessionId(now);
    const path = join(SESSIONS, sessionId + '.jsonl');
    await copyFile(last.path, path);
    const events = await readAll(path);
    current = { sessionId, path, events };
    const event = { seq: events.length + 1, t: now, type: 'session_restore', p: { fromSessionId: last.sessionId } };
    current.events.push(event);
    await appendFile(path, JSON.stringify(event) + '\n');
    markDismissed(last?.sessionId);
    last = null;
    return current;
  });
}

export function listArchived() { return readdir(ARCHIVE).catch(() => []).then((fs) => fs.filter((f) => f.endsWith('.jsonl')).sort()); }
export { SESSIONS, ARCHIVE };