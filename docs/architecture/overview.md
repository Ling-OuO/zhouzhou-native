# 舟粥电台原生工程架构总览

> 本文描述代码所遵循的模块边界和目标运行形态。它是工程文档，不代表所有模块
> 已经完成端到端接线、发行验收或性能验收。具体进度见
> [`../KNOWN_ISSUES.md`](../KNOWN_ISSUES.md) 与验收报告。

## 1. 目标与边界

原生版是面向 Windows 10/11 x64 的本地单用户应用。它保留四类外部兼容面：

1. OBS 浏览器源继续加载网页叠层和编辑器；
2. 既有本地 HTTP 路径、JSON 形状、SSE 事件和静态资源 URL 尽量保持兼容；
3. 原版 `server/data` 的配置、曲库、会话与布局可只读导入；
4. DyHub 作为可选外部采集组件，通过 Webhook 与状态 API 接入。

不在范围内的是：抖音底层抓取协议、音频播放或采集、OBS 二进制、直播伴侣、
公开云端账号体系，以及未经验证的跨平台支持。

## 2. 分层与依赖方向

```mermaid
flowchart TD
    App[app<br/>组合根与生命周期]
    UI[desktop-ui<br/>Slint 控制台]
    Server[overlay-server<br/>Axum HTTP / SSE]
    AppLayer[application<br/>用例与运行时]
    Domain[domain<br/>纯状态机与规则]
    Store[event-store<br/>SQLite / WAL]
    Config[configuration<br/>配置与迁移]
    Collector[danmaku-interface<br/>统一 Collector 契约]
    DyHub[dyhub-adapter<br/>可选兼容进程]
    OBS[obs-client<br/>OBS WebSocket]
    Windows[platform-windows<br/>Win32 / windows-rs]

    App --> UI
    App --> Server
    App --> Store
    App --> Config
    App --> Windows
    App --> DyHub
    App --> OBS
    UI --> AppLayer
    Server --> AppLayer
    Server --> Collector
    AppLayer --> Domain
    Store --> Domain
    Config --> Domain
    DyHub --> Collector
    DyHub --> Domain
```

依赖只能指向更内层或被组合根显式注入的端口。`domain` 不读时钟、文件、环境变量、
网络或系统随机数；`application` 通过 trait/接口接收持久化、随机数、Collector、
OBS 与窗口能力。这样领域行为可用确定性夹具回放，并能与上游 JavaScript
reducer 做差分测试。

### 2.1 各 crate 职责

| Crate | 职责 | 明确不属于它的事 |
| --- | --- | --- |
| `domain` | 事件折叠、动作校验与生成、撤销、盲盒、弹幕命令解析、自动开播条件、复盘格式 | 落盘、广播、启动进程 |
| `application` | 把动作、曲库、配置、备份、弹幕决策和会话恢复编排成运行时用例 | HTTP 解包、Win32、SQLite 细节 |
| `configuration` | 配置/曲库加载、原版数据检测、源哈希与备份、迁移后校验 | 用户业务状态机 |
| `event-store` | 会话、事件、设置、曲库、快照的 SQLite 持久化；迁移、WAL、完整性检查、备份 | 业务规则 |
| `danmaku-interface` | Collector 状态、统一事件模型、订阅/接收契约 | 抖音协议、网络实现 |
| `dyhub-adapter` | DyHub 已有契约的验签、归一化、探测和兼容传输 | 将 DyHub 源码或协议复制进主程序 |
| `obs-client` | OBS WebSocket 握手、请求、超时、场景/源状态与裁切贴合 | 捆绑 OBS 或驱动 OBS 推流内部实现 |
| `overlay-server` | 回环 HTTP/SSE、嵌入静态资源、输入边界和兼容响应 | 启动桌面窗口或直接访问系统托盘 |
| `platform-windows` | 单实例、全局热键、托盘、DPI、窗口置顶、DPAPI、开机自启等系统原语 | 业务状态与网络协议 |
| `desktop-ui` | Slint 视图、可观察模型、动作桥接和许可署名入口 | 直接把 SQLite/HTTP 细节写进视图 |
| `app` | 参数解析、数据迁移、装配、服务监听、热键生命周期、退出清理 | 可被库复用的纯业务逻辑 |

## 3. 核心数据流

### 3.1 动作与事件

```text
Slint / HTTP / 热键
  -> application 校验并调用 domain
  -> 返回若干业务事件
  -> event-store 在事务中按序追加（唯一约束 + 原子写）
  -> 更新派生状态并通过 SSE 广播完整视图
```

状态由事件回放获得，事件日志是业务真相源；`settings.json`、`library.json`
是可读导出/兼容文件，SQLite 中另有对应持久化副本。快照用于恢复加速，不替代
事件审计链。原版 JSONL 会话在迁移期被解析导入，原始文件进入受校验备份。

跨重启恢复、重复提交与崩溃恢复以会话内事件序号 `(session_id, seq)` 为幂等键。
业务动作取 409/等价错误时不得产生半截事件。

### 3.2 弹幕

```text
DyHub Webhook / 油猴入口 / 未来原生 Collector
  -> 验签与输入限额
  -> 归一化事件或兼容输入
  -> 去重、房间约束、软优先级、队列上限
  -> request_in / request_auto 事件
  -> 与手动动作走同一事件追加和 SSE 路径
```

