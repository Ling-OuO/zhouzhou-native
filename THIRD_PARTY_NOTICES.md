# Third-Party Notices / 第三方声明

本文件记录原生重构工程当前可核实的第三方内容与发行注意事项。它**不是**
最终发行包所需的完整传递依赖许可汇编，也不构成法律意见。`Cargo.lock`、实际
打包清单、各 crate 内嵌许可和素材证据文件是后续自动审计的输入。

## 1. 项目自有代码

本项目源代码沿用原项目的 MIT License，完整文本见根目录 `LICENSE`，
Copyright (c) 2026 1225Sakura。第三方内容不属于该 MIT 授权范围。

## 2. Slint（原生界面）

- 组件：`slint`，当前锁定 `1.19.1`，使用桌面原生渲染/窗口后端。
- 上游：https://github.com/slint-ui/slint
- 可选许可：
  - GNU GPLv3（`GPL-3.0-only`）；
  - Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0；
  - Slint Software License 3.0（嵌入式商业路线）。
- 当前 ADR 选择桌面 Royalty-free 2.0 路线。条件包括在顶层可进入的 About
  界面显示 `AboutSlint`（或采用许可允许的公开网页署名），不得单独分发 Slint
  或暴露其 API，并保留 Slint 源码/包内通知。
- **发行状态：未清关。** 在最终主界面实际包含并验收到位前，不得公开发行
  二进制。发行包必须附所用 Slint 版本的完整许可文本及版权声明。

## 3. Rust direct dependencies

下表按 `Cargo.toml` 直接依赖列出主要许可证类别；精确版本以 `Cargo.lock` 为准。
间接依赖仍须在发行前逐项扫描并附其版权/许可文本。

| 依赖组 | 用途 | 上游声明（SPDX 摘要） |
| --- | --- | --- |
| `axum`, `http`, `tower` | HTTP 服务与兼容 API | MIT / MIT OR Apache-2.0 |
| `tokio`, `bytes`, `tracing`, `async-trait` | 异步运行时、基础类型与契约 | MIT / MIT OR Apache-2.0 |
| `serde`, `serde_json` | 序列化与 JSON 契约 | MIT OR Apache-2.0 |
| `thiserror`, `rand`, `chrono` | 错误、随机、时间 | MIT OR Apache-2.0 |
| `rusqlite`（bundled SQLite） | 本地事件存储 | rusqlite: MIT；SQLite: Public Domain |
| `reqwest`, `rustls-tls`, `webpki-roots` 相关传递依赖 | 歌单/外部 HTTP 与 TLS | 多为 MIT OR Apache-2.0；需按锁定版本生成完整清单 |
| `hmac`, `sha2`, `hex`, `base64` | Webhook 验签、哈希与编码 | MIT OR Apache-2.0 / Apache-2.0 |
| `async-stream`, `futures-util`, `regex`, `rust-embed` | SSE、流、正则与嵌入资源 | MIT / MIT OR Apache-2.0 |
| `windows` | Windows 原生 API 绑定 | MIT OR Apache-2.0 |
| `winreg` | Windows 字体注册表读取 | MIT |
| `async-tungstenite` / `tokio-tungstenite` 等 OBS 锁依赖 | OBS WebSocket（如锁定版本采用） | MIT / MIT OR Apache-2.0；以最终 `Cargo.lock` 为准 |
| `slint` | 桌面视图 | 见第 2 节，多许可且带署名条件 |
| `tempfile` | 仅测试/开发 | MIT OR Apache-2.0 |

许可证文本和版权行不能仅靠上表满足；正式发行前必须生成传递依赖清单、保存所选
许可全文并完成 `cargo-deny` 或等效审查。

## 4. 迁移自上游项目的兼容资源

### 4.1 叠层、Dock 与共享代码

`assets/overlay`、`assets/dock`、`assets/shared`、`assets/bg` 等来自
`1225Sakura/zhouzhou-radio-pig` 自有 MIT 代码或其兼容资产。保留根许可与
上游通知并不自动为第三方插画、字体或图标授予 MIT 许可。

