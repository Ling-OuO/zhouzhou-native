# 点歌队列与待处理审查报告

## 审查范围

本报告只审查桌面控制台的 tab 1「点歌队列」和 tab 2「点歌队列 · 待处理」，重点核对六种队列状态是否有真实数据来源，以及主播能否从这两个页面完成对应操作。

审查基于当前工作树。工作区在审查开始前已有其他源码和文档改动，本次没有修改这些文件，只新增本报告。

## 总结结论

应用层已经具备一套基于事件日志回放的 `WorkflowSnapshot`。它会从 `request_in`、`request_auto`、`request_approve`、`request_reject`、`queue_add`、`song_start`、`song_finish`、`song_skip`、`queue_remove` 和若干失败事件派生六种状态。`CoreRuntime::view` 和桌面后端快照都能提供这份数据。

桌面 UI 没有把这套统一快照接到 tab 1 和 tab 2。`apply_snapshot` 只把六种状态的数量写入总览和 tab 1 的摘要条，实际列表仍来自 `snapshot.queue` 与 `snapshot.pending`。结果是

- 待处理和当前队列有真实条目，但没有统一状态字段
- 已接受和播放中主要以数量、当前行标记或总览卡片表达
- 已完成的 `sung-model` 虽然被填充，但没有任何 Slint 页面渲染它
- 失败和跳过只有摘要数量，条目、原因和关联 ID 在队列页不可见
- 播放控制在总览页和全局快捷键中可达，tab 1 的队列行没有上下文操作
- tab 2 的通过和拒绝可用，但处理后只能看到提示，不能在本页追踪最终状态

因此，数据层的六状态基础为 **部分通过**，tab 1/2 的六状态业务视图为 **阻断**。当前页面更像当前队列和人工审核列表，不能完成六状态队列审查要求。

## 证据链

### 统一状态数据已经存在

应用层的 `WorkflowItem` 包含条目 ID、请求 ID、歌名、点歌人、来源、状态、状态文案、原因和请求、接受、开始、完成、更新时间。`WorkflowSnapshot` 还包含六种状态的计数。

- `crates/application/src/lib.rs:74-104`
- `crates/desktop-ui/src/model.rs:77-107`

`workflow_snapshot_from_events` 的状态转换如下

- `request_in` 进入 `pending`
- `request_auto` 直接进入 `accepted`
- `request_approve` 将对应请求转为 `accepted`
- `request_reject` 转为 `failed`，原因固定为「主播拒绝了这条点歌」
- `queue_add` 进入 `accepted`
- `song_start` 和 `song_resing` 转为 `playing`
- `song_finish` 转为 `completed`
- `song_skip` 转为 `skipped`
- `queue_remove` 转为 `failed`，原因固定为「已从队列移除」
- `request_failed`、`request_error`、`song_failed`、`song_error`、`playback_failed`、`queue_failed`、`workflow_failed` 作为失败事件转为 `failed`

对应实现位于 `crates/application/src/lib.rs:352-643`。

运行时将快照放入 view，桌面后端再次解析并写入 `ConsoleSnapshot.workflow`

- `crates/application/src/lib.rs:980-1015`
- `crates/desktop-ui/src/backend.rs:278-340`
- `crates/desktop-ui/src/model.rs:585-695`

### UI 目前没有使用统一状态条目

`apply_snapshot` 会设置六个 workflow 数量属性，但列表模型使用的是另一组数据

- `set_workflow_*_count` 使用 `snapshot.workflow`，见 `crates/desktop-ui/src/console.rs:668-685`
- `set_queue_model(queue_rows(snapshot))` 使用 `snapshot.queue`，见 `crates/desktop-ui/src/console.rs:766-770`
- `queue_rows` 只把 `QueueItemData` 转成 `QueueRow`，见 `crates/desktop-ui/src/console.rs:819-837`
- `set_pending_model(pending_rows(snapshot))` 使用 `snapshot.pending`，见 `crates/desktop-ui/src/console.rs:768-770`
- `pending_rows` 只把 `PendingItemData` 转成 `PendingRow`，见 `crates/desktop-ui/src/console.rs:839-855`

`QueueRow` 没有状态、来源、请求 ID、动作时间、失败原因或跳过原因。`PendingRow` 没有状态、规则命中详情、请求时间或最终动作字段。

