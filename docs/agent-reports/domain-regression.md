# Domain regression review

## 审查范围

本次只审查以下领域文件，未修改源码：

- `crates/domain/src/reducer.rs`
- `crates/domain/src/danmaku.rs`
- `crates/domain/src/state.rs`

审查口径是点歌生命周期：弹幕输入 → 识别 → 规则核查 → 待处理/自动通过 → 入队 → 播放 → 完成、跳过或拒绝 → 撤销与场次回放。

## 测试结果

执行命令：

```text
cargo test -p zhouzhou-domain
```

结果：

- 单元测试：44 passed，0 failed，0 ignored，0 measured，0 filtered out
- 集成差分测试：1 passed，0 failed，0 ignored
- Doc-tests：0 passed，0 failed，0 ignored
- 总计：45 passed，0 failed，0 skipped/ignored

与本审查直接相关的现有测试包括：

- `danmaku::tests::parses_song_and_blindbox_commands`
- `danmaku::tests::routes_fan_club_request_as_auto`
- `danmaku::tests::duplicate_is_suppressed_for_three_seconds`
- `reducer::tests::request_auto_undo_returns_to_pending`
- `reducer::tests::full_song_flow_tracks_timers_and_history`
- `reducer::tests::end_session_keeps_pinned_original_unlock_quirk`
- `reducer::tests::f1_auto_starts_stream_and_song`
- `reducer::tests::undo_scans_only_before_previous_undo`
- `rust_reducer_matches_pinned_javascript_baseline`

`state.rs` 没有直接的 `#[test]`。它主要通过 reducer 和差分 fixture 间接覆盖序列化及状态字段。测试通过表示 Rust 当前行为与固定 JavaScript baseline 一致，不能单独证明产品生命周期语义完整。

## 生命周期覆盖结论

| 环节 | 当前覆盖 | 结论 |
| --- | --- | --- |
| 指令识别 | 歌曲、盲盒、短指令、基础空白处理 | 基础覆盖，有边界缺口 |
| 规则核查 | 自动通过、3 秒去重、基础请求路由 | 主路径覆盖，组合规则缺口较多 |
| 待处理 | `request_in`、approve/reject 的 reducer 主路径 | 有主路径，缺少拒绝原因和最终动作历史 |
| 自动通过 | `request_auto` 直接入队 | 有主路径和一次撤销回退测试 |
| 入队 | 手动加歌、审核通过、自动通过 | 有主路径，缺少请求与队列条目的持久关联 |
| 播放 | 开始、休息、完成、重唱、计时 | 有基础流程覆盖 |
| 跳过 | 有事件应用逻辑和盲盒放回逻辑 | 缺少历史状态保留，缺少事件目标校验 |
| 失败 | 没有领域状态或失败事件 | 未覆盖，当前模型无法表达完整失败生命周期 |
| 撤销 | 自动通过回待处理、连续撤销扫描的基础行为 | 主路径覆盖，动作组合和外部持久化语义缺口明显 |
| 场次 | 开始、结束计时冻结、部分恢复 fixture | `session_new`、结束后路由锁定、跨场边界未充分覆盖 |

## 高风险语义问题

### 1. 失败和跳过没有一等状态，无法支持完整队列生命周期

`State` 只有 `pending`、`queue`、`current` 和 `sung`，`Item` 也没有最终动作、失败原因、跳过原因或请求关联字段。以下事件会直接丢弃业务对象：

- `request_reject` 从 `pending` 删除
- `queue_remove` 从 `queue` 删除
- `song_skip` 从 `queue` 删除并减少 `N`

事件日志仍能看到原始事件，但折叠后的状态无法回答某首歌是被拒绝、主播移除、播放失败还是主动跳过。若 UI 需要“待处理、已接受、播放中、已完成、失败、跳过”六种状态，当前 domain 快照无法可靠提供后四种中的失败和跳过历史，也不能显示原因或动作来源。

这属于产品验收阻断项，不能通过 UI 把被删除条目安全地推断成失败或跳过。

