# Performance Audit

审查范围限定为以下路径

- crates/desktop-ui/src/console.rs
- crates/desktop-ui/src/backend.rs
- crates/desktop-ui/src/model.rs
- crates/application/src/lib.rs
- crates/desktop-ui/src/bridge.rs
- crates/desktop-ui/src/ui.rs

本报告是静态代码审查，未做基准压测。此次只创建本报告文件，没有修改源码。

## 结论摘要

存在明显的重复计算和高频重建风险，主要有四类

1. snapshot_at 在一次快照内对当前事件执行了两次 state() 折叠和两次 workflow 重放。
2. 每次快照还会独立计算统计、场次摘要、视图和 UI 适配数据，多个计算都重复遍历事件或场次历史。
3. 变更通知触发的刷新会对全量快照做 model_signature 哈希扫描。只要签名变化，就一次性重建所有 Slint 列表模型。
4. 本地命令成功后会立即刷新，同时运行时变更通知又排队一次刷新，存在同一动作产生两次快照和两次适配的情况。

标准 ConsoleBackend 当前注册了 observe，所以 16ms 轮询分支通常不会启用。ConsoleBridge 允许 observe 返回 None，该 fallback 仍然存在 16ms 一次完整快照的高风险。

## 证据与影响

### P0/P1：view 和 workflow_status 重复折叠当前事件

调用链如下

- crates/desktop-ui/src/backend.rs:278-300
  - snapshot_at 在同一个 read_runtime 闭包中调用 runtime.view(now_ms)
  - 随后再次调用 runtime.workflow_status(now_ms)
- crates/application/src/lib.rs:980-983
  - workflow_status 先执行 self.state()
  - 再执行 workflow_snapshot_from_events(&self.events, &state, now)
- crates/application/src/lib.rs:985-989
  - view 也执行 self.state()
  - 又执行 workflow_snapshot_from_events(&self.events, &state, now)

因此一次 snapshot_at 至少有以下重复工作

- self.state() 对当前事件流执行两次 fold
- workflow_snapshot_from_events 对当前事件流执行两次重放
- 第一次 workflow 结果被序列化到 view 的 JSON，然后在 build_snapshot 中解析
- 第二次 workflow 结果再次序列化为 JSON，然后在 parse_workflow 中解析

workflow_snapshot_from_events 位于 crates/application/src/lib.rs:352-643，对事件流逐条处理，并且在多个状态转换中对已构建的 items 使用线性查找。事件量增长后，这部分成本会显著放大。每次弹幕或控制动作触发 changed 时，重复计算会直接发生在 UI 刷新路径上。

建议

- 让 snapshot_at 只取得一次状态和一次 workflow 快照，再把结构化结果传入视图构建和 UI 解析。
- 更理想的方案是给控制台建立专用的结构化 read model，避免 Value -> JSON -> Value -> typed model 往返。
- 若暂时保留 JSON 接口，至少让 view 接受已计算的 State 和 WorkflowSnapshot，或让 snapshot_at 只从 view 读取 workflow，避免再次调用 workflow_status。
- 对事件重放增加按事件序号或变更版本缓存。now 变化只影响当前播放状态和生成时间，不能成为每次重新重放全部历史事件的理由。

### P1：每次快照组合了多组全量事件/历史计算

ConsoleBackend::snapshot_at 在 crates/desktop-ui/src/backend.rs:278-300 一次持有 runtime 异步锁，并依次执行

- runtime.statistics(now_ms)
- runtime.managed_sessions(now_ms)
- runtime.view(now_ms)
- runtime.workflow_status(now_ms)

其中

