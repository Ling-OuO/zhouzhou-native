# ADR-0001：Rust 原生模块化单体与 Windows 边界

- 状态：已接受，实施中
- 日期：2026-12-29
- 适用范围：Windows 10/11 x64 主应用

## 背景

原项目以 Node 本地 HTTP 服务、浏览器控制台、AutoHotkey 和 PowerShell 补丁共同
完成控制与系统集成。继续叠加浏览器/脚本包装无法从根本上减少启动链、进程
编排、故障点和视觉割裂。目标要求主控制网络、状态、界面与系统能力均由
Rust 原生承载，同时保留已有 OBS 叠层编辑器和兼容面。

## 决策

采用 Rust 2021 edition 的模块化单体工作区，由 `app` 作为唯一组合根。领域逻辑
放在无 I/O 的 `domain`，应用用例位于 `application`，技术适配放在
`configuration`、`event-store`、`overlay-server`、`platform-windows`、
`desktop-ui` 等 crate。Axum/Tokio 提供回环 HTTP、SSE 与异步任务，
`windows` crate 直接调用 Win32 API。

明确保留 HTML/CSS/JS 的 OBS 浏览器源和编辑器；它们是 OBS 内的发布载体，不是
桌面应用外壳。主程序不启动或依赖 Node、AHK、PowerShell、CMD、Electron 或
WebView2。

## 结果

优点：

- 依赖方向可检查，业务规则可不启动网络/数据库独立测试；
- 事件、迁移和外部采集边界清楚，能逐步替换 DyHub 等外部组件；
- 原生窗口、托盘、热键、凭据和文件操作不依赖脚本解释器。

代价与约束：

- 必须自行维护 Windows 构建链、安装/签名/升级和可访问性；
- Slint 与 Win32 的 UI 线程、异步运行时、热键/托盘消息循环需要明确生命周期，
  不能让业务状态散落在窗口回调；
- `app` 中的同步系统原语与 Tokio 任务之间需用窄接口和关闭信号协调，避免阻塞
  异步执行器；
- 新平台不在首版承诺内；若未来支持其他系统，必须先从平台 crate 抽 trait，
  而不是在领域层散落条件编译。

## 未决与验收

桌面主窗口、托盘和开机自启必须实际接入主生命周期并通过退出/异常退出验证后，
本 ADR 才可从“实施中”关闭。仅有 Windows 原语或独立演示窗口不算完成。
