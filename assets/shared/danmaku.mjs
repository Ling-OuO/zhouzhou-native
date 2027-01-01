// 舟粥电台 · 弹幕指令解析 / 软优先级 / 去重
// 对应：FR-03 · ADR-006/007 · 任务 T-P2-03
// 契约：02-架构/弹幕输入契约.md §2～§4
// 状态：已实现 2026-12-27（待 Phase 2 验收 T-P2-05）

// 输入：归一化弹幕 {nick, badge:{name,level}|null, text, ts, source, roomId}
// 输出：{ events: [...], decision: 'auto'|'pending'|'ignored'|'duplicate'|'room-not-allowed'|'locked' }

import { clipTitle } from './song-title.mjs';

// Keep the compatibility router in sync with crates/domain/src/danmaku.rs.
const requestPrefixes = [
  '我想听一首', '我要听一首', '我想听首', '我要听首', '想听一首', '想听首', '再听一首',
  '排队点一首', '排队点歌', '排队一首', '点歌一首',
  '点一首', '排一首', '来一首', '求一首', '点一曲', '排一曲', '来一曲', '求一曲',
  '点个歌', '排个歌', '我想听', '我要听',
  '点歌', '排队', '排歌', '点首', '排首', '来首', '求首', '点曲', '点播', '求歌', '想听',
  '点个', '排个', '排', '点',
];
const leadIns = ['帮我', '给我', '我想', '我要', '麻烦', '请', '再', '想'];
const titleQuotes = new Map([['《', '》'], ['「', '」'], ['“', '”'], ['‘', '’'], ['"', '"'], ["'", "'"]]);
const chatPhrases = new Set([
  '', '吗', '么', '了', '中', '中吗', '了吗', '了没', '一下',
  '可以吗', '可以么', '怎么点', '怎么排', '规则', '在哪里', '在哪',
  '要多久', '要排多久', '要等多久', '排多久', '第几了', '还有多久', '还要多久', '多久了', '多久', '多少钱', '还开吗',
  '怎么点歌', '怎么排队', '怎么弄', '到我了吗', '到我了没', '排到我了吗', '排到哪了',
  '到哪了', '几首了', '还有几首', '什么歌',
]);
const startsTitle = text => /^[ :：]/.test(text) || titleQuotes.has(text[0]);
const commandSyntax = text => text.replace(/[ ?？!！。.~～…,，、;；]+$/, '').replace(/[ 啦吧啊呀哦呢嘛]+$/, '');

export function parseCommand(text) {
  let input = String(text ?? '').trim().replace(/\s+/g, ' ').replace(/^[!！/]+ */, '');
  let prefix = requestPrefixes.find(key => input.startsWith(key));
  while (!prefix) {
    const leadIn = leadIns.find(key => input.startsWith(key));
    if (!leadIn) return null;
    input = input.slice(leadIn.length).trimStart();
    prefix = requestPrefixes.find(key => input.startsWith(key));
  }
  let rest = input.slice(prefix.length);
  if (['点', '点个', '排个'].includes(prefix) && !startsTitle(rest)) return null;
  if (prefix === '排' && rest.startsWith('骨')) return null;
  if (prefix === '排' && ['练中', '练一下'].includes(commandSyntax(rest))) return null;
  if (prefix === '排队' && ['成功了', '成功了吗', '好久了'].includes(commandSyntax(rest))) return null;
  if (['排队', '点歌'].includes(prefix) && rest.startsWith('的人')) return null;
  if (prefix.endsWith('首') && rest.startsWith('歌')) {
    const after = rest.slice(1);
    if (startsTitle(after) || ['', '吗', '么'].includes(commandSyntax(after))) rest = after;
  }
  let value = rest.replace(/^[ :：]+/, '');
  const syntax = commandSyntax(value);
  const blindbox = prefix !== '排' && syntax.endsWith('盲盒');
  if (blindbox) value = syntax.slice(0, -2).trimEnd();
  const plain = blindbox ? commandSyntax(value) : syntax;
  const quoted = plain.replace(/可以吗$/, '').trimEnd();
  if (quoted.length >= 2 && titleQuotes.get(quoted[0]) === quoted.at(-1)) {
    value = quoted.slice(1, -1).trim();
    const open = quoted[0], close = quoted.at(-1);
    if (!value || (open !== close && (value.includes(open) || value.includes(close)))) return null;
  } else if (/^[《》「」]|[《》「」]$/.test(plain) || plain.includes('《') !== plain.includes('》') || chatPhrases.has(plain)) {
    return null;
  }
  return blindbox
    ? { kind: 'blindbox', value: value.slice(0, 40) }
    : { kind: 'song', value: clipTitle(value) };
}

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