### 2. `song_start`、`song_finish`、`song_skip` 忽略事件中的 `itemId`

`apply_event` 在这三个播放事件中都根据 `state.current` 或队列头操作，没有校验 payload 的 `itemId`。因此在事件延迟、重放顺序异常或并发动作下，针对旧歌曲的事件可能作用到新的队列头：

- 旧歌曲的 `song_finish` 可能完成当前新歌曲
- 旧歌曲的 `song_skip` 可能移除当前新歌曲
- `song_start` 可能开始错误的当前项

动作生成层会写入 `itemId`，但 reducer 没有使用它。当前测试使用正常顺序，无法暴露这个风险。

### 3. 非法或不完整的完成/跳过事件没有失败结果

`song_finish` 在存在 `current` 时就会写入 `sung`，即使当前状态是 `idle`、没有有效的 `song_start` 或 payload 的 `itemId` 不匹配。此时可能产生 `started_at: null` 和 `ms: 0` 的已唱记录。

`song_skip` 也只检查是否有当前项。若外部事件在 `singing` 或 `break` 状态下直接到达，它会移除当前项，却不会归档已唱片段。`break` 状态下移除或跳过当前项还可能留下 `break_state.started_at`，使 `breakMs` 继续增长，即使状态已经回到 `idle`。

动作层的 F5 会避免部分非法组合，但事件日志可以由其他入口写入，事件 reducer 仍缺少保护和可观察的失败动作。

### 4. `N` 的计数语义存在产品风险

`state.rs` 与 reducer 相关注释把 `N` 描述成累计入队数，但 `queue_remove` 和 `song_skip` 都会让 `N` 减一。当前测试也锁定了“移除/跳过会减少 N”的实际行为。

如果统计页把 `N` 当成“本场总点歌/总通过数”，移除或跳过会造成历史数量回退。需要明确它是当前有效队列计数，还是不可递减的本场累计计数，并在领域字段或统计层使用不同名称。

## 撤销语义风险

### 已验证的行为

- 被撤销的 `request_auto` 会改以 `request_in` 回放，因此自动通过请求回到 `pending`
- 撤销普通事件会在 fold 时跳过目标事件
- `F4` 会从日志末尾向前找未撤销的可撤销事件
- `undoLevels` 会限制连续撤销数量

### 未覆盖或存在风险的行为

1. `fold` 预扫描全部 `undo.targetSeq`。后续日志中的 undo 会影响较早事件，且不校验目标是否存在、是否在此前发生或是否指向另一个 undo。恶意或损坏日志可能产生不可直观解释的状态。
2. 撤销不是反向补偿事件，而是重新折叠整段日志。撤销 `song_start`、`song_finish`、`song_skip` 后，如果后续事件依赖被撤销对象，结果可能出现零时长已唱记录、错误当前项或队列顺序与主播操作不一致。现有测试没有覆盖依赖事件组合。
3. `UNDOABLE` 包含 `settings_update`。撤销只会影响内存折叠结果，不能回滚已经写入磁盘的设置。自动通过开关、队列上限等规则可能出现 UI 状态和持久设置不一致。
4. `request_reject`、`request_approve`、`queue_remove` 等事件只有成功时才有业务效果，但事件本身没有 success/failure 结果。对不存在的 request 或 item 写入事件后，日志看似执行过，状态却没有变化。
5. 目前只有一次自动通过撤销测试和一次带历史 undo 的扫描测试，没有覆盖连续撤销 2/3 次、撤销 approve/reject/finish/skip、撤销设置以及撤销后再执行动作的组合。

## 自动通过与规则核查风险

### 1. 队列上限不会阻止自动通过

`danmaku.rs` 只将 `queueMax` 结果写入普通 `request_in.full`。自动通过走 `request_auto`，随后 reducer 立即进入队列，`full` 被固定为 `false`。因此当队列已达到 `queueMax` 时，符合等级的观众仍会直接入队。

这与当前固定 baseline 一致，且现有数据格式文档把 `queueMax` 描述为“标记满队列，不直接拒绝”。如果产品规则中的“队列上限”应对所有请求生效，这会绕过上限。需要在产品语义上明确“自动通过豁免”还是“自动通过也受限”。