- CoreRuntime::statistics 位于 crates/application/src/lib.rs:1101-1121，会加载历史场次、构建曲库标题列表，并调用 compute_statistics
- CoreRuntime::managed_sessions 位于 crates/application/src/lib.rs:1206-1211，内部经过 session_entries
- session_entries 位于 crates/application/src/lib.rs:1142-1204，会读取场次记录、为每个场次重新 summarize，并为当前场次克隆事件
- CoreRuntime::view 位于 crates/application/src/lib.rs:985-1015，会重新折叠当前事件、计算 timers、重放 workflow，并序列化完整 state
- workflow_status 又再次执行 state 折叠和 workflow 重放

这意味着一次刷新可能同时触发当前事件流的多次扫描、历史场次的多次扫描以及全量统计计算。所有工作都在 read_runtime 的 runtime 锁内执行，见 crates/desktop-ui/src/backend.rs:699-705。事件流较大或历史场次较多时，UI 事件循环调用 snapshot 可能长时间等待 runtime 锁，也会延迟其他 runtime 操作。

建议

- 将刷新拆成不同频率的数据层。连接/当前播放状态可以高频读取，统计和场次历史只在事件版本、场次变化或进入对应页面时重新计算。
- 将 statistics、managed_sessions、workflow 的派生结果按事件序号或 runtime revision 缓存。
- 避免在锁内做多次 JSON 序列化和大型 Vec 克隆。先在锁内生成一个一致的只读快照，之后在锁外做格式化和 UI row 构建。
- 对全量历史统计使用显式失效条件，而不是每次控制台刷新都重新计算。

### P1：变更通知会重复执行同一动作的刷新

crates/desktop-ui/src/console.rs:600-610 中，execute 在 bridge.dispatch 成功后立即调用 refresh_window。

同时，标准桥接的 runtime 变更通知路径如下

- crates/desktop-ui/src/bridge.rs:103-110 订阅 runtime.changes()
- runtime 每次变更会通过 CoreRuntime::push 发送 watch 通知，见 crates/application/src/lib.rs:1088-1092
- ConsoleApp::new 的 observer 回调在 crates/desktop-ui/src/console.rs:110-129 中把刷新任务放入 UI 事件循环

因此本地命令成功后，常见顺序是

1. dispatch 修改 runtime 并发出 changed
2. execute 立即执行一次 refresh_window
3. observer 已经排队的 UI 任务稍后再次执行 refresh_window

queued 只合并 observer 自己的通知任务，不能消除 execute 的手动刷新，因为手动刷新没有共享同一个 pending 状态。这样会对一次操作重复获取 snapshot、重复计算签名，并可能重复重建列表模型。

建议

- 统一刷新所有权。成功命令只更新 notice，等待 runtime change observer 刷新。
- 如果命令必须立即反馈，则使用一次可复用的 snapshot 结果，并让 observer 消费同一版本，而不是再次读取 runtime。
- 引入单调递增的 runtime revision，UI 记录已应用版本。已应用的通知直接丢弃，避免手动刷新和通知刷新重复工作。

### P1：model_signature 每次刷新都会扫描所有列表内容

crates/desktop-ui/src/console.rs:766-778 先计算 model_signature(snapshot)，签名变化后一次性重建

- queue
- pending
- sung
- library
- danmaku events
- 三个 statistics 列表
- sessions

model_signature 位于 crates/desktop-ui/src/console.rs:1068-1180。它会逐项哈希当前歌曲、队列、待审核、已唱、曲库、弹幕事件、统计排行和所有场次。

即使签名没有变化，每一次 snapshot 仍然要完整扫描这些 Vec。对于高频弹幕、较大的本地曲库或较多场次历史，这个成本与 UI 当前页面无关，因为所有列表都参与签名。

当签名变化时，crates/desktop-ui/src/console.rs:768-776 会全部调用 row builder，并对每个列表创建新的 VecModel。这会造成

- 单条弹幕变化也可能重建曲库、统计和场次列表
- 单条点歌变化也可能重建所有统计列表
- UI 只显示其中一个页面时，隐藏页面的列表也被重建
- Slint 端收到多个 model property 更新，可能触发多个依赖区域重新求值

建议

