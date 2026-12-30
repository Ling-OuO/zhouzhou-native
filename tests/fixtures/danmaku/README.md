# 弹幕事件契约固定样例

本目录是 `docs/contracts/danmaku-event-v1.md` 与 `schemas/danmaku-event-v1.json` 的可执行基线。

## 数据性质

全部 fixtures 均为**合成测试数据**，字段语义依据原项目代码、`VER-01` 脱敏观察与 Phase 8 契约构造，不是真实直播录制，不包含真实用户身份、Cookie、Token、密钥或完整直播间报文。模拟回放必须标注 `collector_id = "mock"`，不得与真实采集数据混淆。

## 目录

- `valid/`：必须通过 JSON Schema 校验的 `1.0` 事件，覆盖全部必选与可选事件类型，以及 `fansClub` 的三种状态：
  - `chat_fansclub.json`：带已知等级灯牌；
  - `chat_no_fansclub.json`：确认无灯牌，同时覆盖 `messageId`、`userId` 为 `null`；
  - `chat_fansclub_unknown.json`：灯牌对象存在但等级等属性未知；
  - `fans_club.json`：独立粉丝团变化；
  - `live_started.json`、`live_ended.json`、`room_status.json`、`connection_status.json`：直播与连接状态事件；
  - `gift.json`、`follow.json`、`like.json`、`enter.json`、`room_stats.json`：扩展事件；
  - `user.json`：用户进出事件。
- `invalid/`：必须被 Schema 拒绝的反例。

| 文件 | 预期失败原因 |
| --- | --- |
| `chat_user_null.json` | `chat` 用户事件携带 `user: null` |
| `chat_empty_content.json` | `chat.payload.content` 为空 |
| `connection_state_unknown.json` | 顶层 `connectionState` 不在 v1 枚举中 |
| `fansclub_level_zero.json` | 已知灯牌等级小于 1 |
| `live_started_user_not_null.json` | 系统事件错误携带用户 |
| `missing_message_id.json` | 缺少必填信封字段 `messageId` |
| `schema_version_2.json` | 主版本 `2.0` 不受 v1 Schema 接受 |

## 校验

在 `zhouzhou-native` 根目录运行：

```powershell
node tests/fixtures/danmaku/validate.mjs
```

脚本零第三方依赖，内置本契约使用到的 JSON Schema Draft 2020-12 子集：`$ref`、`type`、`required`、`enum`、`const`、`pattern`、`minLength`、`minimum`、`oneOf`、`allOf`、`anyOf`、`if/then/else`、`properties`、`additionalProperties`。期望输出：

```text
PASS: 14 valid fixtures accepted, 7 invalid fixtures rejected
```

这些 fixtures 只验证结构与字段约束；去表情、指令解析、房间约束、去重、灯牌软优先级和背压仍由对应单元测试覆盖。
