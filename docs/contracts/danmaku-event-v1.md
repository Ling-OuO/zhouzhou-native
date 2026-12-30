# 统一弹幕事件契约 v1

| 项 | 内容 |
| --- | --- |
| 状态 | 初稿，待弹幕 SDK 组与原生化工组共同确认 |
| 契约版本 | `1.0` |
| 机器可读定义 | `schemas/danmaku-event-v1.json` |
| 固定样例 | `tests/fixtures/danmaku/` |
| 适用范围 | 抖音原生弹幕 SDK、DyHub 兼容适配器、模拟采集器、业务事件适配层 |

## 1. 目标与治理

本契约是采集器与业务核心之间唯一的弹幕事件边界。采集器负责产出本契约定义的 `DanmakuEvent`；业务核心只消费统一语义，不读取 DyHub、抖音 WebSocket、Protobuf 或页面 DOM 结构。

治理规则：

- 本契约由弹幕 SDK 组与原生化工组共享。未经双方协调，不得单方面修改字段语义或删除字段。
- `1.x` 只允许增量变更：新增可选字段、新增事件类型或新增 `payload` 字段。消费端必须接受任意合法的 `1.x` 版本。
- 删除字段、收紧既有字段含义、改变枚举值语义或改变必填约束必须发布新主版本。
- 生产端在 `1.0` 固定发送 `schemaVersion: "1.0"`。消费端遇到高于自身支持的主版本时应显式拒绝并记录错误，不得猜测语义。
- 未知字段、未知 `payload` 字段以及未知 `type` 必须被忽略，不得导致进程退出或业务状态损坏。生产端不得借助未知字段承载业务必需语义。
- 本契约不定义抖音房间解析、签名、WebSocket、Protobuf、心跳、ACK 和底层重连算法；这些由弹幕 SDK 组负责。

规范性词语“必须”“不得”用于约束跨组兼容性；“建议”表示非强制的最佳实践。

## 2. 事件信封

所有字段均为必填。没有值时使用 `null`，不得用空字符串、`0`、`"unknown"` 或固定时间戳占位。

```json
{
  "schemaVersion": "1.0",
  "platform": "douyin",
  "roomId": "100000000001",
  "messageId": "msg-001",
  "timestamp": 1798700004900,
  "receivedAt": 1798700004950,
  "type": "chat",
  "connectionState": "connected",
  "user": {
    "userId": "10001",
    "nickname": "小A",
    "fansClub": {
      "name": null,
      "level": 9,
      "anchorId": "100000000000001",
      "status": 1
    }
  },
  "payload": {
    "content": "排队 晴天"
  }
}
```

| 字段 | JSON 类型 | 空值语义与约束 |
| --- | --- | --- |
| `schemaVersion` | string | 必填；匹配 `^1\.[0-9]+$`。`1.0` 生产端固定为 `"1.0"`。 |
| `platform` | string | 必填、非空。`1.0` 仅定义 `"douyin"`；消费端遇到未知平台可忽略，但不得崩溃。 |
| `roomId` | string \| null | 平台房间标识。未知或与事件无关时为 `null`；非空时不得为空白占位。 |
| `messageId` | string \| null | 平台消息唯一标识。无平台消息 ID 的来源（例如油猴 DOM、本地状态事件）为 `null`。 |
| `timestamp` | integer | 必填，Unix 毫秒时间戳，`>= 1`。优先使用平台事件时间；平台未提供时使用采集器接收时间。不得填 `0` 或固定常量。 |
| `receivedAt` | integer | 必填，Unix 毫秒时间戳，`>= 1`。采集器第一次收到该事件的本地时间。 |
| `type` | string | 必填、非空。v1 已知类型见第 5 节；消费端必须忽略未知类型。 |
| `connectionState` | enum | 发射事件时采集器观测到的连接状态，见第 3 节。 |
| `user` | object \| null | 用户事件的用户快照。系统事件必须为 `null`；用户事件必须为非 `null` 对象，见第 4 节。 |
| `payload` | object | 必填。按 `type` 解释，见第 5 节。 |

顶层允许扩展字段。`timestamp` 是事件时间，不保证单调递增；业务计时与去重必须使用自己的单调时钟或到达时间，不能直接用 `timestamp` 做超时判断。

`timestamp` 与 `receivedAt` 的差值可用于观测采集延迟，但可能受平台时钟或系统时钟偏差影响。不得仅因 `timestamp` 早于当前时间就丢弃事件。

## 3. 连接状态

`connectionState` 描述事件发射瞬间的采集通道状态，不直接代表主播是否在直播，也不得直接结束直播会话。

