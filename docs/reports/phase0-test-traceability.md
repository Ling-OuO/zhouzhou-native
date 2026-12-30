# Phase 0 测试基线与需求追踪

| 项目 | 值 |
| --- | --- |
| 审计基线 | `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108` |
| 原项目测试命令 | `cd <workspace>\zhouzhou-radio-pig\开发 && node --test` |
| 验证结果 | **54/54 通过**（既有基线，本审计未改动原项目代码） |
| 手工 E2E | `开发/tests/e2e.mjs`（不属于 `node --test` 自动发现范围，需运行中的服务/浏览器/OBS/AHK） |
| 重要说明 | `开发/tests/README.md` 仍称“全部用例 skip”，与当前实际 54 项非 skip 测试不符，文档已过期 |

## 1. 自动测试分布

| 文件 | 用例数 | 覆盖对象 | 主要 FR/AC | 性质 |
| --- | ---: | --- | --- | --- |
| `reducer.test.mjs` | 16 | `fold/deriveTimers/applyAction/fmt` | FR-02/08/09/11/12/15；AC-02/06/09/11/12 | 纯函数行为测试 |
| `danmaku.test.mjs` | 10 | 解析、路由、适配器、HMAC | FR-03；AC-03 | 纯函数 + 加密测试 |
| `blindbox.test.mjs` | 3 | 标签匹配、抽签、批量解析、ID | FR-09/13；AC-04/10 | 纯函数/随机边界 |
| `recap.test.mjs` | 2 | 复盘 Markdown | FR-14 延伸 | 字符串快照 |
| `autostart.test.mjs` | 5 | 自动开播、锁定/新场源码约束 | FR-14 + PROP-12 | 纯函数 + 源码字符串断言 |
| `encoding.test.mjs` | 18 | 编码、启动包、UI/静态资源/品牌/性能/Bugfix 回归 | 非功能/多 FR 回归 | 源码/资产字符串断言 |
| **合计** | **54** | — | — | — |

## 2. `reducer.test.mjs` 逐项追踪

| # | 用例（源码行） | 覆盖规则 | 关联模块/风险 |
| ---: | --- | --- | --- |
| 1 | `回放 session_new + queue_add + song_start → x=1、status=singing、N=1`（L25） | 基础回放、`x/N/status/current` | FR-02/15；未覆盖 `queue_add` 的 `seq→itemId` 显式断言 |
| 2 | `计时推导：startedAt 10s 前…休息期间不增长；续上后累加`（L35） | `songMs/totalMs/breakMs`、休息暂停/恢复 | FR-08/11；未覆盖 `resumeTo='idle'` |
| 3 | `F4 撤销最后一条 song_start → x 回退、状态回 idle`（L54） | 单级撤销、自动 `session_start` 占号、二次撤销失败 | FR-12；未覆盖多级撤销/撤销其它事件 |
| 4 | `F5 重唱 → x 不变、计时重走、盲盒歌放回候选`（L68） | `song_resing`、盲盒放回、`x` 不变 | FR-09/12 |
| 5 | `盲盒条目抽过一次后再按 F3 → already-drawn`（L84） | 盲盒幂等/错误码 | FR-09；未测试 `not-idle`/`not-blindbox` 的完整矩阵 |
| 6 | `待唱态 F5 = 跳过（PROP-02）→ 当前条目出队、盲盒歌放回`（L93） | `song_skip`、盲盒放回、`N` 变化未显式断言 | FR-09/12 |
| 7 | `队列唱完 → idle 且 isEmpty；新入队 → N+1、非空、待唱`（L105） | 空队列、`isEmpty`、新入队恢复 | FR-15 |
| 8 | `恢复上一场：回放归档日志得到相同状态`（L121） | 追加 `session_restore` 后状态一致 | FR-14；未覆盖 eventLog 文件复制/ID 差异 |
| 9 | `待确认：request_in → pending；F6 通过 → 入队；F7 拒绝`（L132） | 审核流、`N`、无 pending 错误 | FR-03/12；未测试指定 `requestId` |
| 10 | `request_auto 直接入队；undo 通过后回到待确认`（L146） | `request_auto` 撤销特例 | FR-03/12 |
| 11 | `空队列按 F1/F5 报 queue-empty；F3 非盲盒；休息中 F1 报 break`（L156） | 错误码分支 | FR-02/09/11 |
| 12 | `F3 盲盒：draw 返回 song → blindbox_draw；无候选 → no-match/exhausted`（L168） | 盲盒事件、`reveal.roll`、draw 错误透传 | FR-09/10；`exhausted` 只由 draw 桩返回，未在 reducer 单测中覆盖真实 `blindbox.draw` |
| 13 | `整场累计 = 已唱完片段 + 当前段；删除正在唱的条目会归档已唱时间`（L178） | `total.acc`、`queue_remove` 当前项 | FR-08/11；未覆盖 `break` 中删除当前项 |
| 14 | `移除与跳过让 N 减 1；拒绝从不计数`（L190） | `N` 实际可减、拒绝不计数 | 与 reducer 头部“只增”注释矛盾 |
| 15 | `总时长（墙钟）从开始开播起算…结束冻结；纯唱累计不含休息`（L200） | `wallMs/totalMs` 冻结、`fmt.clock` | FR-08；同时断言 `fmt.clock` |
| 16 | `fmt：mm:ss 与 时分秒`（L215） | `fmt.mmss/hms` | 展示格式 |

