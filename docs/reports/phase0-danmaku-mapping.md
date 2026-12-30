# Phase 0 · 弹幕输入映射与兼容审计

| 项 | 内容 |
| --- | --- |
| 原项目基线 | `1225Sakura/zhouzhou-radio-pig` @ `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108` |
| 审计范围 | `使用/server/lib/danmaku.mjs`、`adapters/dyhubWebhook.mjs`、`adapters/userscriptIngress.mjs`、`server.mjs` 的弹幕入口与健康探针、`使用/dock/dock.js`、`开发/02-架构/弹幕输入契约.md`、`开发/03-调研/实机验证/VER-01-DyHub-fansClub字段.md`、`开发/userscript/douyin-chat-relay.user.js`、`使用/tools/e2e-danmaku.mjs` |
| 对应新契约 | `docs/contracts/danmaku-event-v1.md`、`docs/contracts/collector-interface-v1.md`、`schemas/danmaku-event-v1.json` |
| 结论口径 | 以固定提交的实际源码行为为准；旧文档与源码不一致处单独列为缺口 |

## 1. 旧输入链路

```text
POST /ingest/danmaku
  -> JSON.parse(rawBody)
  -> source = body.source === "userscript" ? "userscript" : "dyhub"
  -> lastDanmakuAt[source] = Date.now()
  -> source === "dyhub" ? verifySignature(rawBody, headers, dyhubSecret) : skip
  -> source === "dyhub" ? dyhubAdapter.validate(body) : userscriptAdapter.validate(body)
  -> 返回 null 时：danmakuStats.ignored++，响应 { ok: true, ignored: true }
  -> roomId 为空时回退 settings.anchor.roomId
  -> createRouter().route(input, settings, state, now)
  -> 有业务事件则 log.appendAll(events)，danmakuStats.accepted++，SSE push
```

关键兼容事实：

- 只有 `body.source === "userscript"` 才会进入油猴适配器；缺失 `source`、拼写错误或其它值一律按 DyHub 处理。
- JSON 解析失败返回 HTTP 200 `{ ok: false, error: "invalid-json" }`，且不会更新 `lastDanmakuAt`。
- HMAC 失败返回 HTTP 200 `{ ok: false, error: "bad-signature" }`；`lastDanmakuAt.dyhub` 已在验签前更新。
- 适配器返回 `null` 视为“忽略”而非协议错误，同样返回 HTTP 200 且不产生业务事件。
- 归一化后的业务输入只有 `{ roomId, nick, badge, text, ts, source }`；`raw` 并未由两个现有适配器填充。

## 2. DyHub Webhook 字段映射

### 2.1 原始报文到统一事件

DyHub 推送的报文示例（`e2e-danmaku.mjs` 构造）：

```json
{
  "id": "fake_1798700004900",
  "roomId": "100000000001",
  "platform": "douyin",
  "type": "chat",
  "ts": 1798700004900,
  "receivedAt": 1798700004900,
  "user": {
    "id": "1",
    "nickname": "测试观众",
    "fansClub": {
      "name": "",
      "level": 9,
      "status": 1,
      "anchorId": "100000000000001"
    }
  },
  "data": {
    "content": "排队 晴天"
  }
}
```

| DyHub 原字段 | 统一事件字段 | 转换规则与边界 |
| --- | --- | --- |
| 无 | `schemaVersion` | 固定 `"1.0"`。 |
| `platform` | `platform` | v1 仅支持 `"douyin"`；DyHub 是抖音采集器，原报文缺少 `platform` 时由适配器能力声明为 `"douyin"`，不把未知平台静默改写为抖音。 |
| `roomId` | `roomId` | 非空则转字符串；缺失或空串为 `null`。旧链路随后回退 `settings.anchor.roomId`。 |
| `id` | `messageId` | 非空值转字符串；缺失为 `null`。旧归一化输入不保留该字段。 |
| `ts` | `timestamp` | 有效正整数毫秒保留；缺失、非正数、小数或非数字时回退到采集器 `receivedAt`（旧代码为 `Number(body.ts) || Date.now()`，会保留负数与小数，新契约收紧为整数）。 |
| 本地接收时钟 | `receivedAt` | 入口收到请求的本地毫秒时间；不使用报文自带的 `receivedAt` 冒充本地接收时间。 |
| `type === "chat"` | `type: "chat"` | 旧适配器只接受 `chat`，其余类型直接忽略。 |
| 当前连接快照 | `connectionState` | 事件发射时的采集器状态；正常收到 Webhook 通常为 `connected`，由 `CollectorStatus` 提供。 |
| `user` | `user` | 缺失或非对象时映射为 `{ userId: null, nickname: null, fansClub: null }`，保持旧链路“空昵称、无灯牌、进待确认”的行为；存在对象时按下列字段映射。 |
| `user.id` | `user.userId` | 非空值转字符串；缺失或空串为 `null`。旧链路不使用。 |
| `user.nickname` | `user.nickname` | 含非空白字符的字符串保留；缺失、空串或纯空白为 `null`。旧归一化输入映射为 `""` 并截断到 40 个字符。 |
| `user.fansClub` | `user.fansClub` | `null` 或缺失（`undefined`）均映射为 `null`。存在对象时保留对象语义，详见 2.2。 |
| `data.content` | `payload.content` | 先执行 `.replace(/\[[^\]]{1,12}\]/g, "")` 去表情占位，再 `.trim()`；结果为空则忽略整条事件。 |
| 其他字段 | 忽略 | 不进入业务核心；需要诊断时只可进入脱敏调试日志。 |

