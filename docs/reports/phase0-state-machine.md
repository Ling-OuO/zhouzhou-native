# Phase 0 状态机与动作语义审计

| 项目 | 值 |
| --- | --- |
| 审计基线 | `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108` |
| 核心源码 | `使用/server/lib/reducer.mjs`、`使用/server/lib/autoStart.mjs`、`使用/server/lib/eventLog.mjs` |
| 参考契约 | `开发/02-架构/状态机.md`、`开发/02-架构/事件契约.md` |
| 结论口径 | **先记录源码实际行为，再标注与文档意图的差异** |

## 1. 状态模型

`initialState(settings)` 定义（`使用/server/lib/reducer.mjs:17-34`）：

```text
{
  sessionId, startedAt, hidden, endedAt,
  status: 'idle' | 'singing' | 'break',
  x, N, queue, pending, current, sung,
  song: { startedAt, pausedAcc, pauseStart },
  total: { acc },
  break: { startedAt, resumeTo },
  pool: { drawn },
  reveal, lastSeq, undone, locked, settings
}
```

### 1.1 核心不变量（按实际代码）

| 字段 | 实际语义 | 维护位置 |
| --- | --- | --- |
| `sessionId` | 首个 `session_new` 的 `p.sessionId`；恢复旧场时保留旧 ID | `reducer.mjs:66-69` |
| `startedAt` | 本场首次 `session_start` 的时间；`session_new` 清空 | `reducer.mjs:66-77` |
| `endedAt` | `session_end` 写入一次；`session_start` 清空；之后计时冻结 | `reducer.mjs:73-80` |
| `status` | 仅 `idle/singing/break`；空队列仍是 `idle` | `reducer.mjs:22,105-167` |
| `x` | `song_start` 次数；重唱不增加；撤销可回退 | `reducer.mjs:124-127,145-151,181-197` |
| `N` | 入队/通过时 +1；移除/跳过时 -1（下限 0）；拒绝不计数 | `reducer.mjs:49-56,97-116,138-143` |
| `current` | 始终同步为 `queue[0] ?? null` | `reducer.mjs:49-56,97-123,129-143` |
| `song` | 当前歌曲的计时快照；`song_finish/skip/remove` 重置 | `reducer.mjs:36,106-167` |
| `total.acc` | 已归档纯唱毫秒；不含当前片段；休息暂停不计 | `reducer.mjs:106-151,200-211` |
| `break` | 休息起点和恢复目标；`break_end` 清 `startedAt` | `reducer.mjs:158-167` |
| `pool.drawn` | 盲盒已抽 `songId`；跳过/重唱放回 | `reducer.mjs:59-61,138-156` |
| `reveal` | `{title,tag,at,roll}`；最新一次抽奖结果 | `reducer.mjs:153-157` |
| `undone` | 日志中所有 `undo.targetSeq` 的数组（Set 去重后展开） | `reducer.mjs:181-196` |
| `lastSeq` | 所有合法数字 `seq` 的最大值 | `reducer.mjs:186-187` |
| `locked` | 实际永远为 `false`（见 §6.1） | `reducer.mjs:32,76,78-80,168-170` |

注意：文件头注释 `N = 本场累计通过/手动加入的排队条目总数（只增）`（`reducer.mjs:7`）与代码 `N = Math.max(0, N - 1)`（`reducer.mjs:110,142`）不一致；测试明确断言移除/跳过会让 `N` 减 1。

## 2. 事件应用状态机

`fold(events, settings, library)` 先扫描所有 `undo` 的 `targetSeq`，再顺序应用事件（`reducer.mjs:181-197`）。被撤销事件跳过；被撤销的 `request_auto` 会以 `request_in` 重新应用。未知事件直接忽略。

