// 舟粥电台 · auto-start decision (pure)
// 对应：PROP-12 自动开播；修复：手动结束后同一场直播不能每10秒又被拉起来。

/**
 * 只在一个新的直播场次开始时允许自动开播：
 * - 用户手动结束（state.endedAt）后，DyHub 同一场直播的 startedAt 早于 endedAt → 不再自动恢复；
 * - 等直播间重新开播（startedAt > endedAt）才允许下一次自动开始。
 */
export function shouldAutoStart(s, d, settings = {}) {
  if (settings.autoStartOnLive === false) return false;
  if (!d || d.status !== 'live') return false;
  if (s.startedAt && !s.endedAt) return false;
  if (s.endedAt && !(Number(d.startedAt) > Number(s.endedAt))) return false;
  // 手动结束后把 end 时刻持久化到 settings.autoStartBlockedAt：重置出新场、忽略上一场、或重启服务后，同一场直播仍不能自动开播。
  if (Number(settings.autoStartBlockedAt) && !(Number(d.startedAt) > Number(settings.autoStartBlockedAt))) return false;
  return true;
}