- 将模型拆成独立 revision 或独立签名。队列、待审核、弹幕、统计、场次、曲库分别判断是否变化。
- 仅为发生变化的模型替换 ModelRc。
- 对真正高频的列表使用持久 VecModel，按 diff 做 insert/remove/set，而不是每次替换整个模型。
- 曲库和历史场次可以使用独立的惰性刷新，在进入页面、执行相关命令或对应 revision 变化时更新。
- 若保留哈希策略，应先使用每个数据域的 revision、长度和最后事件序号做快速判断，再在必要时哈希内容。

### P1：force_forms 会强制重建所有列表模型

apply_snapshot 的条件位于 crates/desktop-ui/src/console.rs:766-778

    if force_forms || ui.get_model_signature() != signature {
        // 替换全部列表模型
    }

force_forms 的语义名称看起来只与表单有关，但它同时控制队列、待审核、已唱、曲库、弹幕、统计和场次模型。初始刷新以及公开的 ConsoleApp::refresh 都会传入 true，因此即使列表内容没有变化，也会全量创建所有 VecModel。

建议

- 将 force_forms 拆成 force_settings 和 force_models，默认刷新只强制表单同步。
- 对手动刷新也先比较 revision/signature，只有用户明确要求重建模型时才替换列表。
- 更改参数名，避免未来调用方误以为它不会影响列表模型。

### P1：签名遗漏 QueueRow.editable，可能导致列表模型陈旧

queue_rows 在 crates/desktop-ui/src/console.rs:819-837 把 QueueItemData.editable 写入 QueueRow.editable。

QueueItemData.editable 的计算位于 crates/desktop-ui/src/model.rs:918-939。盲盒条目会依据是否存在非空 title 决定是否可以改名。

但是 model_signature 在 crates/desktop-ui/src/console.rs:1090-1100 哈希了队列的 id、index、title、meta、detail、position、current、can_move_up 和 can_move_down，没有哈希 editable。

如果某次状态变化只改变了盲盒的可编辑性，签名可能保持不变，旧的 QueueRow.editable 会继续留在 Slint 模型中。UI 中 crates/desktop-ui/src/ui.rs:1068-1075 直接使用 row.editable 控制“改名”按钮显示，因此可能出现按钮未及时出现或未及时隐藏。

当前盲盒揭晓通常也会改变 title，所以很多情况下会顺带改变签名，但这是间接保证，不能替代字段覆盖。签名应覆盖每个 row builder 实际读取的字段，或者改成对 row DTO 做稳定版本比较。

建议

- 至少把 item.editable 加入签名。
- 建立“row builder 读取字段”和“签名字段”的测试，避免新增 UI 字段时遗漏。
- 更稳妥的做法是先构造 row DTO，再比较 DTO 的字段或使用域 revision。

### P2：列表模型本身是全量重建，而不是增量更新

所有 row builder 都使用 iter().map(...).collect::<Vec<_>>() 后创建新的 ModelRc<VecModel>，例如

- queue_rows，crates/desktop-ui/src/console.rs:819-837
- pending_rows，crates/desktop-ui/src/console.rs:839-855
- sung_rows，crates/desktop-ui/src/console.rs:857-869
- library_rows，crates/desktop-ui/src/console.rs:871-885
- danmaku_event_rows，crates/desktop-ui/src/console.rs:887-900
- statistics rows，crates/desktop-ui/src/console.rs:907-956
- session_rows，crates/desktop-ui/src/console.rs:969-1017

这对小列表是可接受的，但当前刷新策略会把它们绑定为一个全局模型更新单元。高频事件到达时，任何一个列表变化都可能触发所有 row builder。

建议

- 为高频弹幕和点歌队列保留长生命周期模型，使用最小 diff。
- 对曲库、统计和场次列表做分页、上限或按页加载。当前代码在签名和 row builder 中都按完整 Vec 处理。
- 明确每个列表的最大可见条数和历史保留策略。UI 文案写着“最近 100 条”，但 danmaku_event_rows 只做反转，没有在 UI 适配层限制数量，实际是否为 100 取决于上游 recentEvents。