| 事件 | 前置/条件 | 状态变化 | 源码 |
| --- | --- | --- | --- |
| `session_new` | 无 | 设置 `sessionId`；清空 `startedAt/endedAt`；**不清 `locked`** | `66-69` |
| `overlay_hidden` | 无 | `hidden = !!p.hidden` | `70-72` |
| `session_start` | 无 | 首次设置 `startedAt=p.at??t`；清 `endedAt`；`locked=false` | `73-77` |
| `session_end` | 若 `startedAt && !endedAt` | 设置 `endedAt=p.at??t`；随后 `break`；第二个 `case` 不可达 | `78-80,168-170` |
| `request_in` | 无 | 追加到 `pending`，含 `requestId/nick/badge/kind/value/source/ts/full/at`，可选 `dup` | `81-84` |
| `request_auto` | 无 | 临时加入 `pending` 后立即 `approve`；队列项 ID 为 `q_<event.seq>` | `85-90` |
| `request_approve` | 对应 `requestId` 存在 | 从 `pending` 移除并加入队列；`N+1`；队列项 ID `q_<event.seq>` | `49-56,91-93` |
| `request_reject` | 无 | 从 `pending` 过滤掉对应请求 | `94-96` |
| `queue_add` | 无 | 追加队列项；`itemId=p.itemId||q_<seq>`；`N+1`；`source='manual'` | `97-101` |
| `queue_rename` | 队列中存在 | `title=slice(60)`；歌曲同时改 `value`；盲盒 `value`（标签）不变 | `102-105` |
| `queue_remove` | 条目可不存在 | 删除并 `N=max(0,N-1)`；若删的是当前项则归档已唱片段、回 `idle`、重置 `song`、重算 `current` | `106-117` |
| `queue_move` | 条目可不存在 | 移到 `toIndex`，自动夹到 `[0,queue.length]`；重算 `current` | `118-123` |
| `song_start` | 必须有 `current` | `status='singing'`；`x+1`；重置本首计时起点 | `124-128` |
| `song_finish` | 必须有 `current` | 写入 `sung`、累加 `total.acc`、出队、回 `idle`、重置 `song` | `129-137` |
| `song_skip` | 必须有 `current` | 放回盲盒候选；出队；`N-1`；回 `idle` | `138-144` |
| `song_resing` | 必须有 `current` | 若正在唱，先归档当前片段；放回盲盒候选；计时重走；`status='singing'`；`x` 不变 | `145-152` |
| `blindbox_draw` | 可有/无 `current` | 写当前 `title/songId`；`drawn` 去重追加；写 `reveal` | `153-157` |
| `break_start` | 无 | 记录 `startedAt` 与 `resumeTo`（当前是否 `singing`）；暂停本首；`status='break'` | `158-162` |
| `break_end` | 无 | 累加暂停时长；恢复 `resumeTo`；清 `break.startedAt` | `163-167` |
| `session_restore` | 无 | 状态机无操作（仅作为日志标记） | `171-172` |
| `settings_update` | 无 | 浅合并 `s.settings` | `173-175` |
| `undo` | 无 | 由 `fold` 预处理；自身不进入 `apply` 逻辑 | `181-196` |

### 2.1 `fold` 撤销语义

1. 收集所有 `e.type==='undo'` 且 `targetSeq` 为数字的 seq 到 `Set`（`181-183`）。
2. 顺序扫描事件：仍更新 `lastSeq`，但被撤销的 seq 不应用（`186-193`）。
3. 例外：被撤销的 `request_auto` 以 `request_in` 重放，使请求回到待确认（`188-191`）。
4. 撤销事件本身仍占 `seq`；被撤销事件不物理删除。
5. `library` 参数未使用；盲盒随机由 `applyAction` 的 `opts.draw` 注入。

## 3. 动作 × 状态矩阵（`applyAction` 实际行为）

符号：`→` 返回事件；`ERR` 返回 `{ok:false,error}`；`*` 表示无额外校验。

