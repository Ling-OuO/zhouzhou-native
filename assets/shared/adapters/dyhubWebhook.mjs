// 舟粥电台 · 适配器 B：DyHub Webhook 入站校验与映射
// 对应：FR-03 · ADR-006 · 任务 T-P2-01
// 契约：弹幕输入契约 §1/§5；SRC-003
// 状态：已实现 2026-12-27（待 Phase 2 验收 T-P2-05）

import { createHmac, timingSafeEqual } from 'node:crypto';
// DyHub 推送的就是它的 DanmakuEvent；只处理 type==='chat'。
// 校验：可选 HMAC（settings.dyhubSecret 非空时必须带 X-DyHub-Signature: sha256=<hex>）
export function verifySignature(rawBody, headers, secret) {
  if (!secret) return true;
  const h = String(headers['x-dyhub-signature'] ?? '');
  const m = h.match(/^sha256=([0-9a-f]+)$/i);
  if (!m) return false;
  const expect = createHmac('sha256', secret).update(rawBody).digest('hex');
  try { return timingSafeEqual(Buffer.from(expect, 'hex'), Buffer.from(m[1], 'hex')); } catch { return false; }
}
export function validate(body) {
  if (!body || typeof body !== 'object') return null;
  if (body.type !== 'chat') return null;                       // 只取弹幕；gift/like/member 等忽略
  const text = String(body.data?.content ?? '').replace(/\[[^\]]{1,12}\]/g, '').trim();   // 去掉 [比心] 等表情占位
  if (!text) return null;
  const fc = body.user?.fansClub;
  return {
    roomId: body.roomId ? String(body.roomId) : '',
    nick: String(body.user?.nickname ?? '').slice(0, 40),
    badge: fc && Number.isFinite(Number(fc.level)) ? { name: String(fc.name ?? ''), level: Number(fc.level) } : null,
    text,
    ts: Number(body.ts) || Date.now(),
    source: 'dyhub',
  };
}
