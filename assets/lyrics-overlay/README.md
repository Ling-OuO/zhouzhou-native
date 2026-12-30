# lyrics-overlay/ · 歌词版 OBS 浏览器源

OBS「浏览器源」→ `http://127.0.0.1:8787/lyrics-overlay`

- 旧版 `/overlay` 路由与视觉保持不变。
- 新叠层监听 `/events` 与 `/state`，按真实 `song.startedAt/pausedAcc/pauseStart` 计时高亮。
- 歌词由 `/lyrics/current` 查询：优先 AMLL TTML DB（逐词/逐行 TTML），回退网易云 LRC；带缓存、超时、限速与来源标记。
- 查询不到真实歌曲时长时明确显示「时长未知」，不会使用默认 4:00；未开唱时仅显示「已入队」，不冒充播放中。
- URL 可加 `?preview=1` 在普通浏览器中预览深色背景；OBS 中默认透明。