- `crates/desktop-ui/src/ui.rs:5-34`

`model_signature` 也没有包含 `snapshot.workflow`。如果未来只改变历史状态或状态原因，而 `queue` 和 `pending` 不变，当前模型刷新条件不会感知这类变化。

- `crates/desktop-ui/src/console.rs:1068-1180`

## 六状态核对

| 状态 | 真实数据来源 | tab 1/2 当前可见性 | 操作可达性 | 结论 |
| --- | --- | --- | --- | --- |
| 待处理 | `request_in`、`state.pending`、`WorkflowSnapshot.pending` | tab 2 显示当前待处理条目，tab 1 显示数量 | tab 2 每条可通过或拒绝，总览也可处理最早一条 | 数据和基础操作通过，统一状态详情缺失 |
| 已接受 | `request_auto`、`request_approve`、`queue_add`、当前 `state.queue` | tab 1 显示当前队列条目和数量，不显示「已接受」状态标签或筛选 | 可改名、上下移动、移除。开始演唱要离开队列页到总览或使用 F1 | 有真实来源，tab 1 的状态表达部分缺失 |
| 播放中 | `song_start`、`song_resing`、`state.status == singing`、当前队列首项 | 总览显示播放中，tab 1 只给首行 `current` 标记，没有播放中标签 | 完成、重唱、跳过在总览按钮或 F1/F5 可达，tab 1 行内不可达 | 有真实来源，队列上下文操作不完整 |
| 已完成 | `song_finish`、`state.sung`、`WorkflowSnapshot.completed` | tab 1 只显示完成数量。`sung-model` 被填充但未渲染，tab 2 不可见 | 没有从 tab 1/2 打开完成条目、事件或统计详情的操作 | 数据存在，队列页访问被阻断 |
| 失败 | `request_reject`、`queue_remove` 和预留失败事件被派生为 `failed` | tab 1 只显示失败数量，点击「失败 / 跳过」会跳到 tab 9 弹幕事件，不能查看失败条目 | 拒绝和移除可触发。没有失败条目、原因、重试或修正设置入口 | 计数有来源，失败语义与条目可达性不足 |
| 跳过 | `song_skip` 事件和 `WorkflowSnapshot.skipped` | tab 1 只显示跳过数量，跳过条目不会留在当前队列，tab 2 不可见 | F5 或总览按钮可触发，队列页没有跳过操作和历史入口 | 事件和计数有来源，条目、原因和恢复操作缺失 |

### 待处理

tab 2 的数据来自 `state.pending`，不是 `WorkflowSnapshot.items`。页面能展示歌曲或盲盒、点歌人、徽章、来源以及「队列已满」「重复点歌」两个标记。

- `crates/desktop-ui/src/model.rs:348-359`
- `crates/desktop-ui/src/model.rs:1013-1075`
- `crates/desktop-ui/src/ui.rs:1104-1189`

每行的「通过」和「拒绝」分别调用 `approve-requested` 和 `reject-requested`，桌面回调会分发到 `approve` 和 `reject`。这两个动作是真实可执行的，成功后会触发刷新。

- `crates/desktop-ui/src/ui.rs:1173-1184`
- `crates/desktop-ui/src/console.rs:304-322`
- `crates/desktop-ui/src/backend.rs:399-417`

局限在于，tab 2 没有请求时间、request ID、规则阶段详情或对应事件入口。拒绝后条目从 `state.pending` 移除，页面只留下短暂的成功提示。最终被派生为 `failed` 的记录没有在 tab 2 或 tab 1 中继续追踪。

### 已接受

tab 1 的当前队列来自 `state.queue`，队列行可执行改名、上移、下移和移除。

- `crates/desktop-ui/src/ui.rs:880-1102`
- `crates/desktop-ui/src/console.rs:819-837`
- `crates/desktop-ui/src/console.rs:326-365`

当前队列中的非首项通常对应 `accepted`，直播状态为演唱中时首项会被 workflow 派生为 `playing`。但 `QueueRow` 没有状态字段，页面无法让主播确认一行是已接受还是播放中。当前行只通过颜色和 `row.current` 表达，且这些信息没有进入详情或事件链。

### 播放中

播放状态由领域状态和事件真实支持。总览中的当前播放区显示歌曲、点歌人、演唱计时，并提供完成、重唱 / 跳过和叠层显示控制。

