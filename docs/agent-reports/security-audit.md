# UI 重构安全审查报告

- 审查角色：`security-audit`
- 审查范围：主播控制台 UI 重构及其 UI 数据投影
- 审查对象：`9ac95f8`、`6a62874`、`1d0b1fe`，以及当前工作树中与桌面控制台相关的 `crates/desktop-ui`、`crates/app/src/host.rs` 和必要的领域层渲染代码
- 审查方式：静态追踪敏感字段从运行时状态到 Slint 属性、列表模型和可见文案的路径
- 修改范围：仅本报告文件。未修改源码、测试或配置

## 结论摘要

当前 UI 没有发现 `dyhubSecret` 被直接绑定到 Slint 文本、输入框、列表模型或用户可见提示中。`SettingsSnapshot` 只投影了房间 ID，没有投影密钥，`build_snapshot` 也没有把完整设置对象直接交给 UI。

发现 2 个需要在后续修复中处理的中风险展示问题，以及 1 个防御性设计问题。

1. 普通弹幕的昵称和原文被拼接后显示在总览首页的“弹幕接收”区域。主播在录屏、截图或共享总览时，会把事件页之外的用户隐私内容一并带出。
2. 连接状态的 `reason` 由采集事件原样进入状态详情并显示在总览和弹幕事件页。当前上游契约要求 reason 脱敏，但 UI 边界没有再次做分类、截断或敏感字段保护。
3. 房间 ID 在直播设置之外还出现在总览连接详情和弹幕事件页。它不是 `dyhubSecret` 级别的凭据，连接诊断中有合理用途，但总览首页不需要显示完整 ID，建议在非设置页使用“已配置”或部分掩码。

## 字段流向审计

### `dyhubSecret`

**当前判断：未发现直接可见泄漏。**

- `crates/app/src/host.rs:668-700` 只在创建 DyHub client 时读取密钥，并传入 `DyHubConfig`。
- `crates/desktop-ui/src/model.rs:171-189` 的 `SettingsSnapshot` 没有 `dyhubSecret` 字段。
- `crates/desktop-ui/src/model.rs:1179-1234` 的 `parse_settings` 只读取自动审核、队列、房间 ID 和快捷键等字段。
- `crates/desktop-ui/src/console.rs:781-810` 逐个设置 Slint 属性，没有把完整 settings JSON 传给 UI。
- `crates/desktop-ui/src/ui.rs` 没有 `dyhubSecret` 输入框、Text、Hint 或错误消息绑定。
- DyHub 适配器已有 `Debug` 脱敏覆盖，`crates/dyhub-adapter/src/probe.rs:48-54` 和 `crates/dyhub-adapter/src/ingress.rs:25-31` 将 secret 显示为 `<redacted>`。

**防御性注意。** `build_snapshot` 会把完整 `state` 保存进 `OverlaySnapshot.state`，见 `crates/desktop-ui/src/model.rs:1170-1175`。该值当前只供预览渲染读取歌曲、昵称和布局相关字段，`render_preview` 也没有直接序列化完整 state 到文本。但完整 state 可能包含 `state.settings`，未来新增预览调试输出、错误提示或序列化绑定时容易把密钥带入 UI。建议为 OverlayEditor 使用白名单状态 DTO，避免把完整 settings 传到预览层。

### `roomId`

房间 ID 的可见位置如下。

- **预期位置**：直播设置页的“直播间 ID”输入框，`crates/desktop-ui/src/ui.rs:1368-1377`。这是主播配置连接所必需的。
- **可接受但可收敛的位置**：弹幕事件页的“房间：...”诊断标签，`crates/desktop-ui/src/ui.rs:1617-1635`。它帮助确认采集来源是否指向正确房间。
- **不必要的扩散位置**：总览状态详情。`crates/desktop-ui/src/model.rs:394-418` 在连接详情缺失时生成 `房间 {room_id} · 正在连接 SDK`，总览再于 `ui.rs:555-562` 显示该详情。总览只需要连接是否正常和下一步操作，不需要完整房间 ID。

建议在总览只显示“房间已配置”或末 4 位，完整 ID 仅在直播设置和明确的连接诊断详情中显示。

### 用户昵称

昵称出现在以下业务相关位置，基本符合主播工作流。

- 待处理点歌的点歌人，`crates/desktop-ui/src/ui.rs:801-803` 和 `1142-1163`
- 当前歌曲的来源元信息，`model.rs:981-1002` 生成 `点歌：{nick}`
- 已唱记录的点歌人，`model.rs:1086-1091`
- 点歌统计中的观众排行，`ui.rs:2010-2039`
- 叠层预览和公开叠层中的点歌人，`crates/domain/src/overlay_scene.rs:62-67`、`752-814`