### 4.2 字体

`assets/fonts` 中有 7 个字体，合计约 87.6 MB：

- 得意黑 Smiley Sans、霞鹜文楷 LXGW WenKai、Noto Sans SC、Noto Serif SC：
  上游声明为 SIL Open Font License 1.1；发行时必须分别附 OFL 全文、版权
  声明并保留字体内部元数据。
- 站酷快乐体、站酷小薇体、站酷庆科黄油体：仓库记录为站酷自定义“免费商用”
  条款，而不是 OFL。官方完整条款、嵌入和二进制再分发证据**尚未归档**，
  属于发行阻断项。

当前 `assets/licenses` 中只有上游许可与上游通知，尚不能替代上述字体逐项许可
文本和来源清单。

### 4.3 Dock 图标

实际为 31 枚 SVG。仓库注释/提案曾同时声称来自 PixelArt Icons（MIT）和
Twemoji（CC-BY 4.0），且数量也有“33 枚”的旧记录；目前无法逐文件确认。
这是**发行阻断项**：必须核对上游原文件与提交记录，统一修正版权/许可/数量，
或重新绘制替换。不得在未核实情况下只写其中一种署名。

### 4.4 Irasutoya 装饰

`assets/deco` 中 `star.png`、`heart.png`、`note.png`、`crown.png` 的
`manifest.json` 记录来自 Irasutoya。上游项目称其允许免费商用并有数量/署名
条件；官方条款快照未归档，`crown.png` 仅记录站内搜索页而非精确作品 URL。
正式发行前必须补齐证据或替换，不把四张图整理成独立素材包再分发。

### 4.5 未纳入原生发行目录的阻断素材

上游原版存在 `sakura_white.png` 裁切件，其裁切后再分发授权证据不足。当前原生
`assets` 目录未包含该文件；若后续从上游复制，必须先取得许可证据或换自制边框。
禁止 AI 读取/再分发的 OBS 雪花素材也不得进入仓库、设计输入或发行包。

## 5. DyHub 与抖音采集

- 原生仓库不捆绑 DyHub，不包含其登录数据、`node_modules` 或构建产物。
- 上游 DyHub 根项目声明 MIT，但内部 `third_party/douyin-sign` 声明
  AGPL-3.0（上游 `saermart/DouyinLiveWebFetcher`）。若将来捆绑、修改并分发
  DyHub 或其衍生可执行文件，必须单独完成 AGPL 对应源码、许可文本、修改声明
  与分发方式审查，不能用主项目 MIT 或 Slint 许可覆盖。
- 用户自行安装和运行 DyHub 时，仍应遵守其上游许可。
- 本项目不实现或复制抖音底层采集协议；未来原生 SDK 的许可证/使用条款由该
  独立工作线记录，并须在接入发行前并入总清单。

## 6. 外部软件与商标

OBS Studio、抖音直播伴侣、DyHub、AutoHotkey、Node.js、Microsoft Edge 均为
独立软件，不属于本项目运行时依赖或安装包内容；其名称与商标归各自权利人。
本项目的“兼容”说明不表示获得这些项目的官方认可或认证。

## 7. 发行前必须补全

- [ ] 生成包含全部传递依赖的 SPDX/许可清单与所需全文；
- [ ] 为 Slint 选定并实际履行许可条件，附完整文本；
- [ ] 解决 Dock 图标与三类字体/装饰素材证据缺口；
- [ ] 核对 OBS 客户端最终新增的 WebSocket/TLS 传递依赖；
- [ ] 确保开发包不进入公开发布渠道，正式包采用白名单且不包含用户数据。

## 8. 原生控制台字体与图标

- [Inter](https://github.com/google/fonts/tree/main/ofl/inter) 数字字体，Copyright 2020 The Inter Project Authors，SIL OFL 1.1，见 `assets/licenses/Inter-OFL.txt`。
- [Lucide](https://lucide.dev/) 图标，ISC 与 Feather MIT 许可见 `crates/desktop-ui/src/icons/LICENSE`。