- `crates/desktop-ui/src/ui.rs:704-774`
- `crates/desktop-ui/src/model.rs:315-386`

tab 1 没有针对当前行的「开始演唱」「完成」「重唱」「跳过」按钮。主播必须切回总览，或使用全局 F1、F5 快捷键。操作能力存在，操作位置与队列条目脱离。

### 已完成

领域层的 `song_finish` 会把当前项写入 `state.sung`，工作流投影也会创建 `completed` 条目。桌面端还会把 `snapshot.sung` 转成 `SungRow`。

- `crates/domain/src/reducer.rs:340-356`
- `crates/application/src/lib.rs:484-496`、`588-618`
- `crates/desktop-ui/src/console.rs:857-869`

但 `SungRow` 和 `sung-model` 没有出现在 `ui.rs` 的渲染树中。当前队列页面没有已完成分组或历史列表，完成数量只在 tab 1 的摘要条和总览场次摘要中出现。因此完成状态的真实数据不能被主播从队列工作流中检查。

### 失败

工作流投影确实产生失败条目和数量。当前实现把人工拒绝和主动移除都映射到 `failed`，并分别写入原因。

- `request_reject` 映射到「主播拒绝了这条点歌」，见 `crates/application/src/lib.rs:418-440`
- `queue_remove` 映射到「已从队列移除」，见 `crates/application/src/lib.rs:512-516`

这两个动作是正常业务决策，和播放、连接、持久化等技术失败使用同一个状态键。代码虽然接受多个失败事件名称，当前桌面队列操作没有产生这些技术失败事件。因而 `failed` 的计数有真实事件基础，但不能直接等价为「播放失败」。页面也没有显示失败阶段、关联 ID、失败原因或重试入口。

tab 1 的「失败 / 跳过」摘要卡点击后设置 `tab = 9`，进入弹幕事件页。该跳转没有携带条目 ID，也不能保证事件页能定位对应失败记录。

- `crates/desktop-ui/src/ui.rs:942-955`

### 跳过

F5 在非演唱且有当前项时产生 `song_skip`，领域 reducer 会把当前项从队列移除并重置播放状态。工作流投影会保留该事件对应的 `skipped` 条目，因此计数和状态本身有事件来源。

- `crates/domain/src/reducer.rs:690-712`
- `crates/domain/src/reducer.rs:358-367`
- `crates/application/src/lib.rs:498-510`

跳过原因没有写入事件或工作流条目，`workflow_set_status` 接收到的原因是空值。跳过条目从 `state.queue` 消失，当前 UI 没有使用 workflow 条目构建历史列表，也没有「重新加入队列」或查看跳过事件的操作。tab 1 只能看到跳过数量。

## 操作可达性

### tab 1「点歌队列」

可直接完成的操作

- 手动添加歌曲
- 添加盲盒
- 修改当前队列中可编辑歌曲的歌名
- 上移和下移队列项
- 移除队列项
- 点击「待处理」数量进入 tab 2

不可在当前条目上下文中完成的操作

- 开始演唱
- 完成演唱
- 重唱
- 跳过
- 查看该条目的原始弹幕、规则命中和最终动作
- 查看已完成、失败、跳过条目
- 从失败或跳过记录恢复到队列

开始、完成、重唱和跳过的实现位于 `backend.rs` 的快捷键分发，但 UI 入口在总览当前播放卡。tab 1 只显示当前行，不提供同样的操作按钮。

### tab 2「待处理」

可直接完成的操作

- 逐条通过
- 逐条拒绝
- 通过或拒绝后自动刷新当前列表
- 从侧边栏返回 tab 1

缺失的上下文操作

- 打开原始弹幕和事件链
- 查看完整规则命中过程
- 查看请求时间和 request ID
- 处理后查看它进入已接受或失败的记录
- 对被拒绝请求查看失败原因和最终动作
- 在队列已满或重复点歌时直接跳转规则设置

总览中的待处理卡只处理 `pending-model[0]`，它提供了最早一条请求的通过和拒绝入口。快捷键 F6、F7 在没有 request ID 时也默认处理最早的待处理请求，主播需要依赖当前排序确认目标。

## 关键问题分级

### P0 统一状态条目没有接入 tab 1/2

