# 采集器接口 v1

| 项 | 内容 |
| --- | --- |
| 状态 | 初稿，待弹幕 SDK 组与原生化工组共同确认 |
| 契约版本 | `1.0` |
| 配套事件契约 | `docs/contracts/danmaku-event-v1.md` |
| 适用范围 | DyHub 兼容采集器、未来原生抖音 SDK 采集器、模拟回放采集器 |

## 1. 边界

采集层负责：

- 连接上游、鉴权、保活、重连和房间状态观测。
- 把上游数据归一化为 `DanmakuEvent v1`。
- 报告生命周期、连接状态、计数器和脱敏错误。
- 向有界事件通道投递事件并执行背压策略。

采集层不负责：

- 点歌指令解析、待确认队列、自动通过、去重和直播会话状态机。
- OBS、GUI、SQLite 或 Windows 系统集成。
- 把 DyHub JSON、抖音 Protobuf、页面 DOM 节点等私有类型暴露给业务核心。

业务核心只依赖本接口与统一事件契约。组合根可以依赖具体适配器；业务 crate 不得依赖 `dyhub-adapter` 或未来 `douyin-sdk`。

## 2. 公共类型

以下 Rust 类型为接口语义草案；字段名与 JSON 线上契约保持一致。时间均为 Unix 毫秒。

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
    RoomOffline,
    Reconnecting,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectorLifecycle {
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomTarget {
    pub platform: String,
    pub room_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectorStatus {
    pub collector_id: String,
    pub lifecycle: CollectorLifecycle,
    pub connection: ConnectionState,
    pub room_id: Option<String>,
    pub room_live: Option<bool>,
    pub room_started_at: Option<i64>,
    pub last_event_at: Option<i64>,
    pub last_error: Option<String>,
    pub events_received: u64,
    pub events_dropped: u64,
    pub started_at: Option<i64>,
}
```

字段语义：

| 字段 | 语义 |
| --- | --- |
| `collector_id` | 稳定、可记录的来源标识，例如 `dyhub`、`native-douyin`、`mock`。必须与事件归属及日志关联。 |
| `lifecycle` | 采集器控制面状态，独立于 `connection`。 |
| `connection` | 数据面连接状态，取值与统一事件 `connectionState` 一致。 |
| `room_id` | 当前目标房间；尚未绑定时为 `None`。 |
| `room_live` | `Some(true)` 已开播、`Some(false)` 已下播/未开播、`None` 未知。不得用猜测值填充。 |
| `room_started_at` | 平台给出的本场开播时间；未知为 `None`。 |
| `last_event_at` | 最近一次成功入队的有效事件时间；未知为 `None`。用于“房间安静”判断，不使用采集器启动时间冒充。 |
| `last_error` | 最近一次脱敏错误摘要，长度受限；禁止包含 Cookie、Token、密钥、原始签名或完整上游报文。 |
| `events_received` | 当前运行周期内解析成功并交给 `EventSink` 的有效事件数；被拒绝/忽略的输入不计入。 |
| `events_dropped` | 当前运行周期内因有界队列饱和等原因丢弃的有效事件数。 |
| `started_at` | 当前运行周期开始时间；停止后为 `None`。 |

计数器与 `last_event_at` 在每次成功进入 `Starting` 时清零；`stop` 后保留 `events_received` / `events_dropped` 供诊断，下一次 `start` 再清零。`status()` 必须返回一致快照，不得阻塞网络任务或等待慢消费者。

## 3. 主动采集器：`Collector`

适用于未来原生抖音 SDK、模拟回放器，以及需要统一监督外部 DyHub 生命周期的适配器。`EventSink` 在构造采集器时注入，以便 `start` 保持简单并允许替换实现。

```rust
#[async_trait::async_trait]
pub trait Collector: Send + Sync {
    fn id(&self) -> &str;

    async fn start(&mut self, room: RoomTarget) -> Result<(), CollectorError>;

    async fn stop(&mut self) -> Result<(), CollectorError>;

    fn status(&self) -> CollectorStatus;
}
```

实现约定：

- `start` 只允许从 `Stopped` 或 `Failed` 进入。先切到 `Starting`，校验配置并启动后台任务；成功切到 `Running`，失败切到 `Failed` 并写入脱敏 `last_error`。
- 已 `Running` 且目标相同，`start` 可幂等返回 `Ok(())`；目标不同必须先 `stop`。`Starting` / `Stopping` 时收到并发控制命令应返回明确错误，不得叠加后台任务。
- `stop` 必须取消网络、心跳和重连任务并等待其退出；建议设置有限超时（例如 5 秒），超时也必须保证不再投递事件。对 `Stopped` 调用 `stop` 是幂等空操作；对 `Failed` 调用后清理到 `Stopped`。
- 后台任务不可恢复地退出时，生命周期必须转为 `Failed`，`last_error` 记录原因，并通过状态变化通知 UI；不得停留在虚假的 `Running`。
- `Running` 内允许 `connection` 在 `Connecting`、`Connected`、`RoomOffline`、`Reconnecting`、`Error` 间切换，不必改变 `lifecycle`。网络断开时保持 `Running` 并进入重连，不触发业务 `live_ended`。
- `stop` 完成后 `lifecycle=Stopped`、`connection=Disconnected`、`started_at=None`。

### 3.1 生命周期状态机

```text
Stopped  --start--> Starting  --ok----> Running
Starting --stop---> Stopping  --done--> Stopped
Running  --stop---> Stopping  --fatal-> Failed
Starting --error--> Failed
Failed   --retry--> Starting
Failed   --cleanup-> Stopped
```

非法转换必须被拒绝，不得出现 `Stopped -> Running`、`Stopping -> Running` 或并发双 `start`。

## 4. 被动入口：`EventIngress`

适用于 DyHub Webhook 与油猴 HTTP POST 这类由外部推送的入口。HTTP 路由只负责读取有大小上限的原始请求并交给入口实现；签名校验、字段校验和归一化属于入口实现。

```rust
pub struct IngressRequest {
    pub headers: http::HeaderMap,
    pub raw_body: bytes::Bytes,
    pub received_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IngressOutcome {
    Accepted { emitted: usize, dropped: usize },
    Ignored { reason: String },
    Rejected { reason: String },
}

#[async_trait::async_trait]
pub trait EventIngress: Send + Sync {
    fn collector_id(&self) -> &str;

    async fn accept(
        &self,
        request: IngressRequest,
        sink: &EventSink,
    ) -> Result<IngressOutcome, CollectorError>;
}
```

约定：

- `raw_body` 必须保持原始字节，供 HMAC 校验；不得先解析 JSON 再重新序列化后验签。
- 被忽略的输入（例如 DyHub 的非 `chat` 类型、纯表情内容）返回 `Ignored`，不是协议错误。
- 验签失败、JSON 非法或缺少契约必填字段返回 `Rejected`；错误摘要可记录，但不得记录密钥或完整敏感报文。
- 入口不得直接修改业务状态、写事件日志或调用 GUI；它只产出 `DanmakuEvent` 并交给 `EventSink`。
- 旧 `/ingest/danmaku` 的响应兼容由 HTTP 兼容层负责；入口返回结构化 `IngressOutcome`，兼容层再投影旧字段。

## 5. 有界投递与背压

```rust
#[derive(Clone)]
pub struct EventSink {
    tx: tokio::sync::mpsc::Sender<DanmakuEvent>,
    metrics: std::sync::Arc<CollectorMetrics>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmitOutcome {
    Queued,
    Dropped,
}
```

`EventSink::emit(event)` 必须遵守：

1. 通道必须有界。v1 基线容量为 `1024` 条事件，可按实测配置，但不得设为无界。
2. 先调用 `try_send`；队列满时最多等待 `50 ms` 的 `send_timeout`。
3. 仍满则立即丢弃该事件，原子递增 `events_dropped`，返回 `Dropped`。不得阻塞网络读取循环、心跳或重连任务。
4. 丢弃日志必须限频（例如每个采集器每 10 秒最多一条），只记录计数与原因，避免日志放大。
5. 队列关闭意味着应用正在停止；投递返回 `Dropped`，采集器应停止，不得 panic。
6. 消费者不得在接收循环内执行阻塞 I/O 或 UI 绘制；持久化、业务状态机和 UI 通知按应用层节奏解耦。

背压丢弃属于可观测故障，必须进入 `CollectorStatus.events_dropped` 和诊断导出，不得静默忽略。不能通过把队列改成无界来消除告警。

## 6. 错误模型

```rust
#[derive(Debug, thiserror::Error)]
pub enum CollectorError {
    #[error("collector not configured: {0}")]
    NotConfigured(String),
    #[error("room not found: {0}")]
    RoomNotFound(String),
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("operation timed out")]
    Timeout,
    #[error("collector is stopped")]
    Stopped,
}
```

错误分类与重试：

| 错误 | 典型原因 | 建议行为 |
| --- | --- | --- |
| `NotConfigured` | 缺少房间号、密钥或依赖组件 | 不重试；提示用户补全配置。 |
| `RoomNotFound` | 房间号无效或暂不可见 | 有限退避；提示核对房间号。 |
| `AuthFailed` | 登录态/密钥失效 | 不自动高频重试；提示重新认证或更新配置。 |
| `Network` | DNS、连接被拒绝、传输中断 | 指数退避重连，保持采集器 `Running`（启动阶段除外）。 |
| `Protocol` | 不兼容版本、解码失败、未知必需结构 | 限次重试后进入 `Failed`；提示升级或采集器缺陷。 |
| `Timeout` | 请求、握手或停止超时 | 可重试；`stop` 超时也必须确保任务取消。 |
| `Stopped` | 操作因主动停止而取消 | 正常结束路径，不计为故障。 |

所有 `String` 载荷必须脱敏并限制长度。`CollectorError` 不得携带完整 DyHub JSON、Cookie、Token、原始签名或用户隐私字段。

## 7. 状态展示映射

桌面控制台、健康检查和 OBS 诊断只消费 `CollectorStatus`，不直接轮询 DyHub 私有 API。

| 生命周期 / 连接状态 | UI 文案建议 | 语义 |
| --- | --- | --- |
| `Stopped` | 未运行 | 采集器未启动或已停止。 |
| `Failed` | 采集器异常 + `last_error` | 启动失败或后台任务不可恢复退出。 |
| `Starting` | 启动中 | 正在初始化。 |
| `Stopping` | 停止中 | 正在取消任务。 |
| `Running` + `Connecting` | 连接中 | 正在建立连接。 |
| `Running` + `Disconnected` | 未连接 | 已运行但尚未连接。 |
| `Running` + `RoomOffline` | 房间未开播 | 上游可达但房间离线。 |
| `Running` + `Reconnecting` | 重连中 + 最近错误 | 网络或上游中断后的恢复阶段。 |
| `Running` + `Error` | 连接出错 + `last_error` | 连接层错误。 |
| `Running` + `Connected`，`last_event_at` 距今 `> 90 s` 或为空 | 已连接 · 房间安静 | 通道正常但近期无有效事件。 |
| `Running` + `Connected`，`last_event_at` 距今 `<= 90 s` | 正在接收 | 最近有有效事件入队。 |

旧 Dock 的 `reachable=false` 对应“未运行”；`not-connected` 对应“未连接”；`closed` 对应“房间未开播”；`error` 对应“连接出错”；`live` 且超过 90 秒无到达对应“房间安静”。`last_event_at` 只应在有效事件入队后更新，不能用验签失败的请求刷新。

## 8. DyHub 与原生 SDK 的替换边界

- **DyHub 兼容模式**：`DyHubCollector` 负责外部 DyHub 探测、状态与生命周期（必要时由应用监督子进程），`DyHubWebhookIngress` 负责 Webhook 验签和归一化；两者共享 `collector_id = "dyhub"`。业务核心不知道 DyHub 的 `/api/rooms`、`progress.step` 或 `stats.msgCount`。
- **原生抖音 SDK 模式**：SDK 采集器实现 `Collector`，内部完成房间解析、认证签名、WebSocket、Protobuf、心跳、ACK 与重连，只通过 `EventSink` 输出统一事件。业务核心不依赖 SDK 类型。
- **模拟回放模式**：`FixtureReplayCollector` 实现 `Collector`，按固定 fixtures 回放，`collector_id = "mock"`，并在 UI/日志显示“模拟数据”。模拟事件不得伪装为真实直播事件写入正式数据目录；测试需显式启用隔离存储。
- 配置选择具体采集器实现；组合根是唯一知道所有适配器类型的位置。迁移期若同时启用 DyHub 与原生采集器，必须明确标为验证模式并依赖业务去重，不得作为默认生产拓扑。
- 替换采集器不得改变 `DanmakuEvent` 语义、业务状态机、OBS 协议或持久化事件格式。

## 9. 验收要求

接口实现至少需要覆盖以下测试：

1. 生命周期状态机：合法转换、非法转换、重复 `start`、`stop` 幂等、启动失败、后台致命退出、停止超时。
2. 背压：队列满时 `try_send` 立即返回、等待不超过 50 ms、丢弃计数递增、读取循环不被阻塞、日志限频。
3. 事件映射：`valid/` fixtures 全部可反序列化为 `DanmakuEvent` 并通过 schema；`invalid/` 全部被拒绝。
4. 未知字段与未知事件类型：解析成功且业务安全忽略。
5. 状态映射：DyHub 五种状态及未知状态映射符合契约；`Connected` 安静超过 90 秒显示“房间安静”。
6. 故障语义：断网、心跳超时、探针失败不产生 `live_ended`，不错误关闭直播会话。
7. 替换性：编译期测试业务 crate 不依赖具体适配器；通过配置可在 DyHub、原生 SDK、mock 三种实现间切换。
8. 脱敏：错误、日志、诊断包中不出现密钥、Cookie、Token、原始签名或未脱敏真实用户数据。

## 10. 版本治理

本接口与 `danmaku-event-v1.md` 同属共享契约。`1.x` 可新增可选方法（提供默认实现）、状态字段或事件类型；修改 `Collector` / `EventIngress` 既有方法语义、删除枚举值或改变错误重试语义必须升级主版本。任何变更需先更新契约与 fixtures，再同步双方实现。
