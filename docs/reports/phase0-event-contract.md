# Phase 0 事件契约与回放基线

| 项目 | 值 |
| --- | --- |
| 审计基线 | `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108` |
| 核心源码 | `使用/server/lib/eventLog.mjs`、`使用/server/lib/reducer.mjs`、`使用/server/server.mjs` |
| 参考文档 | `开发/02-架构/事件契约.md` |
| 重要口径 | 下表列出**实际写入/消费的字段**；与文档不一致处在 §5 单列 |

## 1. 事件信封与持久化

每行一个 UTF-8 JSON 对象（无 BOM，LF 换行）：

```json
{"seq":1,"t":1798540230400,"type":"session_new","p":{"sessionId":"2026-12-29_183030","startedAt":1798540230400}}
```

| 字段 | 类型 | 实际规则 | 源码 |
| --- | --- | --- | --- |
| `seq` | number | 场内从 1 递增；`append/appendAll` 使用 `current.events.length + 1`；`undo` 也占号 | `eventLog.mjs:74-95` |
| `t` | number | 毫秒时间戳；`append(type,p,t)` 可显式传入；`appendAll` 每条事件各自取 `Date.now()` | `74-95` |
| `type` | string | 事件类型 | 同上 |
| `p` | object | 事件载荷，默认 `{}` | 同上 |

写入路径：

- 当前场：`使用/server/data/sessions/<sessionId>.jsonl`
- 归档：`使用/server/data/sessions/archive/<sessionId>.jsonl`
- 初始化/重置的首条事件：`session_new {sessionId, startedAt}`（`eventLog.mjs:58-61,139-143`）
- 串行化：模块内 Promise 链 `chain` 将 `append/appendAll/reset/restore` 串行化（`17-21,74-95,129-168`）；仅保证单进程顺序，不提供跨进程锁或 fsync。
- 读取：`readAll` 按行 `JSON.parse`，坏行返回 `null` 后过滤（`70-72`）；无 schema 版本字段。
- 日志只追加；`restore` 会复制旧场日志到新场文件后追加 `session_restore`（`149-166`）。

## 2. 事件类型与载荷

### 2.1 实际可写入事件

| `type` | 实际 `p` 字段（生产代码） | 生产者 | `UNDOABLE` | 备注 |
| --- | --- | --- | --- | --- |
| `session_new` | `{sessionId, startedAt}` | `eventLog.init/reset` | 否 | 每场首条；`startedAt` 是创建时刻，不是开播时刻 |
| `overlay_hidden` | `{hidden:boolean}` | `applyAction('toggleHidden')` | 否 | 原契约表未列，但代码真实写入 |
| `session_start` | `{}`（reducer 也支持 `p.at`） | `startStream`、首次 `F1`、autoStart | 否 | `t` 即开始时间 |
| `session_end` | `{}`（reducer 也支持 `p.at`） | `endStream/endSession`、autoStart 前不直接写 | 否 | 实际仅冻结 `endedAt`，不置 `locked` |
| `request_in` | `{requestId,nick,badge,kind,value,source,ts,full,dup?}` | 弹幕路由 pending | 是 | `badge` 可为 `null`；`dup` 仅重复歌 `notify` 时存在 |
| `request_auto` | `{requestId,nick,badge,kind,value,source,ts}` | 弹幕路由 auto | 是 | 等价于入待确认再自动通过；队列项 ID 为 `q_<seq>` |
| `request_approve` | `{requestId}` | `F6/approve` | 是 | 队列项 ID 为 `q_<seq>` |
| `request_reject` | `{requestId}` | `F7/reject` | 是 | 从 pending 删除 |
| `queue_add` | `{kind,value}` | `addSong/addBlindbox` | 是 | 实际生产省略 `itemId/nick/source`；reducer 生成 `q_<seq>`、`source='manual'` |
| `queue_rename` | `{itemId,title}` | `renameItem` | 是 | `title` 已 trim 且截 60 字 |
| `queue_remove` | `{itemId}` | `removeItem` | 是 | 即使不存在也返回成功并写事件 |
| `queue_move` | `{itemId,toIndex}` | `moveItem` | 是 | `toIndex` 已 `Number(...)||0` |
| `song_start` | `{itemId}` | `F1`（idle） | 是 | `x+1`；若未开播/已结束，前一条事件为 `session_start` |
| `song_finish` | `{itemId}` | `F1`（singing） | 是 | 写入 `sung` 并前进 |
| `song_skip` | `{itemId}` | `F5`（idle） | 是 | 盲盒放回候选；`N-1` |
| `song_resing` | `{itemId}` | `F5`（singing） | 是 | 归档当前片段；放回候选；`x` 不变 |
| `blindbox_draw` | `{itemId,tag,songId,title,roll}` | `F3` + draw 回调 | 是 | `roll` 是字符串数组，最后一项为真结果 |
| `break_start` | `{}` | `F2`（非 break） | 否 | 记录 `resumeTo` |
| `break_end` | `{}` | `F2`（break） | 否 | 恢复 `resumeTo` |
| `undo` | `{targetSeq:number}` | `F4` | 否 | 自身占号；`fold` 跳过目标事件 |
| `session_restore` | `{fromSessionId}` | `eventLog.restore` | 否 | reducer 中无操作；用于日志标记 |
| `settings_update` | `{patch:object}` | `applyAction('updateSettings')` | **是** | 原契约标“不可撤销”，代码实际列入 `UNDOABLE` |