旧 `validate` 只对 `chat` 产出归一化对象：

```text
roomId = body.roomId ? String(body.roomId) : ""
nick   = String(body.user?.nickname ?? "").slice(0, 40)
badge  = fansClub 存在且 Number(level) 有限
           ? { name: String(fansClub.name ?? ""), level: Number(fansClub.level) }
           : null
text   = 去表情占位并 trim 后的 data.content
ts     = Number(body.ts) || Date.now()
source = "dyhub"
```

### 2.2 `fansClub` 与旧 `badge` 语义

`VER-01` 实机观察：

- `user.fansClub` 可为 `null`；
- `name` 常为空字符串；
- `level` 实测分布为 `1..19` 的整数；
- `anchorId` 在同一房间内固定；
- `status` 观察到 `1` 与 `2`，含义未确认，当前不用于过滤。

统一事件与旧 `badge` 的映射：

| DyHub `user.fansClub` | 统一 `user.fansClub` | 旧 `badge` | 自动通过资格 |
| --- | --- | --- | --- |
| 缺失或 `null` | `null` | `null` | 否，进待确认 |
| 对象，`level` 为有效整数 | `{ name: 非空串或 null, level, anchorId, status }` | `{ name: 非空串或 "", level }` | 按阈值与开关判断 |
| 对象，`level` 缺失/非有限/非整数/`<= 0` | `{ name: 非空串或 null, level: null, anchorId, status }` | `null` | 否，进待确认 |
| `name` 为空串或缺失 | `name: null` | `name: ""` | 不影响，旧逻辑只依赖 `level` |

旧代码仅判断 `Number.isFinite(Number(fc.level))`，因此 `0`、负数、小数、纯数字字符串都会形成旧 `badge`；新契约收紧为 `>= 1` 的整数，无法可靠解析时保留“存在灯牌但等级未知”，旧业务投影仍得到 `badge: null`，不改变待确认结果。

### 2.3 HMAC 验签

- 配置来源：`settings.dyhubSecret`。
- 当密钥为空字符串时跳过验签；非空时必须校验。
- 请求头：`X-DyHub-Signature: sha256=<hex>`。
- 正则：`^sha256=([0-9a-f]+)$`，带 `i` 标志，因此前缀与十六进制大小写均接受。
- 计算：`HMAC-SHA256(key = dyhubSecret UTF-8, message = 原始请求体字节)`，取小写十六进制。
- 比较：Node `timingSafeEqual`；格式不符、长度不符或摘要不等均返回 `false`。
- 原始字节必须保持到验签结束；不能对重新序列化后的 JSON 计算或校验签名。
- 密钥、原始签名和原始请求体不得进入普通日志、错误摘要或诊断包。

## 3. 油猴输入字段映射

### 3.1 入口校验

油猴适配器要求：

1. 请求体是对象；
2. `body.source === "userscript"`；
3. `String(body.text ?? "").trim()` 非空；
4. `body` 必须存在 `badge` 键且值不为 `undefined`。无灯牌必须显式发送 `"badge": null`；省略该键会被拒绝。

旧代码的 `badge` 映射为：`badge` 为真值且 `Number(badge.level)` 有限时生成 `{name, level}`，否则为 `null`。因此显式 `null` 与无效灯牌对象在旧归一化结果中都表现为 `badge: null`。

### 3.2 原始报文到统一事件