| 动作名 | `idle` 有当前项 | `idle` 空队列 | `singing` | `break` | 源码 |
| --- | --- | --- | --- | --- | --- |
| `renameItem` | `queue_rename`（空标题 `empty`，找不到 `not-found`） | 同左（找不到） | 同左 | 同左 | `220-224` |
| `toggleHidden` | `overlay_hidden{hidden:!s.hidden}` | 同左 | 同左 | 同左 | `225-226` |
| `startStream` | `session_start` | `session_start` | `session_start` | `session_start` | `227-229` |
| `endStream` | 无 `startedAt` 或已 `endedAt` → `not-live`；否则 `session_end` | 同左 | 同左 | 同左 | `230-232` |
| `F1` | 若未开播/已结束则先 `session_start`，再 `song_start` | `queue-empty` | `song_finish` | `break` | `233-237` |
| `F2` | `break_start` | `break_start` | `break_start` | `break_end` | `238-239` |
| `F3` | 非盲盒 `not-blindbox`；已抽 `already-drawn`；否则 `blindbox_draw` | `not-blindbox`（先判空） | `not-idle` | `not-idle` | `240-247` |
| `F4` | 找最后可撤销事件 → `undo`；否则 `nothing-to-undo` | 同左 | 同左 | `break` | `248-261` |
| `F5` | `song_skip` | `queue-empty` | `song_resing` | `break` | `262-265` |
| `F6` / `approve` | 有 pending → `request_approve`；否则 `no-pending` | 同左 | 同左 | 同左 | `266-271` |
| `F7` / `reject` | 有 pending → `request_reject`；否则 `no-pending` | 同左 | 同左 | 同左 | `272-277` |
| `addSong` / `addBlindbox` | 值 trim 后为空 `empty`；否则 `queue_add`（值截 40 字） | 同左 | 同左 | 同左 | `278-283` |
| `removeItem` | 总是 `queue_remove`（不存在也成功） | 同左 | 同左 | 同左 | `284-285` |
| `moveItem` | 总是 `queue_move`（不存在也成功） | 同左 | 同左 | 同左 | `286-287` |
| `endSession` | **总是** `session_end`（不校验 `startedAt/endedAt`） | 同左 | 同左 | 同左 | `288-289` |
| `updateSettings` | `settings_update{patch}` | 同左 | 同左 | 同左 | `290-291` |
| 其它 | `unknown-action`（附 `name`） | 同左 | 同左 | 同左 | `292-293` |

### 3.1 `F3` 盲盒细节

- 仅 `status==='idle'` 可抽；`current.kind` 必须是 `blindbox`；`current.songId` 已存在则拒绝（`reducer.mjs:240-245`）。
- `opts.draw(tag, drawn, library)` 返回 `{ok:true,song,roll}` 才生成 `blindbox_draw`；否则把 `reason` 作为错误码（默认 `no-match`）。
- 抽中后 `current.title=song.title`、`current.songId=song.id`、`pool.drawn` 追加、`reveal` 写入 `{title,tag,at:t,roll}`（`153-157,246`）。

### 3.2 `F4` 连续撤销算法

（`reducer.mjs:250-260`）

1. 从日志末尾统计连续的 `undo` 数量 `trailingUndos`。
2. 若 `trailingUndos >= settings.undoLevels ?? 1`，直接 `nothing-to-undo`。
3. 从 `events.length - 1 - trailingUndos` 向前找第一条 `UNDOABLE` 且不在 `s.undone` 的事件。
4. 遇到历史 `undo` 就停止，不能跨过上一轮撤销继续回溯。
5. `UNDOABLE` 集合（`reducer.mjs:10-15`）：`request_in/request_auto/request_approve/request_reject/queue_add/queue_remove/queue_move/queue_rename/song_start/song_finish/song_skip/song_resing/blindbox_draw/settings_update`。

注意：`settings_update` 在代码中可撤销，但原事件契约表将其标为不可撤销；且服务端 settings 已落盘，事件级撤销不会恢复磁盘配置（见 §6.2）。

## 4. 计时推导

`deriveTimers(s, now)`（`reducer.mjs:200-212`）：

```text
若 endedAt 且 now > endedAt: now = endedAt
songMs    = (status==='singing' || (status==='break' && break.resumeTo==='singing'))
            ? max(0, (song.pauseStart ?? now) - song.startedAt - song.pausedAcc)
            : 0
totalMs   = total.acc + songMs
wallMs    = startedAt ? max(0, now - startedAt) : 0
breakMs   = break.startedAt ? max(0, now - break.startedAt) : 0
isEmpty   = status==='idle' && queue.length===0
```

