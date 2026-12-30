# Model binding 审查报告

审查范围：`crates/desktop-ui/src/model.rs`、`backend.rs`、`console.rs`、`ui.rs`。

## 结论摘要

- 六个工作流状态计数的 Rust → Slint 绑定完整。
- 六个计数会在每次 `ConsoleBridge::snapshot` 刷新时重新读取并调用对应的 `set_*`，初始化、事件观察刷新、无观察器轮询、手动刷新和动作完成后的刷新都会覆盖到这条路径。
- `WorkflowSnapshot.items` 的明细字段没有进入 Slint 生成绑定。当前 UI 只有六个计数属性，没有 `WorkflowRow`、workflow items model 或对应的 `set_*_model`。
- `console.rs::model_signature` 没有纳入 `snapshot.workflow`。这不会阻止六个计数更新，因为计数 setter 位于签名判断之前，但如果后续把 workflow 明细绑定到 UI，必须同时扩展签名。

## 字段链路

### `model.rs`

`WorkflowItemData` 已承载以下明细字段：

- `item_id`
- `request_id`
- `kind_key`、`kind_label`
- `title`、`value`
- `nick`、`source`
- `status_key`、`status_label`
- `reason`
- `requested_at`、`accepted_at`、`started_at`、`finished_at`、`updated_at`

`WorkflowSnapshot` 已承载：

- `generated_at`
- `total_count`
- `pending_count`
- `accepted_count`
- `playing_count`
- `completed_count`
- `failed_count`
- `skipped_count`
- `items`

`build_snapshot` 会从 `view.workflow` 解析 workflow。`parse_workflow` 兼容直接 workflow 对象和带有 `workflow` 包装层的对象，并在六个计数缺失时按 `items[].status_key` 回退计算。解析测试覆盖六种状态和缺失计数回退。

### `backend.rs`

`ConsoleBackend::snapshot_at` 在同一个 runtime 读取闭包中调用 `runtime.workflow_status(now_ms)`，序列化后传给 `parse_workflow`，并用结果覆盖 `build_snapshot` 产生的 workflow：

```text
runtime.workflow_status(now_ms)
  → serde_json::to_value
  → parse_workflow
  → snapshot.workflow
```

因此后台快照不会只依赖旧的 `view.workflow`。`ConsoleBridge::snapshot` 直接委托 `snapshot_at`，没有丢字段或绕过 workflow 结果。

### `console.rs`

刷新入口是 `refresh_window`：

```text
bridge.snapshot(unix_time_ms())
  → apply_snapshot
```

`apply_snapshot` 在模型签名判断之前无条件设置六个计数：

| 工作流状态 | Snapshot 字段 | Slint 属性 | setter |
| --- | --- | --- | --- |
| 待处理 | `pending_count` | `workflow-pending-count` | `set_workflow_pending_count` |
| 已接受 | `accepted_count` | `workflow-accepted-count` | `set_workflow_accepted_count` |
| 播放中 | `playing_count` | `workflow-playing-count` | `set_workflow_playing_count` |
| 已完成 | `completed_count` | `workflow-completed-count` | `set_workflow_completed_count` |
| 失败 | `failed_count` | `workflow-failed-count` | `set_workflow_failed_count` |
| 跳过 | `skipped_count` | `workflow-skipped-count` | `set_workflow_skipped_count` |

每个计数都做了 `u64 → i32` 的上限钳制，避免生成绑定接收 `int` 时溢出。

刷新会在以下场景发生：

- `ConsoleApp::new` 的首次刷新
- bridge observer 回调升级到 UI 事件循环后的刷新
- bridge 没有 observer 时的 16ms 定时轮询
- `ConsoleApp::refresh`
- UI 的 `refresh-requested`
- `execute` 成功完成动作后的刷新

因此六状态计数不会被 `model_signature` 的短路判断挡住。签名只控制列表模型重建，计数 setter 在签名判断前已经执行。

### `ui.rs`

`ConsoleWindow` 声明了六个 `in-out property <int>`，它们在总览和点歌队列页面都有消费位置。由于这些属性是 Slint 组件属性，生成代码会提供对应的 `get_*` / `set_*` 方法，当前 `console.rs` 的六个 setter 名称与生成规则一致。

逐项核对结果：

- 六个属性声明均存在。
- 六个 setter 调用均存在。
- 六个属性均在 UI 中被引用。
- 没有发现某一状态缺少 setter 或引用。

## 发现的问题

### P1：workflow 明细字段没有 UI 生成绑定

`WorkflowItemData` 和 `WorkflowSnapshot.items` 已经解析并保存在 `ConsoleSnapshot`，但 `ui.rs` 没有：

- `WorkflowRow` Slint struct
- `workflow-model` 属性
- `workflow` 明细 model 的 setter
- 对应的 `console.rs` 行模型转换

因此 `request_id`、歌曲标题、点歌人、来源、规则原因、最终状态和时间戳不会进入 Slint UI。当前弹幕事件页绑定的是 `DanmakuEventRow`，它来自 `danmaku.recentEvents`，并不是 `WorkflowSnapshot.items`。这意味着“原始弹幕 → 识别结果 → 规则命中 → 最终动作”的完整 workflow 明细尚未形成 UI 绑定链。

建议后续若要在弹幕事件页或独立 workflow 视图展示这些字段，新增稳定的 `WorkflowRow` 和 `workflow-model`，在 `apply_snapshot` 中设置，并把 workflow item 的稳定字段加入 `model_signature`。

### P2：workflow 总数和生成时间没有 UI 绑定

`total_count` 与 `generated_at` 已在 Rust 模型中解析，但没有对应的 `ConsoleWindow` 属性或 setter。当前 UI 只需要六个状态计数时这不影响现有显示。若页面需要展示“本次快照更新时间”或状态总数，需要补充属性和绑定。

### P2：`model_signature` 未覆盖 workflow

`model_signature` 会哈希队列、待处理、已唱、曲库、弹幕事件、统计和场次，但没有哈希 `snapshot.workflow`。对当前六个计数来说没有实际刷新缺陷，因为六个 setter 在签名判断外部无条件执行。对未来的 workflow 明细 model 来说，这是必须补上的刷新条件，否则明细内容变化但状态计数不变时不会重建行模型。

`ConsoleSnapshot::signal_signature` 同样没有 workflow 字段，但当前代码搜索未发现它参与 UI 刷新或 bridge observer 去重，因此目前没有证据表明它阻断了刷新。后续若恢复使用该签名，也应纳入 workflow 版本或生成时间。

## 验证

执行：

```text
cargo test -p zhouzhou-desktop-ui --lib
```

结果：

```text
32 passed; 0 failed
```

其中包含：

- `backend::tests::snapshot_exposes_event_derived_workflow_states`
- `model::tests::workflow_parser_preserves_all_states_and_derives_missing_counts`
- `console::tests::timer_ticks_do_not_rebuild_models_but_content_changes_do`

本次审查没有修改任何源码文件。工作区在审查开始前已经存在其他未提交改动，本报告未触碰这些改动。