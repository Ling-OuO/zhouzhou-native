# Application workflow 状态推导审查报告

## 审查范围

审查目标为 `crates/application/src/lib.rs` 中新增的 workflow 状态推导，重点覆盖以下事件和路径：

- `request_in`
- `request_auto`
- `request_approve`
- `request_reject`
- `queue_add`
- `song_start`
- `song_finish`
- `song_skip`
- 失败事件
- `undo` 撤销

本次审查只修改本报告文件，未修改源码、测试或其他文档。

## 验证结果

执行命令：

```text
cargo test -p zhouzhou-application
```

结果：

- 7 个单元测试通过
- 0 个失败
- 0 个忽略
- doctest 0 个测试，结果通过

现有 application workflow 测试 `workflow_status_is_replayed_from_events_without_synthetic_rows` 覆盖了：

- `queue_add` → `song_skip`
- `queue_add` → `song_start` → `song_finish`
- `request_in` → `request_approve`
- `request_in` → `request_reject`
- 六种最终状态计数和拒绝原因

该测试没有覆盖 `request_auto`、失败事件和 `undo`。domain 层已有 `request_auto` 撤销相关测试，但没有直接验证 application 层的 `WorkflowSnapshot` 输出。

## 当前推导行为

| 事件 | 当前推导结果 |
| --- | --- |
| `request_in` | 创建 `pending` 项，默认项 ID 为 `request_<requestId>` |
| `request_auto` | 创建 `accepted` 项，项 ID 为 `q_<event.seq>` |
| `request_approve` | 按 `requestId` 找到待处理项，改为 `accepted`，项 ID 改为 `q_<event.seq>` |
| `request_reject` | 按 `requestId` 改为 `failed`，原因固定为“主播拒绝了这条点歌” |
| `queue_add` | 创建 `accepted` 项，缺少 `itemId` 时使用 `q_<event.seq>` |
| `song_start` / `song_resing` | 按 `itemId` 或回退匹配改为 `playing` |
| `song_finish` | 按 `itemId` 或回退匹配改为 `completed` |
| `song_skip` | 按 `itemId` 或回退匹配改为 `skipped` |
| `queue_remove` | 改为 `failed`，原因固定为“已从队列移除” |
| 失败事件 | 仅识别 `request_failed`、`request_error`、`song_failed`、`song_error`、`playback_failed`、`queue_failed`、`workflow_failed`，并改为 `failed` |
| `undo` | 预先收集所有 `targetSeq`。普通被撤销事件跳过，撤销 `request_auto` 时按 domain reducer 语义转换为 `request_in`，恢复为 `pending` |

## 发现的问题

### P1：当前播放项的开始时间会被快照时间覆盖

位置：`crates/application/src/lib.rs:470-480`、`crates/application/src/lib.rs:564-571`

事件重放阶段会先用 `song_start` 的事件时间设置 `started_at`。随后，只要 domain state 仍然处于 `Singing` 且该项位于队首，队列同步阶段又调用：

```rust
workflow_set_status(item, "playing", now, None);
```

这里的 `now` 是生成快照的时间，而不是 `song_start` 的事件时间。因此当前正在播放的项每次刷新快照都会得到新的 `started_at` 和 `updated_at`，失去真实的开唱时间。这个问题会影响播放时长、事件详情和后续以 workflow 时间为依据的 UI 展示。

建议队列同步只补齐缺失状态，保留事件重放已经得到的 `started_at`。如果确实需要从 state 补齐，应使用已有的 `started_at` 或当前歌曲计时器的开始时间。

### P1：缺少 `itemId` 的事件回退匹配与 reducer 的队首语义不一致

位置：`crates/application/src/lib.rs:470-477`、`crates/application/src/lib.rs:484-491`、`crates/application/src/lib.rs:498-505`

`domain::reducer` 对不带 `itemId` 的 `song_skip` 和 `song_finish` 使用当前队首。workflow 推导在缺少 `itemId` 时却从后往前寻找：

- `song_start` 找最后一个 `accepted` 项
- `song_finish` 找最后一个 `playing` 项
- `song_skip` 找最后一个 `accepted` 或 `playing` 项

当队列有多个已接受项，旧事件、导入事件或手工构造事件不带 `itemId` 时，workflow 项目可能与 domain state 指向不同歌曲。当前生产动作通常会写入 `itemId`，所以正常新事件不易触发，但这仍是事件重放兼容性问题。

建议统一使用 domain 当前项或队列首项作为无 `itemId` 的回退目标，并增加两个以上队列项的回放测试。

### P1：失败事件没有统一的生产契约，未知失败事件会静默丢失

位置：`crates/application/src/lib.rs:518-542`

workflow 只识别 7 个字符串形式的失败事件。仓库中没有发现 domain reducer 或 application action 会生成这些事件。现有 `perform_action` 的业务错误会直接返回 `ActionResponse { ok: false, body: ... }`，不会写入失败事件。因此当前失败分支只能处理外部或未来代码自行写入的兼容事件。

如果上游使用 `failed`、`error`、`request_denied`、`playback_error` 等其他事件名称，这些事件会落入 `_ => {}`，既不会生成 `failed` 项，也不会增加 `failed_count`。建议定义一个规范的失败事件类型和 payload，至少包含 `itemId` 或 `requestId`、原因和时间，并让事件生产方与 application 推导共用该契约。至少应补充一个 application 测试验证失败事件能够关联已有请求或队列项。

### P2：手动 `queue_add` 的来源信息在 workflow 中丢失

位置：`crates/application/src/lib.rs:442-447`

`WorkflowItem` 的 `source` 直接读取 `queue_add` payload。当前 reducer 的 `addSong` / `addBlindbox` 生成的 `queue_add` payload 只有 `kind` 和 `value`，没有 `source`。因此手动加入的项目会得到空来源，尽管 domain state 中该项目的来源是 `manual`。如果 UI 依赖来源区分“弹幕点歌”和“主播手动添加”，workflow 页面会显示不完整。

建议在 `queue_add` 推导时把缺失来源补为 `manual`，或者让事件生产方显式写入来源。该决定应与历史事件兼容。

### P2：application 层没有直接验证 `request_auto` 和撤销输出

位置：`crates/application/src/lib.rs:357-374`、`crates/application/src/lib.rs:377-396`

实现与 domain `fold` 的语义基本一致。被撤销的 `request_auto` 会转为 `request_in` 并进入 `pending`，这是正确方向。但 application 测试没有直接断言以下组合：

- `request_auto` → `undo` → `pending`
- `request_auto` → `undo` → `request_approve` → `accepted`
- `request_approve` 或 `request_reject` 被撤销后恢复到待处理状态
- `song_start` 或 `song_skip` 被撤销后的 workflow 状态

建议补齐这些测试，尤其是撤销后又有后续事件的情况，避免 workflow 输出与 `fold` 逐渐分叉。

## 结论

主流程的基本状态映射已经存在，现有 application 测试全部通过，普通的请求、队列、播放、完成、跳过和拒绝路径可工作。当前不建议把该 workflow 状态推导视为已完全稳定，至少应优先修正当前播放时间覆盖和无 `itemId` 回退语义两个 P1 问题，并补充失败事件和撤销路径的 application 级测试。失败事件还需要明确唯一的事件契约，否则 UI 的失败状态无法保证来自真实业务事件。
