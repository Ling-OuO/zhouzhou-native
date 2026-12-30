# Phase 0 功能清单与迁移边界

| 项目 | 值 |
| --- | --- |
| 审计对象 | `https://github.com/1225Sakura/zhouzhou-radio-pig` |
| 本地基线 | `<workspace>\zhouzhou-radio-pig` |
| 固定 Commit | `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108` |
| 审计范围 | 服务端入口、事件日志、reducer、弹幕/盲盒/自动开播/OBS/SSE/适配器及其测试 |
| 依据 | 以源码实际可执行行为为准；原仓库文档仅作为意图和需求编号参考 |
| 约束 | 只读审计；不修改原仓库、不提交代码 |

## 1. 运行拓扑与职责

原项目是零依赖 Node.js 本机服务，默认仅监听 `127.0.0.1:8787`（`使用/server/server.mjs:24-28,346`）。核心链路为：

1. 油猴脚本或 DyHub Webhook 将弹幕 POST 到 `/ingest/danmaku`。
2. 适配器校验并归一化为 `{roomId,nick,badge,text,ts,source}`，路由模块解析指令、去重、判定软优先级并生成请求事件。
3. 动作通过 `POST /action`、控制台 Dock 或 AHK 全局热键进入；reducer 将动作转换为事件。
4. `eventLog.mjs` 将事件以 JSONL 追加到 `使用/server/data/sessions/`，作为当前场次的唯一真相源。
5. 服务端每次从事件日志 `fold` 出状态，通过 `GET /state` 与 SSE `/events` 推送 `{state,timers,last,serverTime}`。
6. 叠层 `/overlay`、控制台 `/dock`、背景 `/bg` 由同一服务提供静态文件；OBS WebSocket 客户端负责叠层源的裁切贴合。
7. 可选后台任务：DyHub 房间探针/重连/Webhook 自愈、房间 live 自动开始、OBS 状态探测、AHK 热键文件生成。

原项目文档中提到的“浏览器本地折叠”并非服务端依赖；当前服务端每次 `view()` 都自行 `fold` 全量事件（`使用/server/server.mjs:79,83-89`）。

## 2. 功能需求清单（FR）

| FR | 能力 | 实际实现要点 | 主要源码 | 迁移备注 |
| --- | --- | --- | --- | --- |
| FR-01 | OBS 透明浏览器源叠层与背景 | 服务静态提供 `/overlay`、`/bg`；支持背景图 `bg.jpg/jpeg/png/webp`；OBS WebSocket 自动裁切叠层源 | `使用/server/server.mjs:248-274,294-301`；`使用/server/lib/obs.mjs:5-47` | 需保留静态 URL 与查询参数兼容；OBS 源名、URL、裁切算法要契约化 |
| FR-02 | 标题、进度 `x/N` | reducer 维护 `x`（开始唱次数）与 `N`（入队计数，移除/跳过会减）；`/state` 暴露完整状态 | `使用/server/lib/reducer.mjs:17-34,97-152,181-212` | 注意源码注释“只增”与实际 `N` 可减不一致，见状态机报告 |
| FR-03 | 弹幕点歌、盲盒、审核、软优先级、上限 | 解析三种指令；3 秒去重；房间硬约束；灯牌阈值自动通过；每人上限；重复歌策略；队列满只标 `full` | `使用/server/lib/danmaku.mjs:9-67`；`使用/server/lib/adapters/*.mjs` | 适配器入站、错误码和统计字段需与旧 API 一致 |
| FR-04 | 控制台 | `/dock` 静态页；动作、曲库、设置、备份、帧上传、恢复上一场等 HTTP API | `使用/server/server.mjs:287-326`；`使用/dock/*` | Rust 原生化时可替换 UI，但需保留或明确弃用 HTTP 兼容层 |
| FR-05 | 全局快捷键 | 服务生成 `hotkeys/keys.ahk`；AHK 脚本 POST `/action`；支持 F1–F7、F9 隐藏 | `使用/server/server.mjs:146-155,337-338`；`使用/hotkeys/*` | Windows 原生应用可直接注册热键，不必保留 AHK |
| FR-06 | 左上卡片 | 服务提供状态与计时；前端渲染最近已唱、累计等 | `使用/server/server.mjs:83-89`；`使用/overlay/*` | 属 UI 契约，服务端只保证字段 |
| FR-07 | 中央卡片 | 同上；当前歌、本首计时、盲盒信息 | `使用/server/server.mjs:83-89`；`使用/overlay/*` | 同上 |
| FR-08 | 计时口径 | 本首与整场纯唱按时间戳推导；休息暂停；结束冻结；墙钟含休息 | `使用/server/lib/reducer.mjs:42-47,200-212` | 时间基准和取整方式必须差分验证 |
| FR-09 | 盲盒抽歌 | 标签小写去空格、子串或编辑距离 ≤1；排除已抽；无匹配/抽空错误 | `使用/server/lib/blindbox.mjs:8-51` | `roll` 诱饵算法、随机数边界需兼容 |
| FR-10 | 揭晓 | `blindbox_draw` 写入 `reveal={title,tag,at,roll}`；前端播放 | `使用/server/lib/reducer.mjs:153-157` | 服务端只落事件，不负责动画 |
| FR-11 | 中场休息 | F2 切换 `break_start/break_end`；记录 `resumeTo` 与暂停累计 | `使用/server/lib/reducer.mjs:158-167,200-211,238-239` | 注意从 `break` 移除当前项、结束开播等边角状态 |
| FR-12 | 撤销与重唱 | F4 生成 `undo{targetSeq}`；F5 唱歌中 `song_resing`、待唱 `song_skip` | `使用/server/lib/reducer.mjs:10-15,138-152,248-265` | 撤销范围、连续撤销、`request_auto` 回退是核心兼容点 |
| FR-13 | 曲库 | 增删改、批量粘贴、网易云/QQ 导入；`library.json` 持久化；变更日志 | `使用/server/server.mjs:122-143,158-173,309-311`；`使用/server/lib/blindbox.mjs:55-73` | 导入行为与 `library.log` 记录范围并不一致 |
| FR-14 | 场次、归档、恢复、重置 | JSONL 当前场；启动续接 2h 内未结束场；否则归档；恢复复制上一场并追加 `session_restore` | `使用/server/lib/eventLog.mjs:23-68,129-170` | 需明确是否保留旧 JSONL 完全兼容 |
| FR-15 | 空队列提示与续上 | `isEmpty=idle && queue.length===0`；新入队恢复待唱 | `使用/server/lib/reducer.mjs:200-211` | 无独立完成态 |
| FR-16 | 画布与外观设置 | `settings.layout/style/statusTexts`；布局 bounds 触发 OBS 贴合 | `使用/server/server.mjs:190-199,313-319`；`使用/server/lib/obs.mjs:22-47` | 配置 schema 与嵌套合并规则需固化 |
| FR-17 | 不碰音频 | 服务端没有音频播放/采集实现 | 全服务端源码 | 原生化不得引入音频链路 |