| 值 | 含义 |
| --- | --- |
| `disconnected` | 尚未连接或已主动断开。 |
| `connecting` | 正在建立首次连接。 |
| `connected` | 采集通道已连接；不保证此刻有弹幕，房间可能处于安静状态。 |
| `room_offline` | 基础设施可达，但目标直播间当前未开播。 |
| `reconnecting` | 曾连接或尝试连接后断开，正在退避重连。 |
| `error` | 不可自动恢复或尚未归类的错误状态；原因放在 `connection_status.payload.reason` 或 `CollectorStatus.last_error`。 |

`1.0` 生产端只能发射上表值。消费端若收到更高 `1.x` 新增的未知连接状态，必须按“非已连接”处理并记录诊断信息，不得崩溃或把未知值当作 `connected`。

网络断开、心跳超时或底层重连**必须**通过 `connection_status` 表达，不得伪造 `live_ended`。`live_ended` 只由平台明确的下播事件或可信的会话结束信号触发。房间暂时未开播也先表达为 `room_offline` / `room_status(live=false)`，由业务层决定会话策略。

## 4. 用户与粉丝团

`user` 非 `null` 时，三个字段均必须出现：

| 字段 | JSON 类型 | 语义 |
| --- | --- | --- |
| `userId` | string \| null | 平台用户 ID；来源没有时为 `null`。 |
| `nickname` | string \| null | 昵称原文；缺失或纯空白时为 `null`，不得用 `""` 占位。业务兼容层再按旧规则截断为 40 个字符。 |
| `fansClub` | object \| null | 粉丝团灯牌快照。 |

`fansClub` 的二义性必须明确区分：

- `fansClub: null`：**确认没有粉丝团灯牌**，或该来源明确表示无灯牌。
- `fansClub: { ... }`：确认存在粉丝团身份，但每个属性仍可能未知。
  - `name: null`：牌名为空、纯空白或未知。真实 DyHub 样本中 `name` 常为空串，映射时必须转为 `null`。
  - `level: null`：当前等级未知；等级已知时必须是 `>= 1` 的整数。
  - `anchorId: null`：归属主播未知；已知时保留平台原始 ID，供后续“只认本直播间粉丝团”校验。
  - `status: null`：状态未知；已知时为 `>= 0` 的整数。VER-01 观测到 `1`、`2`，当前不得据此过滤。

粉丝团等级是**软优先级**信号，不是消息准入门槛。只有 `fansClub != null` 且 `level` 为整数并达到业务阈值时才可自动通过；`fansClub: null` 或 `level: null` 都必须进入待确认，不得丢弃请求。

## 5. 事件类型与 Payload

### 5.1 必选事件

| `type` | `user` | `payload` 必填字段 | 说明 |
| --- | --- | --- | --- |
| `chat` | 非空对象 | `content: string`，已 trim 且至少包含一个非空白字符 | 聊天弹幕。采集器负责去掉 `[表情]` 占位；纯表情或空白内容不得产出 `chat`。 |
| `user` | 非空对象 | `action: "enter" \| "leave" \| "unknown"` | 用户进出类事件。 |
| `fans_club` | 非空对象 | `action: "join" \| "level_up" \| "level_down" \| "unknown"`；`level: integer \| null`；`anchorId: string \| null` | 独立粉丝团变化事件。聊天中携带的灯牌快照放在信封 `user.fansClub`，不额外生成此事件。 |
| `live_started` | `null` | `startedAt: integer`（毫秒）；`title: string \| null` | 平台确认开播。`startedAt` 必须为正毫秒时间戳。 |
| `live_ended` | `null` | `endedAt: integer`（毫秒） | 平台确认下播。不得由网络断开推导。 |
| `room_status` | `null` | `live: boolean`；`startedAt: integer \| null`；`title: string \| null` | 房间状态快照。`live=true` 时 `startedAt` 仍可为 `null` 表示未知。 |
| `connection_status` | `null` | `previous: ConnectionState \| null`；`reason: string \| null`；`retryInMs: integer \| null`（`>= 0`） | 采集连接状态变化。`reason` 不得包含 Cookie、Token、密钥或原始签名。 |

### 5.2 可选扩展事件

| `type` | `user` | `payload` 必填字段 | 说明 |
| --- | --- | --- | --- |
| `gift` | 非空对象 | `giftId: string \| null`；`giftName: string \| null`；`count: integer >= 1`；`diamond: integer \| null`（`>= 0`） | 礼物事件。`diamond` 未知时为 `null`。 |
| `follow` | 非空对象 | 无，标准 payload 为 `{}` | 关注事件。 |
| `like` | 非空对象 | `count: integer >= 1` | 点赞事件。 |
| `enter` | 非空对象 | 无，标准 payload 为 `{}` | 进场事件；也可用 `user(action=enter)`。 |
| `room_stats` | `null` | `viewerCount: integer \| null`（`>= 0`）；`likeCount: integer \| null`（`>= 0`） | 房间统计快照。 |