覆盖缺口：`settings_update`、`overlay_hidden`、`queue_rename/move`、`F2` 从 `idle` 进入休息、`resumeTo='idle'`、`undoLevels>1`、`endStream/endSession`、`startStream` 重复调用、`break` 中移除当前项、`session_end` 后 `locked` 均未直接测试。

## 3. `danmaku.test.mjs` 逐项追踪

| # | 用例（源码行） | 覆盖规则 | 关联模块/风险 |
| ---: | --- | --- | --- |
| 1 | `解析：排队 晴天 / 排 晴天 / 排队 xx 盲盒 / 其它忽略`（L14） | 指令正则、空白归一、忽略非法 | `parseCommand`；未覆盖 40 字截断 |
| 2 | `软优先级：灯牌≥5 自动通过；等级不足/无灯牌进待确认`（L23） | 阈值、999 关闭、badge 归一 | `createRouter` |
| 3 | `队列满 → pending 且 full:true；非指令 ignored；锁定 locked`（L35） | `queueMax` 仅标记、locked 决策 | `createRouter`；未测试真实 `state.locked=true` 来源 |
| 4 | `去重：同 (nick,text) 3 秒内重复；房间不匹配 room-not-allowed`（L43） | 3 秒去重、窗口、房间硬约束 | `createRouter`；未测试 200 条 Map 淘汰 |
| 5 | `DyHub 适配器：只取 chat；fansClub→badge；去表情；HMAC`（L52） | 适配器过滤、映射、签名正确/错误/空 secret | `dyhubWebhook`；未测试 `timingSafeEqual` 长度异常细节 |
| 6 | `自动通过：开关关闭时…进待确认`（L67） | `autoApproveEnabled` | `createRouter` |
| 7 | `自动通过：仅粉丝团…无灯牌不自动`（L73） | `autoApproveFanClubOnly` | `createRouter` |
| 8 | `每人同时排队上限…拒绝`（L79） | `perUserQueueMax`、`queue+pending` 统计 | `createRouter` |
| 9 | `重复歌处理：reject/notify/allow`（L86） | `duplicatePolicy`、标题归一、`dup` 标记 | `createRouter`；未覆盖盲盒标签重复（代码仅对 song 生效） |
| 10 | `油猴适配器：必须显式 badge 字段`（L96） | `userscriptIngress` 必填字段、类型归一 | `userscriptIngress`；未覆盖空 text/缺 source |