`danmaku-interface` 是新增原生采集 SDK 的稳定插入点。`dyhub-adapter` 只翻译
现有 DyHub 输出。两者不得把原始平台报文泄漏到 `domain`。

### 3.3 OBS 叠层

Axum 提供嵌入或数据目录中的 HTML/CSS/JS 资源；OBS 浏览器源加载
`http://127.0.0.1:<port>/overlay`。`obs-client` 使用 OBS WebSocket 查询场景、
创建或更新固定名称的浏览器源，并把 1080×1920 设计坐标按当前画布缩放、裁切，
保留用户拖动的偏移。旧服务若不支持 OBS 时仍可提供 URL，由用户手动配置。

### 3.4 Windows 原生能力

`platform-windows` 用 `windows`/`windows-rs` 调用系统 API：

- 单实例与现有窗口激活；
- Per-Monitor V2 DPI；
- `RegisterHotKey` 全局快捷键；
- `Shell_NotifyIcon` 托盘；
- 窗口置顶与进程检测；
- DPAPI 凭据保护；
- 当前用户开机自启注册。

这些原语由 `app` 或后续桌面生命周期接管。开发/诊断脚本里的 PowerShell 仅用于
构建、打包与脱敏采集，不能成为主程序运行依赖。

## 4. 持久化

数据根默认是 `%LOCALAPPDATA%\ZhouzhouRadio`：

| 文件/目录 | 含义 |
| --- | --- |
| `events.db`，及 WAL/SHM 伴随文件 | 事件、会话、快照、设置/曲库副本 |
| `settings.json`、`settings.default.json` | 兼容可读配置；敏感字段不应进入诊断包 |
| `library.json` | 兼容可读曲库 |
| `sessions/`、`sessions/archive/` | 迁移保留或兼容导入的原始/导出 JSONL |
| `frames/` | 用户上传叠层边框，不进入公开发行包 |
| `backups/<migration-id>/` | 迁移前受哈希校验的原始备份与清单 |
| `.migration-v1.json` | 迁移完成标记、源指纹与产物清单 |
| `.running`、`app.log`、`hotkey-errors.log`、`crash-recovery.log` | 运行诊断与异常退出线索 |

SQLite 使用外键、WAL、`synchronous=FULL` 与显式事务；schema 版本前向迁移，
遇到比程序更新的数据库必须拒绝打开而不是猜测结构。备份/恢复先校验路径属于
预期数据根，不跟随越界路径。

## 5. 本地安全边界

- HTTP 默认绑定 `127.0.0.1`，不是局域网服务。
- 上传帧验证大小、扩展名、Base64 与文件魔数，限制写入范围。
- 静态文件请求做路径规范化与目录逃逸防护。
- 只有明确 `source=userscript` 的请求跳过 DyHub 适配分支，其余按兼容规则处理；
  DyHub 请求使用 HMAC-SHA256 常量时间比较。
- 诊断默认只输出白名单字段、文件存在性/大小/哈希与脱敏健康摘要，不复制
  设置、曲库、会话、OBS 密码或用户图片。
- 备份导入、外部歌单导入和内部服务都不是对公网安全边界；将来若增加远程访问，
  必须另做认证、TLS、CSRF/Origin 和速率限制设计。

## 6. 兼容策略与有意保留的行为

Phase 0 以固定上游提交的实际可执行行为为准。领域层通过差分夹具对齐原
JavaScript reducer 的数值、计时、撤销、自动通过回退、盲盒和场次语义。已知
上游缺陷不会被“顺手修正”：例如 `session_end` 的重复分支使实际实现不会在某条
路径设置 `locked=true`，兼容测试应记录真实结果，修正需单独 ADR 与显式迁移。

新增 Collector 事件使用版本化 schema，只允许向后兼容的可选字段扩展；删除字段、
改变枚举含义或修改空值语义都属于破坏性版本变化。旧 HTTP/SSE API 的弃用同样
需要兼容矩阵和迁移窗口，不能以原生重写为由静默改变。

## 7. 故障与恢复

- 启动发现未清理的 `.running` 时记录 crash-recovery 线索，再回放 SQLite 中
  已提交事件；未提交事务由 SQLite 回滚。
- 上次仍是活跃会话且满足原版“两小时内续接”规则时继续；否则归档并新建会话。
- 原版 JSONL 只在数据库尚无会话时导入，文件异常不会覆盖既有数据库。
- `/shutdown` 或 Ctrl+C 停止接收请求、通知热键线程、清理运行标记并 checkpoint。
- OBS 不可达、DyHub 未安装或 Collector 断开均是可恢复外部依赖故障，不应破坏
  本地事件和手动控制台操作。

## 8. 性能与验收口径

已实测的上游 Node 服务近空载基线见
[`../reports/phase0-perf-baseline.md`](../reports/phase0-perf-baseline.md)，它只代表
当时仅含本地服务与少量 SSE 客户端的场景。以下目标尚未因本项目完成而被验证：

- 主程序空闲 RSS ≤ 50 MB；
- 空闲 CPU ≤ 0.5%；
- 业务事件 P99 ≤ 5 ms；
- 连续稳定运行 168 小时。

正式验收必须在固定硬件、明确是否含 Slint 图形后端、连接数量、弹幕/动作速率、
数据库规模和 OBS 状态的条件下测量，并保留原始采样、构建哈希与失败样本。
