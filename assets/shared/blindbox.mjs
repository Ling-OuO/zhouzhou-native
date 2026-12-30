// 舟粥电台 · 盲盒：模糊匹配 + 候选池 + 随机
// 对应：FR-09/13 · ADR-005 · 任务 T-P3-01（提前实现以支撑 F3）
// 契约：02-架构/事件契约.md §6
// 状态：已实现 2026-12-27（待 Phase 1 验收 T-P1-08）

import { randomInt } from 'node:crypto';

const norm = (x) => String(x ?? '').toLowerCase().replace(/\s+/g, '');
const strip = (x) => String(x ?? '').trim();

// 编辑距离 ≤ 1 视为匹配（子串匹配优先）
function fuzzy(a, b) {
  if (!a || !b) return false;
  if (a.includes(b) || b.includes(a)) return true;
  if (Math.abs(a.length - b.length) > 1) return false;
  let diffs = 0, i = 0, j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) { i++; j++; continue; }
    if (++diffs > 1) return false;
    if (a.length > b.length) i++; else if (a.length < b.length) j++; else { i++; j++; }
  }
  return true;
}

export function matchesTag(song, tag) {
  const t = norm(tag);
  return (song.tags || []).some((x) => fuzzy(norm(x), t));
}

export function candidates(library, tag, drawn = []) {
  const songs = (library && library.songs) || [];
  const d = new Set(drawn);
  return songs.filter((s) => !d.has(s.id) && matchesTag(s, tag));
}

// 返回 { ok:true, song, roll } 或 { ok:false, reason }
export function draw(library, tag, drawn = []) {
  const all = (library && library.songs) || [];
  const matched = all.filter((s) => matchesTag(s, tag));
  if (!matched.length) return { ok: false, reason: 'no-match' };
  const pool = matched.filter((s) => !drawn.includes(s.id));
  if (!pool.length) return { ok: false, reason: 'exhausted' };
  const idx = randomInt(pool.length);
  const song = pool[idx];
  // 微滚动用的诱饵歌名：前 2 个随机诱饵，最后一个固定是真结果（overlay 按顺序播放）
  const decoys = pool.filter((_, i) => i !== idx);
  const roll = [];
  while (roll.length < 2 && decoys.length) { const k = randomInt(decoys.length); roll.push(decoys.splice(k, 1)[0].title); }
  if (roll.length === 2 && randomInt(2)) roll.reverse();
  roll.push(song.title);
  return { ok: true, song, roll };
}

// Q-10：每行「歌名 | 标签1, 标签2」
export function parseBulk(text, startId = 1) {
  const out = [];
  const lines = String(text ?? '').split(/\r?\n/);
  for (const line of lines) {
    const l = line.trim();
    if (!l) continue;
    const [titleRaw, tagsRaw] = l.split('|');
    const title = strip(titleRaw);
    if (!title) continue;
    const tags = String(tagsRaw ?? '').split(/[,，、]/).map(strip).filter(Boolean);
    out.push({ id: 's_' + (startId + out.length), title, tags });
  }
  return out;
}

export function nextId(library) {
  const n = (library && library.songs && library.songs.length) || 0;
  return 's_' + (n + 1) + '_' + Date.now().toString(36) + '_' + randomInt(1 << 30).toString(36);
}
