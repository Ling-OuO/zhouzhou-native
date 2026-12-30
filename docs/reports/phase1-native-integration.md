# Phase 1 原生接入验收记录

## 工具链

- Windows x64
- Rust `1.101.0 stable-x86_64-pc-windows-gnu`
- Cargo registry 使用 rsproxy，HTTP 代理为 `10.1.0.36:2092`
- SQLite 通过 bundled `rusqlite` 编译，构建使用 `<workspace>\tools\mingw\mingw64\bin`

## 实际通过的检查

以下命令均在 `<workspace>\zhouzhou-native` 执行并返回成功。

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p zhouzhou-native
```

工作区测试共通过 121 项，覆盖领域状态机、JavaScript 差分夹具、SQLite 事件库、
配置迁移、统一弹幕契约、DyHub 适配器、OBS WebSocket 客户端、HTTP/SSE 兼容层、
Slint 桥接层和 Windows 原语。测试输出没有失败项。

## 实机验证

- Debug `zhouzhou-radio.exe --headless --no-hotkeys --port 8899` 启动成功。
- Release `zhouzhou-radio.exe --headless --no-hotkeys --port 8898` 启动成功，
  `/health` 返回 `ok: true`，`/state`、`/dock`、`/overlay`、`/shared/reducer.mjs`、
  `/action`、SSE、`/shutdown` 均已检查。
- 队列动作和设置写入后重启恢复，SQLite 文件保持有效，正常退出清理 `.running`。
- 从原版 `使用/server/data` 迁移到隔离目录成功。迁移副本的源文件 SHA-256 前后
  一致，第二次迁移只识别已有 marker，没有重复覆盖。
- 普通 Release 启动成功，服务健康检查通过，主程序创建 Slint 窗口线程。
- 强制结束测试留下 `.running`，再次启动记录 `crash-recovery.log`，随后正常退出
  清理 marker。
- 独立 UI `zhouzhou-desktop.exe --smoke` 返回 `desktop-ui smoke ok`。
- 使用 Windows 计算机界面实机检查了开发窗口（1380×880）。总览提示栏不再占用
  大块高度，操作卡片完整显示。向队列写入 18 首测试歌曲后，点歌队列可以连续向下
  滚动并看到后续项目。直播设置页可见 8 个快捷键输入框，修改 `F1` 为 `F8` 后点击
  保存，界面立即提示“设置已保存”，`settings.json` 中的 `hotkeys.startNext` 为
  `F8`。点击开始直播后没有点击刷新，等待约 1 秒与再等待约 1 秒，直播计时从
  `00:01` 自动更新到 `00:06`。

## 当前未验证

- 本机没有可用 OBS 实例，未完成真实 OBS 场景、认证、重启联调。
- 本机没有可用 DyHub 房间，未完成真实登录、Webhook 和自动开播联调。
- 托盘、开机自启、第二实例激活、窗口缩放、高 DPI、中文输入法仍未形成完整 Windows
  验收记录。长队列滚动已在开发窗口中实际检查，窄窗口和高 DPI 仍需单独回归。
- 尚未生成正式安装器、签名包和 168 小时稳定性报告。
- 图标、站酷字体、OFL 字体文本、装饰素材和 Slint 发行署名仍受
  `docs/KNOWN_ISSUES.md` 中的发行门禁约束。