覆盖缺口：`parseCommand` 空白/截断、`per-user-cap` 无昵称边界、`queueMax` 与自动通过同时发生、适配器 `ts` 默认/异常、路由统计副作用未在 HTTP 层测试。

## 4. `blindbox.test.mjs` / `recap.test.mjs` / `autostart.test.mjs`

### 4.1 `blindbox.test.mjs`（3）

| # | 用例（行） | 覆盖规则 |
| ---: | --- | --- |
| 1 | `模糊匹配：少一字/多空格/大小写仍命中`（L15） | `norm`、子串、编辑距离 ≤1、`candidates` |
| 2 | `draw 排除 drawn；结果与 roll 正确`（L24） | 不重复、`exhausted/no-match`、`roll` 长度与真结果位置 |
| 3 | `parseBulk 解析…跳过空行，支持中文逗号`（L37） | 批量格式、标签分隔、`nextId` 非确定 |

### 4.2 `recap.test.mjs`（2）

| # | 用例（行） | 覆盖规则 |
| ---: | --- | --- |
| 1 | `recapMarkdown：当前场次 → 可读歌单 Markdown`（L5） | 标题、数量、四舍五入分钟、逐首秒数取整 |
| 2 | `recapMarkdown：空场也生成有效标题与空列表`（L10） | 空场输出 |

### 4.3 `autostart.test.mjs`（5）

| # | 用例（行） | 覆盖规则 |
| ---: | --- | --- |
| 1 | `autoStart：新开播可以自动开始，正在直播不重复开始`（L7） | `shouldAutoStart` 基本条件 |
| 2 | `autoStart：手动结束后同一场不再拉起；新 live 才自动开始`（L12） | `endedAt`/`startedAt` 比较、关闭开关、非 live |
| 3 | `session_start 后 locked=false，新点歌不被永久拦住`（L21） | `session_start` 清 `endedAt/locked`；**未断言 `session_end` 后 `locked=true`** |
| 4 | `手动结束持久阻塞在重置/忽略后仍生效`（L33） | `autoStartBlockedAt` 与 `d.startedAt` 比较 |
| 5 | `新一场：结束后下一次动作不再靠 10 分钟阈值继承旧计时（源码约束）`（L38） | 仅源码字符串断言：重置白名单、无 10 分钟阈值、`autoStartBlockedAt`、autoStart 用 `let s` |

注意：第 5 项是源码文本约束，不执行 HTTP 行为；它不覆盖 `F6` 遗漏、`approve` 重置后 pending 丢失等实际行为。

## 5. `encoding.test.mjs` 逐项追踪（18）