补充：

- `songMsAt` 在 `song.startedAt==null` 时返回 0（`42-47`）。
- 休息时 `break_start` 记录 `song.pauseStart`；`break_end` 把休息区间加到 `song.pausedAcc`，因此休息不计入本首/纯唱累计。
- `wallMs` 从 `session_start` 起算，包含休息，结束冻结。
- `status='break'` 且 `resumeTo='singing'` 时，本首/纯唱冻结在进入休息时；若 `resumeTo='idle'` 则均为 0。
- `fmt.mmss` 向下取整秒；`fmt.clock` 小时为 0 时输出 `mm:ss`，否则 `HH:mm:ss`；`fmt.hms` 固定 `HH时MM分SS秒`（`297-301`）。

## 5. 流程子状态

### 5.1 盲盒

```text
queue_add(blindbox) -> idle(当前条目 kind=blindbox, songId=null)
  -> F3 -> draw 成功 -> blindbox_draw -> current.title/songId 更新 + reveal
  -> F1 -> song_start -> singing
  -> F5(唱歌中) -> song_resing：归档片段、放回 drawn、计时重走
  -> 待唱 F5 -> song_skip：放回 drawn、出队、N-1
```

### 5.2 休息

- `F2` 从任意状态可进入 `break_start`；若进入前是 `singing`，`resumeTo='singing'`，否则 `'idle'`。
- 再次 `F2` 触发 `break_end`：`pausedAcc += t - pauseStart`，恢复 `resumeTo`，清 `break.startedAt`。
- 休息中 `F1/F4/F5` 返回 `break`；`F6/F7` 仍可审核；`F3` 返回 `not-idle`；`removeItem/moveItem` 仍可执行。

### 5.3 结束与“继续开播”

- reducer 层：`session_end` 只设置 `endedAt`（`78-80`），不改变 `status`；`session_start` 清 `endedAt` 并保持原 `startedAt`，因此直接对 reducer 重放可“继续同一场”。
- 服务端实际 `handleAction` 在 `state().endedAt` 为真且动作名为 `startStream/F1/addSong/addBlindbox/approve` 时，会先 `log.reset({keepLast:true})` 开新场（`server.mjs:106-110`）。因此通过 HTTP 调用 `startStream` 后不会保留旧 `startedAt`；旧场进入归档/可恢复。
- 该白名单**遗漏 `F6`**：结束后调用 `F6` 不会先重置，会直接在已结束场次上生成 `request_approve`。

### 5.4 自动开始判定

`shouldAutoStart(s, d, settings)`（`autoStart.mjs:9-17`）依次要求：

1. `settings.autoStartOnLive !== false`；
2. `d.status === 'live'`；
3. 当前未处于直播中（`!(s.startedAt && !s.endedAt)`）；
4. 若 `s.endedAt` 存在，`Number(d.startedAt) > Number(s.endedAt)`；
5. 若 `settings.autoStartBlockedAt` 为真，`Number(d.startedAt) > Number(settings.autoStartBlockedAt)`。

服务端每 10 秒执行一次（`server.mjs:92-93`）：若已结束则先 `log.reset({keepLast:true})`，再追加 `startStream` 事件。

## 6. 源码与文档/意图差异（必须纳入差分决策）

### 6.1 `session_end` 锁定分支不可达

- 源码 `case 'session_end'` 在 `78-80` 行只设置 `endedAt` 后 `break`；`168-170` 行还有第二个同名 `case` 设置 `s.locked=true`，永远不会执行。
- 因此实际 reducer 在 `session_end` 后 `locked` 仍为 `false`，点歌弹幕不会被锁定拦截。
- 测试 `autostart.test.mjs:21-31` 只断言 `session_start` 后 `locked=false`，没有断言 `session_end` 后 `locked=true`，故 54/54 通过不覆盖该意图。
- `session_new` 也不清 `locked`（`66-69`）；若 Rust 修正为“结束后锁定”，必须同时决定新场/重置/继续开播如何解锁，否则 `locked` 会跨场残留。