### 2.2 reducer 接受但生产代码未直接写入的字段/事件

- `session_new` 的 `p.sessionId` 可省略（`reducer.mjs:66-69`）；正常日志始终带。
- `session_start/session_end` 支持 `p.at` 覆盖事件 `t`（`73-80`）；服务端动作只写 `{}`。
- `queue_add` 支持显式 `p.itemId`、`p.nick`（`97-101`）；HTTP 动作不传。
- `request_in` 支持 `p.dup`（`81-84`）；`request_auto` 不接受 `full/dup`。
- `session_restore`、`settings_update` 之外，未知 `type` 会被 reducer 忽略（`176-178`），但 `lastSeq` 仍推进。

## 3. 事件 → 状态折叠规则

`fold(events, settings, library)`（`reducer.mjs:181-197`）：

1. 预处理所有 `undo`，收集 `targetSeq` 到 Set。
2. 初始化 `initialState(settings)`。
3. 顺序遍历事件；跳过无数字 `seq` 的事件；`lastSeq` 取最大数字 `seq`。
4. 目标被撤销：若原事件是 `request_auto`，以 `request_in` 重放；其它事件跳过。
5. 非目标事件交给 `apply`；未知事件忽略。
6. `s.undone = [...undoneSet]`。

关键事件效果见 `phase0-state-machine.md` §2；这里只强调：

- `request_auto`/`request_approve` 的队列 `itemId` 依赖事件 `seq`（`q_<seq>`），因此日志重排、补号或重新编号会改变队列 ID。
- `blindbox_draw` 把随机结果完全固化在事件中，回放不再调用随机数。
- `settings_update` 只影响 `fold` 的 `state.settings`，不改变服务端内存/磁盘 `settings` 对象。
- `session_restore` 不改变状态字段；恢复效果来自被复制的历史事件。

## 4. 生产事件序列示例

### 4.1 首次开唱

```json
{"seq":1,"t":1000,"type":"session_new","p":{"sessionId":"2026-12-29_120000","startedAt":1000}}
{"seq":2,"t":2000,"type":"queue_add","p":{"kind":"song","value":"晴天"}}
{"seq":3,"t":3000,"type":"session_start","p":{}}
{"seq":4,"t":3000,"type":"song_start","p":{"itemId":"q_2"}}
```

说明：`F1` 的 `session_start` 与 `song_start` 在同一个 `appendAll` 调用中写入，每条各取 `Date.now()`；测试常构造相同 `t`，生产可能差 1ms。

### 4.2 自动通过与撤销

```json
{"seq":2,"t":10,"type":"request_auto","p":{"requestId":"r...","nick":"A","badge":{"name":"","level":9},"kind":"song","value":"A1","source":"dyhub","ts":10}}
{"seq":3,"t":20,"type":"undo","p":{"targetSeq":2}}
```

回放时 seq 2 的 `request_auto` 被改写为 `request_in`，因此队列为空、待确认中有 1 条；`N` 不增加。

### 4.3 盲盒抽中

