# 舟粥电台 · Windows 原生直播控制台

[快速上手](快速上手.md) · [图文教程 PDF](docs/zhouzhou-radio-v0.1.5-user-guide.pdf) · [详细指南](docs/USER_GUIDE.md) · [下载 Windows x64 便携版 / Download for Windows](https://github.com/Ling-OuO/zhouzhou-native/releases/latest)

完整解压 ZIP，运行 zhouzhou-radio.exe。请保留同目录的 assets 和 legal。本版为未签名便携包。

Extract the full ZIP and run zhouzhou-radio.exe. Keep assets and legal next to the executable. This build is unsigned.

## 项目简介 | Overview

舟粥电台是一个 Rust + Slint 的 Windows 原生直播点歌控制台，围绕主播的实际工作流组织界面和状态。核心链路是直播连接、接收弹幕、识别点歌、规则核查、进入队列、播放与叠层展示、统计与场次归档。

Zhouzhou Radio is a Windows-native live-stream song-request console built with Rust and Slint. Its information architecture follows the operator workflow: connect to the stream, receive danmaku, recognize song requests, check rules, enqueue requests, play and display overlays, then review statistics and archive sessions.

这是旧版 [1225Sakura/zhouzhou-radio-pig](https://github.com/1225Sakura/zhouzhou-radio-pig) 的 Windows 10/11 x64 原生重构工程。本项目源自并替代旧版。

This project is the Windows-native successor and refactoring of [1225Sakura/zhouzhou-radio-pig](https://github.com/1225Sakura/zhouzhou-radio-pig).

> 本仓库仍处于开发和迁移阶段。发行范围、已知问题和验证结果以 docs 与 CI 为准。

## 产品边界

控制台覆盖总览、点歌队列、弹幕事件、点歌统计、叠层编辑、直播管理、直播设置和点歌规则。界面按主播工作流组织，队列支持待处理、已接受、播放中、已完成、失败和跳过状态，弹幕事件保留原始事件、识别结果、规则命中和最终动作，叠层编辑同时提供实时预览与样式、内容、装饰设置。

The console covers overview, song queue, danmaku events, request statistics, overlay editing, live-session management, live settings, and request rules. The queue exposes pending, accepted, playing, completed, failed, and skipped states. Danmaku events retain the raw event, recognition result, rule matches, and final action. The overlay editor combines a live preview with style, content, and decoration settings.

## SDK 依赖

抖音直播采集由独立仓库 [Ling-OuO/douyin-live-sdk](https://github.com/Ling-OuO/douyin-live-sdk) 提供。本客户端通过固定 Git revision 依赖 SDK，不复制 SDK 源码。升级 SDK 时需要同步更新 Cargo.lock 并运行完整测试。

Douyin live ingestion is provided by the independent [Ling-OuO/douyin-live-sdk](https://github.com/Ling-OuO/douyin-live-sdk) repository. This client uses a pinned Git revision and does not vendor or duplicate the SDK source. Update Cargo.lock and run the full test suite when upgrading it.

## 叠层渲染边界

原版 HTML/CSS/JS 叠层继续保留，作为 OBS 浏览器源的兼容输出适配器。原生控制台拥有独立的 Slint 渲染器，编辑时不依赖 OBS 或浏览器截图。两种渲染器读取同一份直播状态和布局文档。

The legacy HTML/CSS/JS overlay remains the compatibility output for OBS browser sources. The native console has its own Slint renderer. Both renderers read the same live state and layout document.

## 歌词叠层与本地导入 | Lyrics overlay and local imports

独立歌词叠层位于 `/lyrics-overlay`（旧版 `/overlay` 不变）。查询与显示规则：

- 原生控制台「当前歌曲」只读本地导入（`/lyrics/current?localOnly=1`），不会自动请求第三方来源；「刷新歌词状态 / 查询当前歌曲歌词」才显式查询，且始终先命中当前曲目的本地导入，再回退公共只读词库。
- 支持稳定 `songId`、规范化歌名 + 歌手唯一匹配；同名多候选不会自动选取，可只读预览候选或显式「写回元数据」（`POST /lyrics/current/resolve`；只写缺失元数据，不改队列原始 `songId`）。
- 明确区分未找到、本地未导入、同名待选择、绑定失效、超时、限流、需要授权、来源不可用；暂时性失败只做有限重试并仅短时缓存（默认 5 秒），不会长期负缓存。
- 本地导入保存在数据目录 `local-lyrics.json`（上限 200 条 / 8 MiB 文件 / 256 KiB 文本 / 4000 行）；超限导入会被拒绝并保留原文件。导入成功会发送 `lyrics` SSE 事件，已打开的 OBS 叠层按 `itemId` + `lyricsRevision` 自动刷新。
- 当前版本没有第三方账号登录或扫码授权能力；「本地歌词服务已连接」只表示本机配置接口可用，不代表第三方来源健康或已收录当前歌曲。本地导入仅保存在本机，不加密、不上传。

## 构建要求 | Build requirements

- Windows 10/11 x64
- Rust 1.85 or newer
- MSVC build tools, or a matching MinGW toolchain
- A C compiler for bundled SQLite during build

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
cargo build --workspace --release
```

GNU 工具链需要把 MinGW 的 bin 目录加入 PATH。示例使用占位路径，避免把开发机路径写入文档。

For GNU builds, add the MinGW bin directory to PATH. The example intentionally uses a placeholder instead of a developer-machine path.

## 开发期运行 | Development

启动桌面控制台 / Launch the desktop console

    cargo run --locked -p zhouzhou-native

F1 开始或完成演唱，F5 跳过后下一首保持待命，F9 切换叠层。

F1 starts or finishes a song. F5 skips and leaves the next request on standby. F9 toggles the overlay.

独立服务模式 / Headless service · [OBS](http://127.0.0.1:8790/overlay) · [健康检查 / Health](http://127.0.0.1:8790/health)

```powershell
cargo run -p zhouzhou-native -- --headless --no-hotkeys --data-dir .\dev-data --port 8790
```

服务默认只监听回环地址。普通启动会创建 Slint 原生控制台窗口，支持系统托盘、全局快捷键和 OBS 叠层服务。关闭窗口会隐藏到托盘，托盘左键恢复窗口，右键提供恢复和退出操作。

The service listens on loopback by default. Normal startup creates the Slint console and supports the system tray, global hotkeys, and OBS overlay service. Closing the window hides it in the tray. Left-click restores the console and right-click provides restore and quit actions.

## 数据与隐私 | Data and privacy

仓库不提交运行数据库、日志、缓存、生成目录、真实账号、Cookie、签名、私钥或本机绝对路径。默认运行数据存放在系统用户数据目录，可通过 `--data-dir` 隔离。迁移旧版数据前请先备份，并使用只读迁移入口。

The repository excludes runtime databases, logs, caches, generated directories, real accounts, cookies, signatures, private keys, and absolute local paths. Runtime data uses the system user-data directory by default and can be isolated with `--data-dir`. Back up legacy data before migration and use the read-only migration entry point.

## 文档与许可证 | Documentation and license

更多内容见 docs、packaging/windows 和 THIRD_PARTY_NOTICES.md。自有代码采用 [MITNC-1.0](LICENSE)，第三方资源按各自许可证分发。

See docs, packaging/windows, and THIRD_PARTY_NOTICES.md for more information. Original code is released under the [MITNC-1.0](LICENSE), while third-party resources retain their own licenses.

原版代码及兼容资产保留 [1225Sakura 的 MIT 许可](assets/licenses/UPSTREAM-LICENSE)。

Legacy code and compatibility assets retain [1225Sakura’s MIT license](assets/licenses/UPSTREAM-LICENSE).

[MITNC-1.0](https://github.com/the-shop/mitnc/blob/main/versions/MITNC-1.0/LICENSE)（MIT + NO CLAUDE）适用于本版本的自有部分。再分发须保留版权、许可及第 2 节的排除条款。此前按 MIT 发布的版本仍适用当时的许可。

MIT + NO CLAUDE applies to original work in this revision. Redistributions must preserve the copyright, permission notice and Section 2 exclusion. Earlier MIT releases retain their original terms. Third-party licenses remain unchanged.