### 2. “仅粉丝团”实际只检查等级，不检查徽章身份

`autoApproveFanClubOnly` 开启时，代码要求 `badge.level > 0`，没有检查 `badge.name` 是否表示粉丝团。任何带有正等级的 badge 都可能自动通过。若上游 badge 类型包含其他等级体系，这会放宽规则。

### 3. 自动通过会丢失重复标记

重复歌策略在路由阶段可能给 payload 写入 `dup: true`。但自动通过进入 `parse_request_payload(..., auto = true)` 后，`Request.dup` 被强制设为 `None`。因此同一条请求的事件 payload 可能有重复标记，折叠状态却没有，UI 无法稳定解释自动通过为何属于重复请求。

### 4. 已配置房间但输入缺少 room id 时仍然接受

房间校验只在配置了 allowed room、且输入同时带有 room id 且不匹配时拒绝。输入缺少 room id 会继续路由。当前行为与 pinned JavaScript baseline 一致，但如果直播连接要求严格房间隔离，缺失 room id 应被单独视为不可验证，而不是放行。

### 5. 规则组合和并发边界缺少测试

未覆盖以下组合：

- `queueMax` 已满 + 自动通过
- 自动通过开关关闭 + 粉丝团限制同时开启
- `duplicatePolicy=notify` + 自动通过
- `perUserQueueMax` 与空昵称、截断昵称、同一观众 pending/queue 混合
- 配置房间但缺少或非字符串 room id
- 非有限 badge level、异常阈值和缺失设置对象

## 测试缺口清单

当前没有失败或 ignored 测试，但以下内容是“通过数”无法说明的覆盖缺口：

- `state.rs` 没有独立状态不变量测试
- 没有失败/跳过历史的回放测试
- 没有验证 `itemId` 与当前项一致性的测试
- 没有验证 `song_finish` 在 idle、break、无 start 时的行为
- 没有验证 break 中移除或跳过当前项后的计时状态
- 没有验证 `session_new` 是否应清空旧队列、pending、sung、locked
- 没有验证 `session_end` 后 `locked` 的产品意图
- 没有验证结束场次上 approve、reject、add、F1 的行为边界
- 没有覆盖多级撤销及撤销后续依赖事件
- 没有覆盖设置撤销与磁盘持久化的一致性
- 没有覆盖规则组合和并发到达顺序

## 建议的后续验收用例

1. 构造 `queue_add(A) -> queue_add(B) -> song_start(A) -> song_finish(A)`，再把 finish payload 改成旧 item id，确认 reducer 不会完成 B。
2. 分别验证 `song_skip`、`queue_remove`、`request_reject` 后，历史条目是否仍能被 UI 查询并显示最终动作和原因。
3. 验证 `song_finish` 在无 `song_start`、错误 item id、break 中的结果，明确是拒绝事件还是记录失败动作。
4. 验证队列满时普通请求和自动通过请求的预期差异，并把规则写成测试。
5. 验证 `autoApproveFanClubOnly` 对不同 badge name 和 level 的矩阵。
6. 验证自动通过重复请求是否保留 `dup` 标记。
7. 验证撤销 request、approve、reject、finish、skip、settings_update 的回放结果与持久层状态。
8. 为失败、跳过、拒绝、移除分别定义可持久化的最终动作模型，再让 UI 使用该模型，而不是从当前队列反推。

## 总结

本次领域测试没有失败，也没有跳过测试。Rust reducer 与 pinned JavaScript baseline 的基础回放一致，自动通过回退、基本播放计时和基础撤销路径均有覆盖。

主要回归风险来自生命周期信息丢失和事件目标缺乏校验。当前状态快照能表达“还在待处理、队列中、正在播放、已经唱完”，无法可靠表达“失败、跳过、拒绝、移除”的最终结果。自动通过的队列上限、粉丝团识别和重复标记也需要产品确认。以上问题不应通过前端猜测修复，应该在事件契约和领域状态模型中明确后再补测试。