这些位置都属于主播查看或直播输出的业务内容。需要额外注意的是，公开叠层会把昵称带到观众可见画面，`showCredit` 只控制署名展示，不提供昵称隐私开关。如果产品需要支持隐私友好的直播，建议新增“叠层显示点歌人”开关，并在默认公开配置中明确提示昵称会进入 OBS 画面。

### 事件原文和昵称组合

这是当前最明显的展示边界问题。

- `crates/app/src/host.rs:460-465` 将 SDK Chat 事件拼成 `昵称：原文`。
- `host.rs:530-538` 将该字符串写入 `lastMessage` 和 `recentEvents`。
- `crates/desktop-ui/src/backend.rs:316-320` 将 `lastMessage` 投影到 `ConsoleSnapshot.danmaku_last_message`。
- `crates/desktop-ui/src/ui.rs:843-845` 在总览首页“弹幕接收”区域显示该字符串。
- `host.rs:585-593` 对点歌事件再次把同一条 `message` 作为 `recentEvents.text` 保存。
- `model.rs:551-583` 只解析 `label`、`text`、`decision` 和时间，没有独立的 nickname、source、room 或 request ID 字段。
- `ui.rs:1692-1733` 在弹幕事件页直接显示 `event.text`，所以昵称和原文无法分开控制。

弹幕事件页显示原文是业务要求的一部分。问题在于总览首页无条件显示最近一条普通弹幕，且事件模型把昵称和原文压成一个字符串。建议将事件结构拆成 `nick`、`text`、`source`、`room_id`、`request_id` 和 `stage`，总览只显示“收到新弹幕”或最近点歌摘要，完整原文只在弹幕事件页的详情中显示。这样既保留审计能力，也避免总览成为原始用户内容的滚动展示区。

## 风险分级

| 编号 | 等级 | 问题 | 影响面 | 建议 |
|---|---|---|---|---|
| SEC-UI-001 | 中 | 总览显示 `昵称：原文` | 截图、录屏、共享屏幕会暴露普通观众昵称和聊天内容 | 总览改为计数、状态或点歌摘要，原文移到事件页 |
| SEC-UI-002 | 中 | 上游连接 `reason` 原样进入 UI | 若上游错误信息包含房间、账号、Token 或请求细节，可能被总览和事件页展示 | 在 host 边界使用固定状态分类和安全原因白名单，限制长度，禁止凭据和原始报文 |
| SEC-UI-003 | 低 | 总览显示完整 `roomId` | 房间 ID 进入截图、录屏或旁观者可见区域 | 总览掩码或只显示已配置，完整值留在设置和主动诊断详情 |
| SEC-UI-004 | 低（防御性） | OverlayEditor 持有包含完整 settings 的 `state` | 未来调试输出或新绑定可能误把密钥带入预览 UI | 使用只含渲染所需字段的白名单 DTO |

## 已验证的安全正向项

- 未发现 `dyhubSecret` 在 Slint 页面中出现。
- 未发现把整个 settings JSON、DyHub 配置或 HTTP 请求体作为 UI 文本显示的路径。
- 现有 Adapter 的 Debug 输出使用 `<redacted>`，没有把密钥放入调试字符串。
- 事件原文当前只从 `recentEvents` 投影到弹幕事件模型和总览最近消息，没有发现写入叠层布局配置或场次列表摘要的路径。
- 事件列表对普通弹幕和点歌判断使用统一 recent event 缓存，当前缓存上限为 100 条，未发现无限增长的 UI 列表绑定。

## 修复优先级

1. 先移除总览对 `danmaku_last_message` 的直接展示，改成无内容摘要或仅对点歌请求显示受控摘要。
2. 将 `DanmakuEventRow` 和 recent event payload 拆成结构化字段，明确事件页才是原文查看入口，并使用 request ID 串起识别、规则和最终动作。
3. 在采集事件到 UI 状态的边界统一清洗连接 reason，禁止凭据、签名、Cookie、Token、原始 JSON 和完整 URL 进入可见详情。
4. 收敛 room ID 的非设置页展示，至少对总览使用掩码。
5. 将 OverlayEditor 的输入从完整 state 改成渲染白名单，避免未来 UI 变更引入密钥回流。

## 验证记录

- 静态搜索覆盖 `dyhubSecret`、`roomId`、`nick`、`recentEvents`、`DanmakuEventRow`、`lastMessage` 和 `settings`。
- 逐条追踪了 host → runtime status → backend snapshot → console apply → Slint 文本的敏感字段路径。
- `cargo check -p zhouzhou-desktop-ui` 已通过。构建仅报告 `crates/desktop-ui/src/backend.rs` 中 `SystemRandom` 和 `StoredEvent` 的已有未使用导入警告，本次审查未修改这些源码。