```json
{"seq":2,"t":10,"type":"queue_add","p":{"kind":"blindbox","value":"流行"}}
{"seq":3,"t":20,"type":"blindbox_draw","p":{"itemId":"q_2","tag":"流行","songId":"s_...","title":"晴天","roll":["听海","晴天"]}}
```

## 5. 与文档契约的差异与风险

| 项 | 文档说法 | 实际代码 | 影响/建议 |
| --- | --- | --- | --- |
| `session_end` 锁定 | 结束后不接受新排队，`locked=true` | 重复 `case`，第一个分支 `break`，`locked` 永不置真 | 需明确采用实际行为还是修复意图；修复还需处理 `session_new` 解锁 |
| `settings_update` 可撤销性 | 事件契约标不可撤销 | `UNDOABLE` 包含它 | F4 可能生成指向 `settings_update` 的 `undo`，但磁盘 settings 不回滚 |
| `overlay_hidden` | 事件契约表未列 | `toggleHidden` 写入 `overlay_hidden` | Rust 事件枚举不能漏掉该类型，否则回放丢隐藏状态 |
| `blindbox_draw.roll` | 文档载荷只写 `{itemId,tag,songId,title}` | 实际还写 `roll` | 回放/兼容解析需允许并保留 `roll` |
| `queue_add` 载荷 | 文档写 `{itemId,kind,value,nick?,source}` | HTTP 动作只写 `{kind,value}` | 下游不能假设 `itemId` 一定存在于原始 JSONL |
| SSE 事件流 | 架构文档称广播 `{type:'event',event}` | 实际广播 `event: state` 与 `event: action`，不广播原始事件 | 兼容旧前端必须以实际 SSE 帧为准 |
| `summarize.sung` | 期望与已唱一致 | 直接统计原始 `song_start` 数，不跳过 undo | `/state.last` 的 `sung` 可能与 `state.sung.length` 不同 |
| `summarize.totalMs` | 期望与 reducer 一致 | `foldTotalMs` 只处理 start/finish/resing/break，不处理 `song_skip/queue_remove`，但跳过 undo 目标 | 结束/归档上一场摘要可能和当前状态不同；应列差分用例 |
| 场次 ID | 示例含随机后缀 | 实际仅 `YYYY-MM-DD_HHmmss`，秒级精度 | 同秒重置/恢复可能撞名，归档重命名可能失败，见数据格式报告 |
| `session_restore` 后 ID | 未明确 | `log.current.sessionId` 为新 ID；`fold.state.sessionId` 仍为旧 ID | `/health`/`/recap` 与 `/state` 的 sessionId 不一致 |
| 未知事件 | “向前兼容忽略” | 忽略状态变化但推进 `lastSeq` | Rust 解析器应保留未知事件或至少不崩溃；回放时注意 `lastSeq` |

## 6. SSE 实际协议（事件消费方兼容）

`createSseHub()`（`使用/server/lib/sse.mjs:7-30`）与 `/events`（`server.mjs:306`）：

- 响应头：`content-type: text/event-stream; charset=utf-8`、`cache-control: no-cache, no-transform`、`connection: keep-alive`、`access-control-allow-origin: *`、`x-accel-buffering: no`。
- 建连即写 `retry: 2000\n\n`，随后发送一帧 `event: state`，`data` 为 `view()` 的 JSON。
- 状态变化时：`event: state`（完整 view）；动作成功时先 `event: action`（`{name,at}`）再 `event: state`（`server.mjs:115-117`）。
- 每 15 秒广播 `: ping\n\n`；不发送 `id:` 字段；不支持 `Last-Event-ID` 重放。
- 客户端断开由 `close` 事件清理；无认证，依赖仅监听 `127.0.0.1`。

## 7. 回放/兼容性检查清单

1. 读取旧 JSONL 时容忍空行、CRLF、坏行跳过；保留原始未知事件类型。
2. 对 `seq` 缺口、重复 `seq`、秒级撞名文件、恢复后 `sessionId` 不一致建立明确处理策略。
3. 对所有事件类型的 `p` 缺省值使用与 JS 一致的默认（尤其 `badge:null`、`full:false`、`source:'manual'`、`roll:[]`）。
4. 差分测试必须覆盖 `undo` 的全局预扫描语义（先收集全部 undo，再顺序回放），而不是逐条边读边撤销。
5. SSE 兼容边应实现 `state/action` 两种帧与 15s 心跳；若新增 `event` 帧需版本化。
