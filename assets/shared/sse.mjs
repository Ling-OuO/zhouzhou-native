// 舟粥电台 · SSE 广播
// 对应：FR-04 · ADR-002 · 任务 T-P1-01
// 契约：架构总览 §3
// 状态：已实现 2026-12-27（待 Phase 1 验收 T-P1-08）

// 零依赖 SSE：一个 text/event-stream 响应 + res.write()。15 s 心跳防止代理/CEF 断开。
export function createSseHub() {
  const clients = new Set();
  const ping = setInterval(() => { for (const c of clients) { try { c.write(': ping\n\n'); } catch { clients.delete(c); } } }, 15000);
  ping.unref?.();
  return {
    add(res) {
      res.writeHead(200, {
        'content-type': 'text/event-stream; charset=utf-8',
        'cache-control': 'no-cache, no-transform',
        connection: 'keep-alive',
        'access-control-allow-origin': '*',
        'x-accel-buffering': 'no',
      });
      res.write('retry: 2000\n\n');
      clients.add(res);
      res.on('close', () => clients.delete(res));
    },
    send(res, event, data) { try { res.write('event: ' + event + '\ndata: ' + JSON.stringify(data) + '\n\n'); } catch { /* closed */ } },
    broadcast(event, data) {
      const frame = 'event: ' + event + '\ndata: ' + JSON.stringify(data) + '\n\n';
      for (const c of clients) { try { c.write(frame); } catch { clients.delete(c); } }
    },
    get size() { return clients.size; },
  };
}