| 油猴字段 | 统一事件字段 | 转换规则 |
| --- | --- | --- |
| `source: "userscript"` | 入口上下文 | 外部提供 `collector_id = "userscript"`，不写入信封；统一事件信封本身不携带来源字段。 |
| 无 | `messageId` | `null`（DOM 无稳定平台消息 ID）。 |
| `roomId` | `roomId` | 非空字符串保留，缺失为 `null`；旧链路回退 `settings.anchor.roomId`。 |
| `ts` | `timestamp` | 有效毫秒数保留；无效或缺失回退本地 `receivedAt`。 |
| 无 | `receivedAt` | 本机入口接收时间。 |
| 无 | `user.userId` | `null`（DOM 样本没有稳定用户 ID）。 |
| `nick` | `user.nickname` | 非空字符串保留；缺失为空则 `null`。旧归一化映射为 `""` 并截断 40 字符。 |
| `badge` | `user.fansClub` | 显式 `null` -> `null`；对象且等级为有效整数 -> `{ name: 含非空白字符的字符串或 null, level, anchorId: null, status: null }`；对象但等级不可用 -> `{ name: 含非空白字符的字符串或 null, level: null, anchorId: null, status: null }`。 |
| `text` | `payload.content` | `.trim()` 后非空；油猴脚本应在 DOM 侧完成纯文本提取与表情占位清理。 |
| `source` | 不进入 payload | 只用于入口分派与旧 `source` 统计。 |

当前油猴脚本状态：

- `douyin-chat-relay.user.js` 仍是骨架，`chatList`、`message`、`badge`、`badgeLevel`、`nickname`、`content` 选择器均为 TODO，`extract()` 固定返回 `null`。
- `send(chat)` 只附带 `{ ...chat, ts, source: "userscript" }`，尚未主动附带 `roomId`；在补齐前依赖服务端 `settings.anchor.roomId` 回退。
- `VER-02` 未完成前，该入口只能通过手工请求或测试构造验证，不能视为可用采集器。

## 4. 旧业务消费与路由行为

### 4.1 实际消费字段

| 归一化字段 | 消费位置 | 行为 |
| --- | --- | --- |
| `roomId` | 路由第 1 步 | 与 `settings.anchor.roomId` 做字符串比较；仅当配置房间与输入房间都非空且不等时拒绝。 |
| `text` | `parseCommand` | 唯一指令解析输入。 |
| `nick` | 去重键、每人上限、事件 payload、展示与统计 | 空值按 `""` 处理；事件写入前截断到 40 字符。 |
| `badge.level` | 自动通过判断 | 必须是数字且 `>= autoApproveLevel`；`badge` 为空则待确认。 |
| `badge.name` | 事件 payload、待确认展示 | 不参与路由判断；空串可保留在旧事件中。 |
| `ts` | 写入 `request_*` 事件 payload | 不参与路由 3 秒去重，也不参与 `requestId` 生成。 |
| `source` | 写入事件 payload、复盘/展示来源 | 值为 `dyhub` 或 `userscript`。 |

### 4.2 指令解析

先执行 `trim()`，再把连续空白压成单个空格：

```text
^排队\s*(.+?)\s*盲盒$  且中间非空       -> { kind: "blindbox", value: clip(中间) }
^排队\s*(.+)$          且非空且不为盲盒 -> { kind: "song", value: clip(歌名) }
^排(?!队)\s*(.+)$      且非空           -> { kind: "song", value: clip(歌名) }
其他                                     -> null（ignored）
```

`clip` 为 `.trim()` 后超过 40 个字符则截断到 40；旧实现**没有**设置旧文档所述的 `truncated` 标记。

### 4.3 路由顺序与决策

严格按以下顺序，先命中先返回：

1. **房间硬约束**：`settings.anchor.roomId && input.roomId && String(input.roomId) !== String(anchor.roomId)` -> `room-not-allowed`。若配置房间为空或输入房间为空，此约束不触发。
2. **直播锁定**：`state.locked` 为真 -> `locked`。
3. **指令解析失败** -> `ignored`。
4. **3 秒去重**：键为 `nick + "\0" + kind + ":" + value`；`now - last < 3000` -> `duplicate`。命中时直接返回、不刷新该键时间；只有通过去重检查才写入 `now`。Map 超过 200 条时删除最旧键。`now` 默认取 `Date.now()`，与输入 `ts` 无关。
5. **每人同时排队上限**：`perUserQueueMax > 0` 且 `nick` 非空，统计 `queue + pending` 中同 `nick` 数量 `>= 上限` -> `per-user-cap`。
6. **重复歌策略**：仅 `kind === "song"` 且 `duplicatePolicy !== "allow"`。比较时双方转为小写并删除空白及 `·・,，.。!！?？'"“”‘’()（）\-—_~～`。`reject` -> `duplicate-song`；`notify` -> 继续路由并在事件 payload 标 `dup: true`；`allow` -> 不标记。
7. **自动通过**：`autoApproveEnabled !== false`，且 `badge` 存在，且阈值 `< 999`，且 `badge.level >= threshold`，且（若 `autoApproveFanClubOnly` 为真）`badge.level > 0` -> `auto`，产生 `request_auto`。
8. **待确认**：其余情况 -> `pending`，产生 `request_in`，payload 总是带 `full`。

