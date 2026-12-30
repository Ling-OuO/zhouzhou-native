// 舟粥电台 · 适配器 A：油猴脚本入站校验
// 对应：FR-03 · ADR-006 · 任务 T-P2-02
// 契约：弹幕输入契约 §1/§5
// 状态：已实现 2026-12-27（待 Phase 2 验收 T-P2-05）

export function validate(body) {
  if (!body || typeof body !== 'object') return null;
  if (body.source !== 'userscript') return null;
  const text = String(body.text ?? '').trim();
  if (!text) return null;
  if (!('badge' in body) || body.badge === undefined) return null;   // 无灯牌必须显式 null
  return {
    roomId: body.roomId ? String(body.roomId) : '',
    nick: String(body.nick ?? '').slice(0, 40),
    badge: body.badge && Number.isFinite(Number(body.badge.level)) ? { name: String(body.badge.name ?? ''), level: Number(body.badge.level) } : null,
    text,
    ts: Number(body.ts) || Date.now(),
    source: 'userscript',
  };
}