### P2：无 observer 时 16ms 轮询完整 snapshot

crates/desktop-ui/src/console.rs:157-187 启动 16ms repeated timer，并在 poll 为 true 时调用 refresh_window。

poll 来自 observer.is_none()，而 ConsoleBridge 默认实现确实返回 None，见 crates/desktop-ui/src/bridge.rs:39-41。因此任何没有实现 observe 的桥接都会约 62.5 次/秒执行完整 snapshot。

完整 snapshot 包含前述状态折叠、workflow 重放、统计、场次历史和 JSON 解析。这个 fallback 对自定义 bridge、测试 bridge 或未来替换实现都很危险，也会造成不必要的 runtime 锁竞争。

标准 ConsoleBackend 实现了 observer，见 crates/desktop-ui/src/bridge.rs:59-110，所以当前主路径通常不会命中该 fallback。高频风险仍然应当修正，因为默认 trait 行为会把性能要求转嫁给所有实现。

建议

- 将轮询周期至少拆为轻量时钟刷新和低频状态兜底刷新。
- 无 observer 时使用较低频率，例如 250–1000ms，并在用户执行命令后立即刷新一次。
- 更优先地要求 bridge 提供 revision/observe 能力，避免以完整快照作为时钟 tick。
- paint_clock 已经在 console.rs:82-103 独立更新计时文本，可以继续让 16ms timer 只负责时钟和托盘消息，不要在每 tick 读取 runtime。

## 不属于明显重复计算的问题

以下行为在当前代码中已有一定控制，不应误判为高风险重复刷新

- observer 回调使用 AtomicBool queued 合并 burst，见 crates/desktop-ui/src/console.rs:110-129。它可以合并连续通知任务，但无法合并手动刷新，也无法减少一次已开始的 snapshot。
- apply_snapshot 在非强制刷新时使用 model_signature，因此稳定快照不会每次都替换所有 Slint models。这能降低 UI model churn，但签名本身仍然每次全量扫描。
- 计时文本通过 paint_clock 局部更新，见 crates/desktop-ui/src/console.rs:82-103，没有因为计时变化而重建列表模型。
- parse_workflow 在存在计数时不会重新从 items 统计各状态数量，见 crates/desktop-ui/src/model.rs:644-675。这部分不是主要热点，主要成本仍在上游 workflow 重放和 JSON 往返。

## 建议的修复优先级

### 第一阶段

1. 消除 runtime.view 与 runtime.workflow_status 的重复 state/workflow 计算。
2. 统一命令刷新和 observer 刷新的所有权，消除本地命令双刷新。
3. 把 model_signature 拆成按数据域的 revision/signature，并补上 editable 字段。

### 第二阶段

4. 缓存 workflow、统计和场次派生结果，使用事件序号或 runtime revision 失效。
5. 将统计和历史场次从高频快照移出，按页面或数据版本懒加载。
6. 将 force_forms 与列表模型刷新解耦。

### 第三阶段

7. 对 queue、pending、danmaku 使用持久模型和最小 diff。
8. 为曲库、统计和场次增加分页或明确的数量上限。
9. 降低无 observer fallback 的轮询频率，并确保 fallback 不执行完整 snapshot。

## 验证建议

修复后应至少增加以下测试或测量

- 一个 snapshot_at 只调用一次 state fold 和一次 workflow 重放。
- 一次本地 command 只产生一个已应用 runtime revision。
- 盲盒 editable 改变时 queue model 必须更新。
- 只增加一条弹幕时，曲库、统计和场次模型不应被替换。
- 无 observer bridge 在 1 秒内不应执行 60 次以上完整 snapshot。
- 使用不同规模的事件流、曲库和场次历史记录 snapshot 延迟，至少覆盖 100、1,000 和 10,000 条事件。