### 6.2 `settings_update` 的两条路径

- `/action updateSettings`：生成 `settings_update` 事件，`applyAction` 浅合并 patch（`reducer.mjs:290-291`）；服务端随后对 `settings` 做根层浅合并并写 `settings.json`（`server.mjs:116`）。
- `/settings`：直接合并（`style/statusTexts` 深合并）并写盘，不写任何事件（`server.mjs:190-199`）。
- `settings_update` 虽在 `UNDOABLE` 中，撤销只让 `fold` 跳过该事件；服务端传入 `fold` 的初始 settings 已是磁盘上的新值，且磁盘不会被回滚，所以实际无法通过 F4 恢复设置。

### 6.3 其他动作/事件差异

- 原事件契约将 `session_end` 描述为“锁定本场”，实际只冻结计时且不改变 `status`。
- 原事件契约的 `State` 类型列出 `total.pauseStart`，实际 `total` 只有 `acc`。
- 原状态机文档将 `F3` 在唱歌/休息描述为“无操作”，实际 `applyAction` 返回 `not-idle`。
- `queue_remove` 不校验条目存在；`moveItem/removeItem` 对不存在条目仍成功。`removeItem` 在 `break` 中删除当前项会把 `status` 设为 `idle`、重置 `song`，但**不清 `break.startedAt`**，因此 `breakMs` 仍可能继续增长，直到下一次 `break_start/end` 覆盖。
- `song_skip` 在 `idle` 当前项为空时返回 `queue-empty`；盲盒放回只在存在 `songId` 时发生。
- `startStream` 的两个分支返回相同事件（`227-229`），`if (s.endedAt)` 仅作注释性分支，无行为差异。
- `endSession` 不校验是否已开始/结束，而 `endStream` 校验 `not-live`；两者在服务端都会设置 `autoStartBlockedAt`。

## 7. 错误码全表

| 错误码 | 来源 | 含义 |
| --- | --- | --- |
| `empty` | `renameItem`、`addSong/addBlindbox` | 标题或歌名为空 |
| `not-found` | `renameItem` | 找不到队列条目 |
| `not-live` | `endStream` | 尚未开始或已结束 |
| `break` | `F1/F4/F5` | 休息中不可执行 |
| `queue-empty` | `F1/F5` | 没有当前歌 |
| `not-idle` | `F3` | 非待唱态不能抽盲盒 |
| `not-blindbox` | `F3` | 当前条目不是盲盒 |
| `already-drawn` | `F3` | 当前盲盒已抽过 |
| `no-match` | `F3` draw | 标签无匹配歌曲 |
| `exhausted` | `F3` draw | 该标签候选已抽完 |
| `nothing-to-undo` | `F4` | 无可撤销事件或达到撤销级数 |
| `no-pending` | `F6/F7` | 没有待确认请求 |
| `unknown-action` | `applyAction` 默认 | 动作名未识别 |
| `nothing-to-restore` | `handleAction` restore | 没有可恢复上一场 |

服务端 HTTP 动作失败统一映射为 `409`；其余请求体/运行异常通常为 `500`（详见 API 矩阵）。

## 8. 建议的 Rust 差分测试用例

1. 对 `session_end` 后的 `locked`、`session_start` 后解锁、`session_new` 的锁定字段做显式契约测试，并先决策采用“实际行为”还是“文档意图”。
2. 对 `F1/F2/F3/F4/F5/F6/F7` 在四态矩阵逐一比对事件与错误码。
3. 对 `undoLevels=1/2/3`、连续 undo、撤销 `request_auto`、撤销 `settings_update` 做日志回放比对。
4. 对休息中删除当前项、结束后 `F6/approve/endSession`、新场自动开始做边界测试。
5. 对计时用固定 `t` 与 `now` 断言 `songMs/totalMs/wallMs/breakMs/isEmpty`，包括 `endedAt` 冻结和 `resumeTo='singing'` 的休息冻结。