## 3. 扩展功能清单（超出原始 FR 的已实现能力）

| 能力 | 行为摘要 | 源码 |
| --- | --- | --- |
| 房间自动开始 | 每 10 秒探测 DyHub；仅当房间 `live`、未在直播、且新 `startedAt` 晚于手动结束时间时自动开始；结束后先开新场 | `使用/server/lib/autoStart.mjs:9-17`；`使用/server/server.mjs:92-93` |
| 手动结束持久阻塞 | `endStream/endSession` 将 `settings.autoStartBlockedAt` 写盘；重置、忽略、重启后同一场仍不自动开播 | `使用/server/server.mjs:114` |
| DyHub 探针 | 5 秒缓存 GET `/api/rooms`；`closed/error` 且非 `listening` 时每 5 分钟尝试重连；每 15 秒检查并补注册 Webhook | `使用/server/server.mjs:36-71` |
| OBS 状态 | 10 秒缓存查询场景、`舟粥电台叠层` 源、虚拟摄像头 | `使用/server/server.mjs:181-182` |
| OBS 贴合 | 将 1080×1920 设计坐标映射到 OBS 画布，按 bounds 计算裁切并保留用户拖动偏移 | `使用/server/lib/obs.mjs:19-47` |
| 系统字体 | 读取 HKLM/HKCU 字体注册表，按 GBK 解码、清洗名称、中文排序 | `使用/server/server.mjs:232-243` |
| 背景与帧上传 | `/bg/image` 提供用户背景图；`/frames` 上传/列出 PNG/WebP/JPG | `使用/server/server.mjs:296-301` |
| 备份恢复 | `/backup` 导出/导入 `{settings,library}`（含 `dyhubSecret`） | `使用/server/server.mjs:298-299` |
| 复盘 Markdown | `/recap` 按当前已唱列表与纯唱时长生成文本 | `使用/server/lib/recap.mjs:9-20`；`使用/server/server.mjs:320-323` |
| 窗口记忆/置顶 | `/window/size` 写 `hotkeys/window.txt`；`/window/top` 调 PowerShell `pin.ps1` | `使用/server/server.mjs:155,313,317` |

## 4. 核心模块清单