应用层已提供 `WorkflowSnapshot.items`，UI 只消费计数。六状态要求的是可检查和可操作的条目，当前页面无法完成已完成、失败、跳过的核对，也不能在一个列表中观察状态迁移。

建议让 tab 1 使用工作流条目作为唯一列表源，并保留「当前待处理」「播放中」「已接受」「已完成」「失败」「跳过」分组或筛选。tab 2 可以作为 tab 1 的待处理筛选视图，而不是另一套数据模型。

### P0 已完成模型被填充但没有渲染

`SungRow` 和 `sung-model` 有转换逻辑，却没有对应视图。已完成状态只能作为计数存在，无法查看歌曲、点歌人、时长和完成时间。

### P1 失败语义混合

`request_reject` 和 `queue_remove` 被映射为 `failed`。这会把正常业务决定显示成技术失败。至少需要保留最终动作子类型和原因，或分别表达拒绝、移除和技术失败。

### P1 跳过条目缺少原因和恢复入口

`song_skip` 的事件能保留状态，但没有原因字段，队列 reducer 又会移除当前项。跳过条目在 UI 中只能通过数量间接感知。

### P1 播放控制离开队列上下文

队列页是主播处理歌曲的主要工作区，但开始、完成、重唱、跳过只能在总览或快捷键中触发。应在播放中条目上提供同一组操作，并根据领域状态禁用不适用动作。

### P2 tab 2 缺少事件和规则详情

待处理行只有队列已满和重复点歌两个简单标记。主播无法从该页确认识别结果、具体命中规则和拒绝后最终动作。

### P2 摘要跳转不带条目上下文

tab 1 的「失败 / 跳过」摘要只跳到 tab 9，完成摘要没有跳转，接受和播放摘要也没有跳转。数量和条目之间缺少可追踪入口。

## 建议验收路径

重构后应使用同一条点歌请求验证以下迁移

1. 发送一个需要人工确认的点歌，确认它以 `pending` 出现在 tab 2，并能看到请求 ID、规则结果和原始事件入口。
2. 在 tab 2 点击通过，确认条目移动到 tab 1 的 `accepted`，保留请求来源和接受时间。
3. 在 tab 1 对该条目开始演唱，确认它移动到 `playing`，播放控制留在该条目上下文。
4. 完成演唱，确认条目移动到 `completed`，可查看时长、完成时间和事件链。
5. 对另一条当前歌曲执行跳过，确认它出现在 `skipped`，包含动作时间、原因或动作来源，并且不会进入已唱统计。
6. 拒绝一条待处理请求，确认它出现在有明确动作子类型的拒绝记录中，不要把正常拒绝误报成技术失败。
7. 触发一个真实播放或输出失败事件，确认它进入 `failed`，显示失败阶段、原因、关联 ID和可执行的重试或设置入口。
8. 在 980 × 610 窗口检查六种状态筛选、条目操作和空状态是否仍然可见、可滚动和不被裁切。

## 静态验证记录

- 已核对 `WorkflowSnapshot` 的结构和事件派生逻辑
- 已核对领域 reducer 对 `request_reject`、`queue_remove`、`song_finish`、`song_skip` 的状态影响
- 已核对 `apply_snapshot`、`queue_rows`、`pending_rows` 和 Slint tab 1/2 的绑定关系
- 已核对 `ConsoleCommand`、桌面回调和快捷键分发
- 应用层和桌面后端已有针对事件派生六状态的单元测试，见 `crates/application/src/lib.rs:1897-2023` 和 `crates/desktop-ui/src/backend.rs:1005-1084`
- 本次审查没有修改源码、锁文件、资源或既有文档

## 最终判定

| 审查项 | 判定 |
| --- | --- |
| 六状态是否有应用层真实来源 | 部分通过。事件回放和计数存在，失败语义仍需拆分 |
| tab 1 是否能查看六状态条目 | 阻断。当前只显示当前队列和摘要计数 |
| tab 2 是否能处理待处理请求 | 通过。逐条通过和拒绝可执行 |
| tab 1 是否能完成播放控制 | 部分通过。控制在总览和快捷键可用，队列条目上下文不可用 |
| 已完成是否可追溯 | 阻断。模型被填充但没有 UI 列表 |
| 失败是否可追溯和处理 | 阻断。只有混合计数，没有条目、原因和重试入口 |
| 跳过是否可追溯和恢复 | 阻断。事件可派生，条目和原因不可见 |
