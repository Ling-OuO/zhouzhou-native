// 舟粥电台 · OBS obs-websocket 最小客户端（本机免密）
// 用途：叠层源自动贴合面板范围（PROP-09）· 对应 FR-01/16
import { readFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';
export const OVERLAY_SOURCE = '舟粥电台叠层';
function port() { try { const p = join(process.env.APPDATA, 'obs-studio', 'plugin_config', 'obs-websocket', 'config.json'); if (existsSync(p)) { const c = JSON.parse(readFileSync(p, 'utf8')); if (c.server_enabled) return Number(c.server_port) || 4455; } } catch {} return null; }
export function obsReachable() { return port() != null; }
export async function callObs(requestType, requestData = {}, timeoutMs = 4000) {
  const p = port(); if (!p) throw new Error('obs-websocket disabled');
  const ws = new WebSocket('ws://127.0.0.1:' + p);
  const done = new Promise((resolve, reject) => {
    const timer = setTimeout(() => { try { ws.close(); } catch {} reject(new Error('obs timeout')); }, timeoutMs);
    ws.onopen = () => ws.send(JSON.stringify({ op: 1, d: { rpcVersion: 1 } }));
    ws.onmessage = (m) => { const d = JSON.parse(String(m.data)); if (d.op === 2) ws.send(JSON.stringify({ op: 6, d: { requestType, requestId: 'r1', requestData } })); else if (d.op === 7) { clearTimeout(timer); ws.close(); if (d.d.requestStatus.result) resolve(d.d.responseData); else reject(new Error(d.d.requestStatus.comment || 'obs error')); } };
    ws.onerror = () => { clearTimeout(timer); reject(new Error('obs connect failed')); };
  });
  return done;
}
let lastApplied = '';
// 把叠层浏览器源缩到 bounds（设计稿像素→画布），只改裁切；位置保留用户拖动后的屏幕偏移。
// 偏移 = 当前 positionX/Y - 当前裁切起始 = 用户相对自动位置的移动量。这样队列变长/布局改变只重算裁切，不再把源挪回预设位置。
export async function fitOverlaySource(bounds, pad = 24) {
  if (!bounds || !bounds.w || !bounds.h) return null;
  const v = await callObs('GetVideoSettings');
  const cw = Number(v.baseWidth), ch = Number(v.baseHeight); if (!cw || !ch) return null;
  const sx = cw / 1080, sy = ch / 1920;   // 设计稿 → 画布
  const x = Math.max(0, Math.round((bounds.x - pad) * sx)), y = Math.max(0, Math.round((bounds.y - pad) * sy));
  const w = Math.min(cw - x, Math.round((bounds.w + pad * 2) * sx)), h = Math.min(ch - y, Math.round((bounds.h + pad * 2) * sy));
  const key = [x, y, w, h, 'crop'].join(',');
  if (key === lastApplied) return { skipped: true, x, y, w, h };
  if (bounds.w > cw || bounds.h > ch) { return { error: 'bounds larger than canvas', bounds }; }
  const sc = await callObs('GetSceneList'); const scene = sc.currentProgramSceneName;
  // 源始终 = 画布全分辨率（文字清晰）；场景项用裁切只露出组件范围；URL 固定不变 → 不再重载页面
  const url = 'http://127.0.0.1:8787/overlay';
  const cur = await callObs('GetInputSettings', { inputName: OVERLAY_SOURCE }).catch(() => null);
  if (!cur || cur.inputSettings.url !== url || Number(cur.inputSettings.width) !== cw || Number(cur.inputSettings.height) !== ch) {
    await callObs('SetInputSettings', { inputName: OVERLAY_SOURCE, inputSettings: { url, width: cw, height: ch }, overlay: true });
  }
  const items = await callObs('GetSceneItemList', { sceneName: scene });
  const it = items.sceneItems.find((i) => i.sourceName === OVERLAY_SOURCE); if (!it) return { error: 'source not in scene' };
  const tr = it.sceneItemTransform || (await callObs('GetSceneItemTransform', { sceneName: scene, sceneItemId: it.sceneItemId })).sceneItemTransform;
  const offsetX = Math.round((Number(tr.positionX) || 0) - (Number(tr.cropLeft) || 0));
  const offsetY = Math.round((Number(tr.positionY) || 0) - (Number(tr.cropTop) || 0));
  const cropL = Math.max(0, x), cropT = Math.max(0, y), cropR = Math.max(0, cw - (x + w)), cropB = Math.max(0, ch - (y + h));
  await callObs('SetSceneItemTransform', { sceneName: scene, sceneItemId: it.sceneItemId, sceneItemTransform: { positionX: x + offsetX, positionY: y + offsetY, alignment: Number(tr.alignment ?? 5), boundsType: 'OBS_BOUNDS_NONE', scaleX: 1, scaleY: 1, cropLeft: cropL, cropTop: cropT, cropRight: cropR, cropBottom: cropB } });
  lastApplied = key;
  return { x, y, w, h, positionX: x + offsetX, positionY: y + offsetY, offsetX, offsetY };
}