去重写入发生在每人上限与重复歌检查之前，因此被 `per-user-cap` 或 `duplicate-song` 拒绝的请求仍会占用后续 3 秒窗口；这是旧实现行为，差分测试必须保留。

默认设置（`settings.default.json`）：`autoApproveLevel = 5`、`autoApproveEnabled = true`、`autoApproveFanClubOnly = false`、`queueMax = 0`、`perUserQueueMax = 0`、`duplicatePolicy = "allow"`、`anchor.roomId = ""`、`dyhubSecret = ""`。

`full` 的计算是 `queueMax > 0 && state.queue.length >= queueMax`：只数 `queue`，不数 `pending`；队列满时新请求仍进入 `pending` 并携带 `full: true`，不会直接拒绝。

### 4.4 产生的事件

```text
requestId = "r" + now.toString(36) + (进程内递增 seq).toString(36)

request_auto.p = { requestId, nick, badge, kind, value, source, ts }
request_in.p   = { requestId, nick, badge, kind, value, source, ts, full }
```

`badge` 在 payload 中已归一化为 `{name, level}` 或 `null`；`dup: true` 仅在 `duplicatePolicy = "notify"` 且命中重复歌时追加到 `request_in.p`。

### 4.5 统计与响应

- 初始化统计：`{ accepted, auto, pending, ignored, duplicate, roomBlocked, lastDecision }`。
- 适配器拒绝/非 `chat` 输入：`ignored++`，不更新 `lastDecision`。
- 路由决策 `room-not-allowed` 计入 `roomBlocked`；`duplicate` 同时 `dedupDropped++` 与 `duplicate++`。
- `auto` / `pending` 产生事件后 `accepted++`。
- 旧实现还会为 `locked`、`per-user-cap`、`duplicate-song` 动态添加同名统计键。
- `lastDecision` 仅对通过适配器校验并进入路由的输入更新。

## 5. 健康、探针与 Dock 展示

`GET /health` 中与弹幕有关的字段：

| 字段 | 来源与语义 |
| --- | --- |
| `lastEventAt` | 事件日志最后一条事件时间；包含手动操作等业务事件，不等于弹幕到达时间。 |
| `lastDanmakuAt.userscript` | 该来源最近一次合法 JSON 请求到达时间；当前在适配器校验前写入。 |
| `lastDanmakuAt.dyhub` | 该来源最近一次合法 JSON 请求到达时间；当前在 HMAC 与适配器校验前写入。 |
| `dedupDropped` | 路由决策为 `duplicate` 的累计次数。 |
| `danmaku` | 上述 `danmakuStats`。 |
| `dyhub` | `probeDyhub()` 状态快照。 |

`probeDyhub()` 行为：

- 5 秒内存缓存；请求 `DYHUB_URL + /api/rooms`，超时 1.5 秒。
- 从 `rooms[]` 查找 `roomId === settings.anchor.roomId`；找不到则 `status = "not-connected"`。
- 输出 `{ reachable, status, step, msgs, startedAt }`；不可达时 `{ reachable: false, status: "unknown", msgs: 0, step: "", startedAt: null }`。
- 后台尝试自动重连（条件含 `closed` / `error`、`step !== "listening"`、且距上次重连超过 `300000 ms`）；源码注释写“每 60 秒”，实际间隔是 5 分钟。
- 每 15 秒检查 Webhook 是否注册，缺失则后台补注册。

Dock 每 5 秒读取 `/health` 并展示：

| 条件 | 文案 |
| --- | --- |
| `dyhub.reachable === false` | 弹幕源 ✗ DyHub 未运行 |
| `reachable === true && status !== "live"` | 弹幕源 · 未连接 / 房间未开播 / 其它原始状态；`step === "error"` 时追加“连接出错” |
| `status === "live"` 且 `max(lastDanmakuAt.*)` 距现在 `> 90000 ms` | 弹幕源 ✓ 已连接 · 房间安静 |
| `status === "live"` 且其它情况 | 弹幕源 ✓ 正在接收 |

注意：当 `lastDanmakuAt` 两个值均为 `null` 时，旧表达式 `last && ...` 为假，Dock 会显示“正在接收”。此外，验签失败或被适配器忽略的请求仍会刷新 `lastDanmakuAt`，可能掩盖真实弹幕断流。新 `CollectorStatus.last_event_at` 应只在有效事件成功入队后更新。