| # | 用例（行） | 覆盖对象 | 性质/备注 |
| ---: | --- | --- | --- |
| 1 | `启动包 .ps1 全部带 UTF-8 BOM`（L9） | `使用/启动包/*.ps1` | 编码回归 |
| 2 | `用户入口 .cmd 全部为 ASCII + CRLF`（L14） | 启动包 `.cmd` | 编码回归 |
| 3 | `项目目录/文件名没有 GBK↔UTF-8 乱码`（L18） | 全仓文件名 | 编码回归 |
| 4 | `房间 live 自动开始使用 probeDyhub 扁平返回值`（L23） | `server.mjs` | 源码断言；防 `d.data.status` 回归 |
| 5 | `第一次开播每次强制重置直播间 ID 与抖音登录`（L28） | `first-run.ps1/setup.ps1` | 启动脚本行为 |
| 6 | `tray.ahk 使用 AHK v2 合法多行赋值`（L35） | AHK 语法回归 | 源码断言 |
| 7 | `全项目源码 .ps1 BOM、.cmd ASCII+CRLF`（L40） | 全仓脚本 | 编码回归（排除 dist/node_modules/.git） |
| 8 | `编辑器：自定义颜色立即重绘…`（L48） | `overlay/editor.js` | 前端源码断言 |
| 9 | `面板装饰：角落丝带裁剪盒已放大…`（L56） | `overlay/overlay.css` | 前端源码断言 |
| 10 | `编辑模式拖拽缩放手柄…隐藏重复托盘图标`（L62） | overlay/AHK | 前端/AHK 源码断言 |
| 11 | `编辑模式波形预览会动；闪烁星位置/对比度`（L73） | overlay/editor.js/css | 前端源码断言 |
| 12 | `安全区参考线已移除；示例数据按钮开关`（L82） | overlay/editor.js/css | 前端源码断言 |
| 13 | `唱片编辑态旋转…日语界面中文化`（L93） | overlay/dock/manifest | 品牌/文案回归 |
| 14 | `品牌词条：运行中可见文案不再出现旧名`（L108） | server/recap/bg/hotkeys/dock | 品牌回归 |
| 15 | `性能观感：去掉 blur/重绘动画…`（L120） | overlay CSS/JS | 性能回归（源码断言） |
| 16 | `静态资源缓存：HTML/JS/CSS ETag 304，字体/图片 immutable`（L134） | `server.mjs` | 缓存回归（源码断言） |
| 17 | `一键配置 OBS 检查 BrowserHWAccel`（L141） | `configure-obs.ps1` | 启动脚本回归 |
| 18 | `Bugfix：隐藏失效、自动贴合移动、空上一场、忽略不持久`（L149） | dock CSS、obs.mjs、obs-ws.mjs、eventLog.mjs | 源码断言；未执行真实 OBS/文件行为 |

## 6. `e2e.mjs` 手工端到端矩阵（不计入 54）

运行前提：服务已启动（默认 `127.0.0.1:8787`），准备真实 Edge/AHK/OBS；脚本读取运行中的 `settings.json`；若当前已开始且未结束直播，除非 `--force` 否则退出码 2。

脚本内 `ok()` 检查共 13 项：

1. `GET /health` 可达且 `ok`。
2. `GET /fonts/system` 数量 >50 且含中文。
3. 关闭自动通过后弹幕进 `pending`。
4. 重复歌 `reject` 决策。
5. pending 中恰好 1 条。
6. F6 通过后入队且 `x=0`。
7. F1 开始/F1 结束，`sung` 记录 1 首。
8. 曲库新增 `artist/lyricist` 后，`current.credit` 注入。
9. `lastActionAt` 更新。
10. `/obs/sync-bounds` 贴合（隔离模式跳过）。
11. AHK 进程至少 2 个。
12. 真实 Edge 加载 Dock：无异常、图标/7 分页/自检行。
13. 真实 Edge 加载 overlay：无异常、面板比例/皮肤/大标题/队列根节点正确。

脚本会在开始/结束调用 `/action reset` 和 `/settings` 修改自动通过/重复策略，故只适合非直播或明确 `--force` 的测试窗口；本次只读审计未运行。

## 7. 需求/验收覆盖矩阵