所有已知 `payload` 允许额外字段；额外字段按未知字段忽略。系统事件若错误携带非 `null` 的 `user`，属于契约违规。

### 5.3 事件命名映射

面向 SDK 的 PascalCase 名称与线上 `type` 的固定映射如下：

| SDK 名称 | `type` |
| --- | --- |
| `Chat` | `chat` |
| `User` | `user` |
| `FansClub` | `fans_club` |
| `LiveStarted` | `live_started` |
| `LiveEnded` | `live_ended` |
| `RoomStatus` | `room_status` |
| `ConnectionStatus` | `connection_status` |
| `Gift` | `gift` |
| `Follow` | `follow` |
| `Like` | `like` |
| `Enter` | `enter` |
| `RoomStats` | `room_stats` |

## 6. 与旧归一化输入的兼容映射

原项目业务路由消费的是：

```json
{
  "nick": "小A",
  "badge": { "name": "星光", "level": 9 },
  "text": "排队 晴天",
  "ts": 1798700004900,
  "source": "dyhub",
  "roomId": "100000000001"
}
```

新事件进入旧业务路由前，由适配层按以下规则投影；非 `chat` 事件不得进入 `parseCommand`：

| 旧字段 | 来自统一事件 | 兼容规则 |
| --- | --- | --- |
| `nick` | `user.nickname` | `null` 映射为 `""`，再按旧规则截断到 40 个字符。 |
| `badge` | `user.fansClub` | 仅当 `fansClub != null` 且 `level` 为整数时生成 `{ name: fansClub.name ?? "", level }`；否则为 `null`。 |
| `text` | `payload.content` | 原样传入；应已 trim 并去表情占位。 |
| `ts` | `timestamp` | 直接传入，不参与旧路由的 3 秒去重计时。 |
| `source` | 入口上下文 | 由 `EventIngress.collector_id()` 或 `Collector::id()` 提供（如 `dyhub`、`userscript`、`mock`），不塞入统一事件信封。 |
| `roomId` | `roomId` | `null` 时按旧行为回退到 `settings.anchor.roomId`。 |

旧适配器把 `badge` 缺失与等级无法解析都折叠为 `null`；新契约保留 `fansClub` 对象与 `level: null` 的“存在但未知”语义。兼容投影仍折叠为旧 `badge: null`，因此不会改变自动通过结果，但诊断层可以区分两者。

## 7. DyHub 状态映射

DyHub `/api/rooms` 状态到统一连接状态的映射：

| DyHub `status` | `connectionState` | `room_live` |
| --- | --- | --- |
| `live` | `connected` | `true` |
| `connecting` | `connecting` | `null` |
| `not-connected` | `disconnected` | `null` |
| `closed` | `room_offline` | `false` |
| `error` | `error` | `null` |
| 未知值 | `error` | `null` |

`reachable=false` 表示 DyHub 不可达，由采集器生命周期映射为 `Stopped` 或 `Failed`，连接状态为 `disconnected`。状态探针只用于产生状态快照与健康展示，不得自动生成 `live_ended`。

## 8. 示例：连接状态变化

```json
{
  "schemaVersion": "1.0",
  "platform": "douyin",
  "roomId": "100000000001",
  "messageId": null,
  "timestamp": 1798700100000,
  "receivedAt": 1798700100012,
  "type": "connection_status",
  "connectionState": "reconnecting",
  "user": null,
  "payload": {
    "previous": "connected",
    "reason": "upstream heartbeat timeout",
    "retryInMs": 3000
  }
}
```

## 9. 校验与兼容验收

- 结构校验以 `schemas/danmaku-event-v1.json` 为准，基准为 JSON Schema Draft 2020-12。
- 固定样例位于 `tests/fixtures/danmaku/valid/` 与 `tests/fixtures/danmaku/invalid/`，全部为合成数据。
- 运行 `node tests/fixtures/danmaku/validate.mjs` 必须满足：所有 `valid` 通过，所有 `invalid` 失败。
- 适配器与采集器还应验证语义：`chat` 内容已去表情且非空、状态事件不携带用户、未知字段不影响反序列化、未知 `type` 被安全忽略。
- 真实直播数据不得直接进入仓库 fixtures；需要回放的真实样本必须先脱敏并单独标注来源。
