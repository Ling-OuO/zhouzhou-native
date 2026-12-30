// 舟粥电台 · 弹幕指令解析 / 软优先级 / 去重
// 对应：FR-03 · ADR-006/007 · 任务 T-P2-03
// 契约：02-架构/弹幕输入契约.md §2～§4
// 状态：已实现 2026-12-27（待 Phase 2 验收 T-P2-05）

// 输入：归一化弹幕 {nick, badge:{name,level}|null, text, ts, source, roomId}
// 输出：{ events: [...], decision: 'auto'|'pending'|'ignored'|'duplicate'|'room-not-allowed'|'locked' }

export function parseCommand(text) {
  const t = String(text ?? '').trim().replace(/\s+/g, ' ');
  if (!t) return null;
  let m = t.match(/^排队\s*(.+?)\s*盲盒$/);
  if (m && m[1].trim()) return { kind: 'blindbox', value: clip(m[1].trim()) };
  m = t.match(/^排队\s*(.+)$/);
  if (m && m[1].trim() && m[1].trim() !== '盲盒') return { kind: 'song', value: clip(m[1].trim()) };
  m = t.match(/^排(?!队)\s*(.+)$/);   // 短指令「排 xx」，不吞「排队…」
  if (m && m[1].trim()) return { kind: 'song', value: clip(m[1].trim()) };
  return null;
}
const clip = (s) => { const v = String(s).trim(); return v.length > 40 ? v.slice(0, 40) : v; };

export function createRouter() {
  const seen = new Map();   // key nick + '\u0000' + text → lastTs
  return {
    route(input, settings, state, now = Date.now()) {
      // 房间硬约束：只接受配置的唯一房间（ADR-006；用户 2026-12-27）
      const allowed = settings.anchor && settings.anchor.roomId;
      if (allowed && input.roomId && String(input.roomId) !== String(allowed)) return { decision: 'room-not-allowed', events: [] };
      if (state && state.locked) return { decision: 'locked', events: [] };
      const cmd = parseCommand(input.text);
      if (!cmd) return { decision: 'ignored', events: [] };
      // 去重：同 (nick,text) 3 秒内重复（双适配器同时开）
      const key = (input.nick || '') + '\u0000' + cmd.kind + ':' + cmd.value;
      const last = seen.get(key);
      if (last && now - last < 3000) return { decision: 'duplicate', events: [] };
      seen.set(key, now);
      if (seen.size > 200) { const first = seen.keys().next().value; seen.delete(first); }
      const base = { nick: String(input.nick ?? '').slice(0, 40), badge: input.badge && typeof input.badge.level === 'number' ? { name: String(input.badge.name ?? ''), level: input.badge.level } : null, kind: cmd.kind, value: cmd.value, source: input.source, ts: input.ts ?? now };
      const threshold = Number(settings.autoApproveLevel ?? 5);
      const max = Number(settings.queueMax ?? 0);
      const full = max > 0 && state && state.queue.length >= max;
      const all = () => [...(state?.queue || []), ...(state?.pending || [])];
      // 每人同时排队上限（PROP-07：0=不限，1/2/3）
      const perUser = Number(settings.perUserQueueMax ?? 0);
      if (perUser > 0 && base.nick && all().filter((r) => (r.nick || '') === base.nick).length >= perUser) return { decision: 'per-user-cap', events: [] };
      // 重复歌处理（PROP-07：allow 允许 / reject 拒绝 / notify 进待确认并标「重复」）
      const dupPolicy = settings.duplicatePolicy || 'allow';
      if (dupPolicy !== 'allow' && base.kind === 'song') {
        const norm = (v) => String(v || '').toLowerCase().replace(/[\s·・,，.。!！?？'"“”‘’()（）\-—_~～]/g, '');
        const mine = norm(base.value);
        if (mine && all().some((r) => r.kind === 'song' && norm(r.title || r.value) === mine)) {
          if (dupPolicy === 'reject') return { decision: 'duplicate-song', events: [] };
          base.dup = true;
        }
      }
      // 自动通过：开关 + 灯牌档位（+ 仅粉丝团）
      const autoOn = settings.autoApproveEnabled !== false;
      const fanOnly = !!settings.autoApproveFanClubOnly;
      if (autoOn && base.badge && threshold < 999 && base.badge.level >= threshold && (!fanOnly || base.badge.level > 0)) {
        return { decision: 'auto', events: [{ type: 'request_auto', p: { requestId: rid(now), ...base } }] };
      }
      return { decision: 'pending', events: [{ type: 'request_in', p: { requestId: rid(now), ...base, full } }] };
    },
  };
}
let seq = 0;
function rid(now) { return 'r' + now.toString(36) + (seq++).toString(36); }