| FR/AC | 自动测试覆盖 | 手工 E2E/其他 | 结论 |
| --- | --- | --- | --- |
| FR-01 / AC-01 | encoding 静态缓存/OBS 文案；无 OBS 行为单测 | e2e OBS 贴合、Edge overlay | 部分覆盖；OBS WebSocket 协议/裁切需集成测试 |
| FR-02 / AC-02 | reducer #1/#14/#15 | e2e 进度 | 核心覆盖；N 语义与头部注释矛盾 |
| FR-03 / AC-03 | danmaku 1–10；autostart #3 | e2e 审核/重复歌 | 单元覆盖较完整；HTTP/SSE 集成缺失 |
| FR-04 / AC-11 | encoding #18；无 `/action` HTTP 单测 | e2e Dock/队列/恢复 UI | 路由行为主要靠手工 E2E |
| FR-05 / AC-09 | encoding #6/#10 | e2e AHK 进程 | 热键映射/AHK 行为未真实按键测试 |
| FR-06/07/10/16 | encoding #8–13/#15 | e2e Edge 渲染 | 前端源码断言为主，无视觉快照 |
| FR-08 / AC-06 | reducer #2/#15 | e2e F1 流程 | 计时核心覆盖；边界 `endedAt`/`break` 部分 |
| FR-09 / AC-04 | blindbox 1–3；reducer #4–6/#12 | — | 单元覆盖；随机分布不测试 |
| FR-11 / AC-06 | reducer #2/#11/#15 | — | `resumeTo=idle`/break 中操作未覆盖 |
| FR-12 / AC-09 | reducer #3/#4/#6/#9/#10 | — | 撤销多级/撤销设置未覆盖 |
| FR-13 / AC-10 | blindbox #3；无 library HTTP 单测 | e2e credit 注入 | 导入/日志/备份路径未覆盖 |
| FR-14 / AC-11 | autostart #3–5；reducer #8 | e2e reset | eventLog 文件生命周期/恢复 ID 差异未覆盖 |
| FR-15 / AC-12 | reducer #7 | e2e 队列 | 覆盖较好 |
| FR-17 / AC-14 | 无专门测试 | — | 需静态扫描/人工复核 |

## 8. 未覆盖区域与建议的 Rust 差分/集成测试

### 8.1 当前测试未覆盖的模块/路径

- `eventLog.mjs`：`init` 2h 续接/归档、同秒 ID 冲突、空/坏行、`reset(keepLast)`、`restore` 文件与 ID、`.last-dismissed`、`summarize/foldTotalMs`。
- `server.mjs`：所有 HTTP 路由、状态码、CORS/OPTIONS、请求体上限、静态路径遍历、ETag/304、备份、帧上传、窗口接口、`/fix/reconnect`、`/obs/sync-bounds`、`/recap`。
- `sse.mjs`：响应头、`retry`、初始 state、`state/action` 帧、心跳、断线清理、`Last-Event-ID` 不存在。
- `obs.mjs`：obs-websocket 握手/请求/错误、裁切数学、偏移保留、`lastApplied`、画布超界、端口硬编码。
- `autoStart` 服务端定时器：10 秒周期、`probeDyhub` 扁平数据、结束→重置→`startStream` 真实日志。
- DyHub 探针/重连/Webhook 自愈：缓存、时间阈值、失败降级、响应字段。
- 曲库导入网络、导入日志缺失、`/settings` 与 `/action updateSettings` 合并差异。
- 前端 overlay/dock 的真实交互与 SSE 重连（除手工 E2E 外无自动化）。

### 8.2 Rust 阶段建议的最小差分套件

1. **事件回放 golden tests**：读取原项目 `sessions/` 样例和构造日志，对比完整状态、计时、`lastSeq/undone`。
2. **动作矩阵 property tests**：四状态 × 全部动作，断言事件/错误码；覆盖 `F6` 结束场次、`endSession`、`settings_update` 撤销。
3. **JSONL/归档文件测试**：临时目录运行 `init/append/reset/restore/dismiss`，覆盖 2h、坏行、同秒、空场、上一场摘要。
4. **HTTP 黑盒兼容测试**：启动原 Node 服务与 Rust 服务，重放同一请求序列，对比状态码/JSON 键/SSE 帧；至少覆盖所有路由表。
5. **SSE 契约测试**：连接即 `retry`+`state`、动作先 `action` 后 `state`、15s ping、多客户端、断线清理。
6. **时间/随机注入测试**：固定时钟、可控随机源，验证计时边界、盲盒 `roll` 与 ID 格式（允许随机差异但契约一致）。
7. **迁移验收**：用旧 `settings.json`、`library.json`、sessions、archive、`.last-dismissed` 跑迁移，确认字段/编码/备份/恢复无损。
