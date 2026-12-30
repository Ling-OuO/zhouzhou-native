// 舟粥电台 · 复盘导出（当前场次歌单 Markdown）
// 对应：FR-14 延伸 · 任务 T-P3-06
// 状态：已实现 2026-12-29；由 server.mjs 的 GET /recap 调用

/**
 * 由当前状态与计时推导结果生成「本场歌单」Markdown。
 * 纯函数；不写文件，不访问网络。
 */
export function recapMarkdown({ sessionId = '', state = {}, timers = {} } = {}) {
  const sung = Array.isArray(state.sung) ? state.sung : [];
  const minutes = Math.round(Number(timers.totalMs || 0) / 60000);
  return [
    '# 舟粥电台 · 本场歌单 ' + sessionId,
    '',
    '已唱 ' + sung.length + ' 首 · 纯唱 ' + minutes + ' 分钟',
    '',
    ...sung.map((x, i) => (i + 1) + '. ' + x.title + '（' + Math.round((x.ms || 0) / 1000) + 's）'),
  ].join('\n');
}