## 6. 已知缺口与契约决策

| 项 | 现状 | 新契约/后续动作 |
| --- | --- | --- |
| 油猴选择器 | `VER-02` 未完成，脚本骨架无法提取消息 | 作为独立采集器适配任务；在完成前标记不可用，不以 mock 冒充真实采集。 |
| 油猴 `roomId` | 骨架未发送，依赖服务端 anchor 回退 | 新事件允许 `roomId: null`；旧兼容层保留 anchor 回退，同时记录来源。 |
| `requireOwnFanClub` | 设置项存在但业务代码完全未读取 | 标记为 legacy 未实现；统一事件保留 `fansClub.anchorId`，待 `VER-05` 实测后另行设计过滤规则，未经授权不得改变现有业务。 |
| `anchorId` 归属校验 | 未实现；旧自动通过只看等级 | 新契约只传递原始 `anchorId`，不偷偷增加过滤条件。 |
| 旧文档与源码漂移 | 文档称“不去重/最近 50 条/截断标记/validate 抛错”；源码为 3 秒按指令去重、Map 上限 200、无 `truncated` 字段、validate 返回 `null` | 以源码行为作为 Rust 差分测试基线；报告与契约分别记录。 |
| DyHub 非 `chat` 类型 | 旧适配器全部忽略 | 当前 DyHub 兼容入口继续忽略；统一事件类型由原生 SDK、mock 或后续明确扩展产出。 |
| DyHub 状态事件 | 旧实现只有轮询快照，不写入事件日志/SSE | 新 `DyHubCollector` 将状态变化规范化为 `room_status` / `connection_status`，但不得据此伪造 `live_ended`。 |
| 连接状态与业务直播状态 | 旧链路只用于 Dock 展示 | 新契约明确解耦：断网只影响采集器状态，直播会话由平台开播/下播事件与主播操作决定。 |
| 来源字段 | 旧归一化输入有 `source`，新事件信封没有 | `source` 由 `EventIngress.collector_id()` / `Collector::id()` 在边界外提供，保持统一事件采集器无关。 |
| 灯牌等级校验 | 旧代码接受任意有限数字 | v1 收紧为正整数；异常等级映射为 `level: null`，旧投影为 `badge: null`，不改变待确认结果。 |
| 健康时间戳 | 验签/忽略前刷新，空时间戳显示“正在接收” | `CollectorStatus.last_event_at` 仅在有效事件入队后刷新；旧 `/health` 兼容字段若保留，应补测试并考虑保持旧响应同时增加新状态。 |
| 真实数据隔离 | fixtures 均为合成数据 | mock 回放固定使用 `collector_id = "mock"` 与隔离存储；真实样本脱敏后另行入库并标注来源。 |

## 7. 原生化兼容验收清单

1. 使用 `tests/fixtures/danmaku/validate.mjs` 验证 14 个有效样例与 7 个反例；当前结果：`PASS: 14 valid fixtures accepted, 7 invalid fixtures rejected`。
2. DyHub 签名：原始字节 HMAC、大小写十六进制、错误长度、空密钥、篡改请求体。
3. DyHub 内容：多个 `[表情]`、`[超过12字符不删]`、纯表情、纯空白、中文空白与 trim。
4. 灯牌：无字段、`null`、`name: ""`、等级 `1/5/19`、等级 `0/-1/5.5/"abc"`；自动通过与待确认结果与旧实现一致。
5. 油猴：缺少 `badge` 拒绝；显式 `null` 待确认；合法灯牌自动通过；`source` 非 `userscript` 走 DyHub 分支。
6. 房间约束：匹配、不匹配、任一为空、anchor 回退。
7. 去重：`2999 ms` 丢弃、`3000 ms` 放行、重复命中不刷新窗口、不同指令/昵称不互相影响、超过 200 条淘汰最旧项。
8. 每人上限：同时统计 `queue + pending`；`0` 表示不限。
9. 重复歌：`allow` / `reject` / `notify`；标点与空白归一；仅对 `song` 生效。
10. 队列上限：只计 `queue`；满时仍生成带 `full: true` 的 `request_in`。
11. 自动通过：开关关闭、阈值 `999`、粉丝团专属开关、`badge.level` 边界。
12. 故障语义：DyHub 不可达、房间 `closed`、连接错误只改变采集状态，不触发业务 `live_ended`。
13. 背压：队列容量 1024、等待上限 50 ms、丢弃计数、限频日志与读取循环不阻塞。
14. 未知字段与未知事件类型：成功解析并被业务安全忽略，不破坏现有状态。
