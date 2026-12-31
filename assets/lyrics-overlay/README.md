# lyrics-overlay/ · 歌词版 OBS 浏览器源

OBS「浏览器源」→ `http://127.0.0.1:8787/lyrics-overlay`

- 旧版 `/overlay` 路由与视觉保持不变，两者可同时使用。
- 新叠层监听 `/events` 与 `/state`，优先消费服务端 canonical `playback`（`currentTimeMs` / `observedAtMs` / `paused` / `durationMs` / `positionSource`）；旧服务端缺少这些字段时才回退 `song.startedAt` / `pausedAcc` / `pauseStart`。当前 `positionSource=host-clock` 表示宿主计时，不是音频解码时钟；`seekSupported=false`（`no-audio-player-integration`），不伪造 seek 能力。只有实际开唱（`status=singing` 且已有 `startedAt`）才高亮，暂停时冻结，仅“已入队”显示“等待开唱”，不会把入队当作播放。
- 歌词通过只读 `GET /lyrics/current` 查询：优先 AMLL TTML DB（逐词/逐行 TTML），回退网易云 LRC；带缓存、超时、限速与来源标记。GET 不写曲库、不触发 SSE；需要显式持久化时由主程序或接口调用 `POST /lyrics/current/resolve`，仅在稳定 `songId` 或唯一规范化歌名+歌手匹配时写回，同名多候选拒绝写回。
- 查询不到真实歌曲时长时明确显示「时长未知」，不会使用默认 4:00；未开唱时仍显示当前歌曲。
- 拿不到歌词时显示明确空态与「重新查找歌词」按钮，同时保留当前歌曲信息。瞬态失败（超时/限流/不可用/5xx）自动按 1s、2s 最多重试两次；SSE 断开按 1s 起指数退避、上限 10s 重连；手动点击立即重试。
- URL 可加 `?preview=1` 在普通浏览器中预览深色背景；OBS 中默认透明。

## 预设模板（`?preset=`）

| 预设 ID | 说明 |
| --- | --- |
| `amll_like`（默认） | AMLL / Apple Music 风格：当前行居中聚焦，上一行/下一行降低透明度，逐词高亮扫过，支持翻译/音译，封面模糊/渐变背景 |
| `clean_transparent` | OBS 透明歌词：顶部透明、底部轻微黑色渐变，安全边距，长句自动缩放/换行，文字描边+阴影保证可读 |
| `ktv_glow` | KTV / Neon：当前行按 canonical 播放进度扫光，文字描边与柔光；可用 `accent` 覆盖主色，不做满屏特效 |
| `soft_neon` | 柔光霓虹：圆角玻璃卡片配柔和双色光晕，歌词仍是主角，信息克制 |

示例：

- `http://127.0.0.1:8787/lyrics-overlay`（默认 `amll_like`）
- `http://127.0.0.1:8787/lyrics-overlay?preset=clean_transparent`
- `http://127.0.0.1:8787/lyrics-overlay?preset=ktv_glow&accent=%23ff4fa3`
- `http://127.0.0.1:8787/lyrics-overlay?preset=soft_neon&preview=1`

别名：`amll`/`amll-like`、`clean`/`clean-transparent`/`transparent`/`obs`、`ktv`/`ktv-glow`、`neon`/`soft-neon`。未知预设回退到配置的 `defaultPreset`（`amll_like`）。

## 配置与 CSS 变量

- `presets.json`：`version`、`defaultPreset` 与每个预设的 `id` / `label` / `description` / `variables`。服务端 `GET /lyrics/config` 返回同一份配置，前端加载失败时回退读取 `./presets.json`，再失败则使用 CSS 内置的 `amll_like` 默认值。
- 所有视觉都由 `--ly-*` CSS 自定义属性驱动：颜色（`--ly-ink`/`--ly-sub`/`--ly-accent`/`--ly-accent-2`/`--ly-word-*`）、歌词字号与间距、透明度与聚焦缩放、描边/柔光/阴影、面板与卡片、背景与底部渐变、安全边距、进度条、聚焦比例 `--ly-focus-ratio`、KTV 扫光 `--ly-ktv-base`/`--ly-ktv-fill`。
- 运行时 `applyPreset()` 把当前预设的变量写到 `body` 的 inline style，优先级高于 `body[data-preset]` 默认块；切换预设会先移除上一组变量。`?accent=%23rrggbb`（或 6 位十六进制、3 位简写）覆盖 `--ly-accent`，非法值忽略。
- 稳定样式钩子 `data-amll-role`：`now-playing`、`cover`、`song-title`、`artist`、`status`、`duration`、`progress`、`lyrics-panel`、`lyrics-viewport`、`lyrics-track`、`lyric-line`、`lyric-main`、`lyric-word`、`translation`、`roman`、`empty-state` 等，可在自定义 CSS 中直接选择。
- 长句适配：JS 依据文本显示宽度计算 `--ly-line-scale`（0.58–1）并写入 `data-fit="normal|long|xlong"`；CSS 同时使用 `white-space: pre-wrap` 与 `overflow-wrap: anywhere`，缩放后仍超长时自动换行，不溢出。
- 扫光进度：JS 按 canonical/宿主计时写入 `--ly-word-progress`（`amll_like` 当前词）与 `--ly-line-progress`（`ktv_glow` 当前行）；暂停时两者都冻结。未开唱/已结束不写入进度。
- 封面：当前仅使用渐变占位（不伪造专辑封面）；若后续状态提供 `current.cover` 的合法 URL，会显示封面并用作模糊背景。
- 兼容性：未使用 `color-mix()`，适配较旧 OBS CEF；渐变文字包在 `@supports ((-webkit-background-clip: text) or (background-clip: text))` 内，不支持时回退为纯色高亮。

## 测试

- `node tests/lyrics-overlay/presets.test.mjs`（预设配置、CSS/HTML/JS 契约、变量应用、真实进度、未知时长、长句缩放）
- `node tests/lyrics-overlay/playback-clock.test.mjs`（canonical 时钟、暂停冻结、未知时长与旧服务回退）
- `cargo test -p zhouzhou-overlay-server --test lyrics_overlay_contract`（HTTP 路由、`/lyrics/config`、GET 只读、精确绑定、静态资产、旧 overlay 保留）