| 模块 | 入口/导出 | 输入 | 输出/副作用 | 迁移优先级 |
| --- | --- | --- | --- | --- |
| HTTP 服务 | `server.mjs` | HTTP 请求、环境变量 `PORT/DYHUB_URL` | JSON/静态/SSE；写数据文件；启动后台定时器 | P0 |
| reducer | `fold/applyAction/deriveTimers/initialState/UNDOABLE/fmt` | 事件数组、settings、动作 | 纯状态/事件/计时结果；无 I/O | P0 |
| eventLog | `init/append/appendAll/reset/restore/summarize` 等 | 事件、时间 | JSONL 文件、归档、上一场摘要 | P0 |
| 弹幕路由 | `parseCommand/createRouter` | 归一化输入、settings、state | 决策与事件；进程内去重 Map | P0 |
| 盲盒 | `matchesTag/candidates/draw/parseBulk/nextId` | 曲库、标签、已抽集合 | 抽中歌曲与 `roll`；随机 ID | P0 |
| 适配器 | `validate/verifySignature` | 原始请求体/headers | 归一化输入或 `null` | P0 |
| 自动开始 | `shouldAutoStart` | state、DyHub 探针、settings | 布尔决策 | P1 |
| SSE | `createSseHub` | 事件名与 JSON 数据 | 保持连接、广播、心跳 | P1 |
| OBS | `obsReachable/callObs/fitOverlaySource` | bounds、APPDATA 配置 | obs-websocket 调用 | P1 |
| 复盘 | `recapMarkdown` | state、timers、sessionId | Markdown 字符串 | P2 |

## 5. 持久化与外部依赖

- **本地数据**：`settings.json`、`settings.default.json`、`library.json`、`library.log`、`sessions/*.jsonl`、`sessions/archive/*.jsonl`、`sessions/.last-dismissed`、`frames/*`、`hotkeys/keys.ahk`、`hotkeys/window.txt`。详见 `phase0-data-formats.md`。
- **外部网络**：DyHub 默认 `http://127.0.0.1:8757`（可由 `DYHUB_URL` 覆盖）；网易云/QQ 歌单抓取；OBS WebSocket `ws://127.0.0.1:<port>`。
- **本机进程/系统**：AHK 路径固定 `C:\Program Files\AutoHotkey\v2\AutoHotkey64.exe`；PowerShell `pin.ps1`；Windows 字体注册表；`tasklist` 检查 AHK。
- **浏览器界面**：`/overlay`、`/dock`、`/bg` 及 `/shared/reducer.mjs`。

## 6. 审计基线中发现的高风险差异

以下问题不应在 Rust 移植时被“顺手修正”而未做决策；详见状态机、事件契约、API 与数据格式报告：

1. `reducer.mjs` 存在重复 `case 'session_end'`，第二个 `s.locked = true` 分支不可达（`reducer.mjs:78-80,168-170`）。实际事件不会把 `locked` 设为 `true`；而文档声称结束开播会锁定点歌。`session_new` 也不清除 `locked`。
2. `POST /fix/reconnect` 使用 `d.data`，但 `probeDyhub()` 返回扁平对象；成功响应实际只剩 `{"ok":true}`（`server.mjs:39-71,315`），且 5 秒探针缓存可能使“立即重连”不立即发网。
3. OBS URL 与 DyHub Webhook 注册 URL 硬编码 `127.0.0.1:8787`，与 `PORT` 可配置相冲突（`obs.mjs:34`；`server.mjs:65`）。
4. `eventLog.summarize().sung` 直接统计原始 `song_start`，不感知撤销；`foldTotalMs` 又只跳过被 `undo` 的事件且不处理 `song_skip/queue_remove`，与 reducer 语义不完全一致（`eventLog.mjs:102-127`）。
5. 服务端实际 SSE 只广播 `state` 与 `action`，不广播架构文档所称的原始 `event`；无 `Last-Event-ID` 重放。
6. `/settings` 直接写 settings，不生成 `settings_update` 事件；`/action updateSettings` 会生成事件，但服务端仍只做根层浅合并并落盘。`UNDOABLE` 包含 `settings_update`，但无法回滚已落盘 settings。
7. 结束场次后自动开新场的动作白名单包含 `approve` 却遗漏 `F6`；`endStream` 有 `not-live` 校验，`endSession` 没有。
8. `restore` 后 `log.get().sessionId` 是新文件名 ID，而 `fold` 的 `state.sessionId` 来自复制日志首条 `session_new` 的旧 ID；`/health`、`/recap` 与 `/state` 会给出不同 sessionId。

## 7. 建议的 Rust 迁移边界

- **先固化兼容层**：事件信封、事件顺序、`fold` 语义、计时公式、盲盒随机边界、JSONL 读写与 API 响应码。
- **把已知源码差异做成显式兼容开关或决策记录**：尤其是 `session_end.locked`、`settings_update` 撤销、`fix/reconnect` 响应、`F6` 结束场次行为。
- **数据层可替换但需提供迁移器**：建议 Rust 核心先读取旧 JSONL/JSON，验证回放结果一致，再迁移到 SQLite/新 schema。
- **HTTP/SSE 可作为兼容边**：Slint 原生 UI 可直接调用核心服务；若要继续支持旧 Dock/叠层/AHK，保留本机 HTTP/SSE 契约。
- **禁止扩大范围**：本次 Phase 0 仅建立可验证基线，不修改原项目运行行为。
