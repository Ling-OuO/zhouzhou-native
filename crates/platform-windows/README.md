# `zhouzhou-platform-windows`

舟粥电台 Windows 原生平台适配层（独占 crate）。它用 `windows-rs` 直接封装桌面应用需要的最小 Win32 能力，不依赖 PowerShell、AutoHotkey、Node.js 或管理员权限。

## 约束

- 所有操作都在当前用户/当前会话内完成，**不请求管理员权限**。
- **不关闭防火墙、不杀进程、不修改系统安全策略**。
- OBS 检测是只读的；本 crate 不启动、不终止 OBS。
- 开机自启只写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，且必须由调用方显式调用开关 API。
- 凭据保护使用当前用户（默认）或本机范围的 Windows DPAPI；本 crate 不自行持久化明文。
- 没有资源释放捷径：托盘、热键、互斥体与事件都在 `Drop` 时按正常 Win32 路径清理。

## 能力与入口

| 能力 | API | 说明 |
| --- | --- | --- |
| 单实例 | `SingleInstance::try_acquire`、`acquire_or_activate` | `Local\ZhouzhouRadio.<app-id>` 命名互斥体；已有实例时尝试恢复并激活匹配窗口 |
| 窗口激活/置顶 | `activate_window`、`set_always_on_top`、`is_always_on_top` | 使用 `EnumWindows`/`ShowWindow`/`SetForegroundWindow` 与 `SetWindowPos(HWND_TOPMOST)`；替代原 PowerShell `pin.ps1` |
| 全局热键 | `HotkeyManager::{register, register_for_window, unregister, pump_thread_events}` | 真实 `RegisterHotKey`；失败保留 `HotkeyError` 与 Win32 错误码；`Drop` 自动注销 |
| 系统托盘 | `TrayIcon::new`、`pump_messages`、`set_tooltip`、`remove` | 创建隐藏窗口并调用真实 `Shell_NotifyIconW(NIM_ADD/NIM_MODIFY/NIM_DELETE)`；Explorer 重启后按 `TaskbarCreated` 重加 |
| DPI | `enable_per_monitor_v2`、`current_thread_dpi_awareness`、`dpi_for_window` | 进程启动早期调用，启用 Per-Monitor V2 |
| 开机自启 | `AutoStart::{enable, disable, set_enabled, status}` | 仅当前用户 Run 键，支持显式开关与幂等关闭 |
| 凭据保护 | `CredentialProtector::{protect, unprotect}` | DPAPI `CryptProtectData`/`CryptUnprotectData`，默认当前用户范围，可带附加熵 |
| OBS 检测 | `detect_obs_processes`、`is_obs_running` | 只读枚举 `obs64.exe`/`obs32.exe`，不终止或操控进程 |
| 正常退出 | `ShutdownSignal::{request, wait_timeout, wait}` | 手动复位 Win32 事件；用于通知消息循环/工作线程退出，随后按 Drop 顺序注销热键、移除托盘、关闭互斥体 |

## 线程与窗口绑定要求

- `TrayIcon` 与 `HotkeyManager` 绑定到创建它们的 UI 线程，内部以 `Rc` 标记 `!Send + !Sync`；请在该线程创建、泵消息、更新并 `Drop`。
- `TrayIcon::pump_messages` 只抽取该托盘隐藏窗口的消息；`HotkeyManager::pump_thread_events` 抽取当前线程队列里的 `WM_HOTKEY`，若消息绑定了 HWND 则转交 `DispatchMessageW`。
- `activate_existing_window` 是尽力而为：Windows 前台锁可能阻止 `SetForegroundWindow`，返回值用 `foreground_confirmed` 区分“API 成功请求”与“系统确认已到前台”；未确认时会尝试 `FlashWindowEx`。
- 托盘默认使用项目原有的舟粥电台图标，加载失败时使用系统图标；可通过 `TrayConfig::with_icon_handle` 传入调用方持有的 HICON。本 crate 不拥有或销毁调用方图标。

## 尚未完成 / 未验证的 GUI 绑定

Slint 在 UI 线程接收托盘通知。关闭主窗口时继续运行事件循环，右键使用原生菜单，退出时清理图标。Windows 交互桌面回归测试见 `tests/tray_round_trip.rs`。

- 未将 OBS 检测结果接入 UI 状态灯或启动向导；
- 未接入自启开关的 UI/安装器，也未验证带参命令行与升级后路径迁移；
- 未实现 DPAPI 密文的磁盘格式、密钥轮换或与 DyHub 凭据的实际存取接线；
- 未验证多显示器混合 DPI 下的完整窗口布局、Windows 10 旧版本回退、非交互会话、签名发布包以及真实开播端到端流程。

`tests/gui_bindings.rs` 中的占位测试被显式标记为 `#[ignore]`，以免把平台 API 测试误当成完整 GUI 验收。

## 测试覆盖

`cargo test -p zhouzhou-platform-windows` 实际调用 Win32 并验证：

- 命名互斥体的独占与释放、已有窗口激活与置顶切换；
- `RegisterHotKey` 成功注册、跨线程重复注册失败反馈（Win32 1409）、注销与消息泵；
- 真实 `Shell_NotifyIconW` 的添加、修改提示、点击回调消息、删除；
- DPI Per-Monitor V2（在隔离子进程中设置并读取，避免污染其他测试）；
- 当前用户 Run 键的显式启用/读取/幂等关闭（使用唯一临时值名，不触碰正式值）；
- DPAPI 加解密往返、密文随机化与错误附加熵拒绝；
- 只读 OBS 进程枚举与退出事件手动复位语义。

## 构建

在 Windows 上执行：

```powershell
$env:PATH = '<workspace>\tools\mingw\mingw64\bin;<user-profile>\.cargo\bin;' + $env:PATH
cargo check -p zhouzhou-platform-windows
cargo test -p zhouzhou-platform-windows
```

