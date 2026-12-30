# Phase 0 · 许可、素材来源与发行合规审计

> 审计基线：`zhouzhou-radio-pig` commit `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108`（2026-12-29）。
> 范围：根 `LICENSE`、`THIRD_PARTY_NOTICES.md`、字体/装饰/叠层素材、Dock 图标、第三方参考、运行时工具、原生工程拟用依赖，以及发行与诊断脚本中的数据边界。
> 证据级别：已核对仓库文件和本机目录；DyHub submodule 未初始化，第三方原发布页的当前条款也未逐项重新联网核验。下文将“已确认”“仓库声明”“待核实”分开，不把仓库声明当作完整法律意见。

## 1. 结论摘要

| 项目 | 当前状态 | 风险 / 动作 |
| --- | --- | --- |
| 项目自有代码 | 根 `LICENSE` 为 MIT，Copyright (c) 2026 1225Sakura | 保留版权与许可全文；第三方内容不得被误标为 MIT |
| DyHub submodule | gitlink `441276b6cd11262092c1a31868566c8fa4c74a23`；本机目录为空，无法读取其内部 LICENSE | `THIRD_PARTY_NOTICES.md` 声明根为 MIT、内部 `third_party/douyin-sign` 为 AGPL-3.0；若发行包捆绑，必须补齐源码/许可/获取方式义务；原生优先不捆绑 |
| 7 个字体 | 合计 87,613,976 bytes（约 87.6 MB） | 4 个 OFL 1.1 需随附全文；3 个站酷字体为自定义“免费商用”，仓库未附原文，须存档官方条款后再分发 |
| Irasutoya 装饰 | 4 张 PNG，共约 456 KB，manifest 留有来源 | 保留来源与条款；`crown.png` 仅写搜索页，需补精确作品 URL；不要另打包素材包 |
| `sakura_white.png` | BOOTH 付费/免费素材裁切件，仓库无原包/README | 商用许可是否允许单独再分发裁切图不明确；发行阻断，补证据或换自制图 |
| Dock 图标 | 实际 31 枚 SVG；日志/提案与声明页在 PixelArt Icons(MIT) 和 Twemoji(CC-BY 4.0) 间互相矛盾 | **发行阻断**：确认真实来源与精确数量，统一修正署名；不得沿用“Twemoji/33 枚”说法 |
| 参考素材 | 多数只借鉴结构；`utawaku_setlist` 新旧条款有变化；雪花素材禁止 AI 读取和再分发 | 保存条款快照与设计溯源；原生工程不复制不明素材，不捆绑/读取雪花包 |
| Rust 依赖 | 尚无 `Cargo.lock`；多数候选为宽松许可，Slint 为 GPLv3/商业/特定免版税多轨 | Phase 1 做 UI 许可 ADR；CI 启用 `cargo-deny`，发行附自动生成的第三方清单 |
| 打包/诊断隐私 | `pack.ps1` 可能带入曲库与上传图片；`diagnose.ps1` 原样写入 OBS WebSocket 配置和最近 3 场会话 | 发版前改为白名单打包并默认脱敏诊断；这是许可之外的发行合规阻断项 |

## 2. 项目自有许可

- 根 `LICENSE` 为标准 MIT License，版权行为 `Copyright (c) 2026 1225Sakura`。
- `THIRD_PARTY_NOTICES.md` 明确说明：项目自有代码适用 MIT，所列第三方内容不属于 MIT 授权范围。
- 原生重构若直接移植原仓库代码，应保留 MIT 版权与许可文本；若重写，仍建议在发行包中保留原项目归属与第三方清单。
- `使用/dock/dock.js` 头注释称内联图标为 PixelArt `currentColor`，与声明页的 Twemoji 文案冲突（见第 5 节）。

## 3. DyHub submodule 与 AGPL 边界

- `.gitmodules`：路径 `使用/tools/dyhub`，URL `https://github.com/ymstar/dyhub.git`。
- `git submodule status` 输出 `-441276b6cd11262092c1a31868566c8fa4c74a23`；前导 `-` 表示本机未初始化，目录为空，无法直接核验内部 `LICENSE` 或源码文件头。
- `THIRD_PARTY_NOTICES.md` 的仓库声明：
  - DyHub 根项目为 MIT，完整文本位于 submodule `LICENSE`；
  - 内部 `third_party/douyin-sign` 为 AGPL-3.0，上游为 `saermart/DouyinLiveWebFetcher`；
  - `node_modules`、`data` 登录资料、构建缓存不入库。
- 合规判断：
  1. 若仅由用户本机单独获取/运行 DyHub，原项目未修改分发，风险相对可控，但仍应在文档明确独立组件及其许可。
  2. 若发行包包含 DyHub 或由其衍生的可执行/打包产物，AGPL-3.0 的源码提供、许可文本、修改声明与 Corresponding Source 义务不能以“主项目 MIT”覆盖。
  3. 原生工程若保留弹幕接入，建议把 DyHub 设计为可选外部进程/用户自行安装组件，并在首次使用说明中展示独立许可；不要在安装包静默捆绑，除非已完成 AGPL 合规审查。
- 待办：初始化 submodule 后保存 `LICENSE`、`third_party/douyin-sign/README.md`、依赖锁文件及版本 commit；核对实际发布的文件清单，而不仅是 `.gitignore` 声明。

## 4. 字体与装饰素材

### 4.1 字体清单（`使用/server/fonts/`）

7 个字体文件合计 **87,613,976 bytes（约 87.6 MB）**；另有 `manifest.json`。

| 字体 | 文件 | 大小（bytes） | 许可状态 |
| --- | --- | ---: | --- |
| 站酷快乐体 | `ZCOOLKuaiLe-Regular.ttf` | 1,514,968 | 站酷自定义“免费商用”声明；不是 OFL，仓库未附原文 |
| 站酷小薇体 | `ZCOOLXiaoWei-Regular.ttf` | 6,313,808 | 同上 |
| 站酷庆科黄油体 | `ZCOOLQingKeHuangYou-Regular.ttf` | 8,328,684 | 同上 |
| 得意黑 Smiley Sans | `SmileySans-Oblique.ttf` | 2,629,764 | SIL OFL 1.1（Atelier Anchor） |
| 霞鹜文楷 | `LXGWWenKai-Regular.ttf` | 25,928,940 | SIL OFL 1.1 |
| Noto Sans SC | `NotoSansSC-Regular.ttf` | 17,772,300 | SIL OFL 1.1 |
| Noto Serif SC | `NotoSerifSC-Bold.ttf` | 25,125,512 | SIL OFL 1.1 |

要求：

- 4 个 OFL 字体随发行包附 `OFL-1.1.txt`、版权声明，并保留字体内部元数据；不得把字体文件本身单独售卖。
- 3 个站酷字体必须保存官方许可页快照/下载页、作者与取得日期；确认其允许嵌入/随软件再分发。未补齐前，原生首版可先用系统字体/已确认 OFL 字体，不将站酷文件列为可发行资产。
- 原生工程应记录字体来源、版本/哈希与用途，避免“免费下载”与“允许再分发”混为一谈。

### 4.2 Irasutoya 装饰（`使用/server/deco/`）

| 文件 | 大小（bytes） | manifest 来源 |
| --- | ---: | --- |
| `star.png` | 192,333 | `https://irasutoya.com/2016/06/blog-post_817.html` |
| `heart.png` | 104,602 | `https://irasutoya.com/2013/02/blog-post_3308.html` |
| `note.png` | 63,633 | `https://irasutoya.com/2013/03/blog-post_28.html` |
| `crown.png` | 95,842 | 仅 `https://irasutoya.com/`（搜索皇冠），不精确 |

- `manifest.json` 声明 Irasutoya 可免费商用、每个作品使用数量限制与免署名条件；仍需以官方当前条款页快照为准。
- `crown.png` 缺少可核验的作品级 URL，发布前补齐；若找不到，替换为自绘素材。
- 保留 `manifest.json` 中的标题与来源；不把素材另行整理成可复用素材包。

### 4.3 ON AIR 边框（`使用/server/data/frames/sakura_white.png`）

- 文件大小 5,733 bytes；`THIRD_PARTY_NOTICES.md` 称裁自 BOOTH「【無料・OBS配信画面】桜ねこ雑談・歌枠オーバーレイ」，原素材标注商用 OK。
- 仓库没有原素材包、作者条款原文或裁切/再分发许可证据；`使用/server/data/frames/` 下其他用户上传图被 `.gitignore` 排除，只有该文件强制入库。
- “可用于 OBS 直播画面”不必然等于“允许裁切后随开源/二进制软件再分发”。这是**发行阻断项**：补齐原作者条款和裁切再分发许可，或替换为自制边框。

## 5. Dock 图标来源矛盾（发行阻断）

已核实事实：

- `使用/dock/icons/` 实际存在 **31 枚 SVG**（不是 33 枚），文件是 24×24、`currentColor` 的简洁单色/像素路径；`dock.js` 将其内联进按钮。
- `使用/dock/dock.js:8` 注释写“内联 SVG（PixelArt 用 currentColor）”，但同一文件 `:195` 的设置页写“图标：Twemoji（CC-BY 4.0，Twitter/Mozilla）”。
- `开发/00-索引与溯源/04-工作日志.md`：
  - LOG-035 / PROP-08 声称使用 PixelArt Icons（MIT）33 枚，并提到 `开发/tools/fetch-pixel.mjs`；
  - LOG-034 / PROP-07 声称使用 Twemoji（CC-BY 4.0）。
- `THIRD_PARTY_NOTICES.md`、`README-安装说明.md` 与设置页均写 Twemoji。
- `开发/tools/fetch-pixel.mjs` 当前不存在（`开发/tools/` 被 gitignore），无法用下载脚本还原来源。

处理要求：

1. 逐文件比对上游 PixelArt Icons / Twemoji 的原始 SVG 与提交记录，确定每枚图标的真实来源；不能仅凭外观推断。
2. 修正实际数量（当前 31）、统一 `THIRD_PARTY_NOTICES.md`、安装说明、设置页、代码注释和提案记录。
3. 若确为 PixelArt Icons，附 MIT 文本与来源；若含 Twemoji，附 CC-BY 4.0、作者署名、来源与修改说明；若为项目自绘，保存绘制/提交证据。
4. `使用/hotkeys/zhouzhou.ico` 由脚本生成像素爱心（LOG-035），应保留生成脚本/来源证据，避免同样出现来源断链。
5. 叠层/界面中少量内联装饰 SVG 按项目自有 MIT 处理，但仍应在重构时重画或保留来源记录，不复制不明图标集。

## 6. 参考素材与设计溯源

以下来自 `THIRD_PARTY_NOTICES.md`、README、PROP-12/13/14 与工作日志；本机 `开发/资产/` 被 gitignore 且不存在，未能核对原包内容。

| 参考 | 仓库记载的许可/限制 | 使用结论 |
| --- | --- | --- |
| `utawaku_setlist`（目玉焼き┆配信素材，BOOTH） | 现版 readme 标 CC BY 4.0（可改変/再分发，需署名）；旧版曾写再分发 NG | 只借鉴 UX 结构并自写 CSS/JS；保存现版条款证据、署名、许可链接与修改说明；若使用旧版内容则不得再分发 |
| `歌枠セトリ表示_無料版` | 仅字体为 OFL，未见明确整体代码/素材许可 | 只借鉴概念，不复用代码或素材 |
| `UtaRack-Free-NowSinging-Mini` | 仅参考视觉结构；`THIRD_PARTY_NOTICES` 未列明确许可 | 旧 utabadge 皮肤已删除；不得把视觉/代码相似当作授权 |
| `obs-snow-effects-v3-free`（wmlnote / ナカノヒト） | 商用可；**禁止读入生成式 AI、禁止再分发** | 未读取代码；只允许用户本机独立 OBS 源，发行包不得包含；原生工程不得捆绑、读取或打包该素材 |
| `Overlay Studio` | AGPL，仅参考（SRC-055） | 不复制代码/素材；若未来引入，单独做 AGPL 决策 |
| `OverlayFrame-Free-Sakura-Chatting` | 见 `sakura_white.png` | 需补裁切再分发证据或替换 |

原生工程的素材准入规则：每个进入仓库的字体/图标/插画/参考截图都记录“来源 URL、作者、版本或日期、许可证、是否修改、证据文件路径、对应产物”。对禁止 AI 读取或禁止再分发的素材建立 denylist，不放入设计稿输入或构建目录。

## 7. 运行时工具与原生边界

原仓库运行依赖（不随仓库分发）：

| 工具 | 已知许可/性质 | 原生工程策略 |
| --- | --- | --- |
| Node.js | MIT 类许可及第三方组件 | 过渡期沿用；原生稳定后移除运行时依赖 |
| AutoHotkey v2 | GPL 系（需核对具体版本与分发方式） | 不捆绑源码/二进制；原生用系统热键 API 替代 |
| OBS Studio | GPL-2.0-or-later（需核对目标版本） | 独立安装，不捆绑；原生仍需与 OBS 叠层/推流工作流兼容 |
| Microsoft Edge | 专有 | 不捆绑，原控制台迁移到原生窗口/WebView 时单独审查 |
| 抖音直播伴侣 | 专有 | 不捆绑；仅作为用户外部推流工具 |
| DyHub | 见第 3 节 | 可选外部组件，默认不捆绑 |

## 8. Rust 原生依赖预判

当前新工程尚无 `Cargo.lock`，下列仅为 Phase 1 选型预判，最终以实际锁文件和 SPDX 扫描为准：

| 类别 | 候选 | 预期许可 / 注意点 |
| --- | --- | --- |
| 异步与 HTTP | `tokio`、`axum`、`tower`、`tower-http`、`hyper`、`http`、`bytes` | MIT 或 MIT/Apache-2.0；检查传递依赖 |
| 序列化 | `serde`、`serde_json` | MIT OR Apache-2.0 |
| 数据库 | `rusqlite`（SQLite 为 public domain）或 `sqlx` | rusqlite MIT；sqlx MIT/Apache-2.0；核查 SQLite 编入方式 |
| WebSocket | `tokio-tungstenite` | MIT/Apache-2.0 |
| HTTP 客户端 | `reqwest` | MIT/Apache-2.0；TLS 后端 `rustls`、`webpki-roots` 需单独列明 |
| Windows | `windows` / `windows-sys` | MIT OR Apache-2.0 |
| 日志与错误 | `tracing`、`thiserror`、`anyhow` | MIT 或 MIT/Apache-2.0 |
| 时间/随机/哈希 | `time` 或 `chrono`、`rand`、`sha2`、`hmac`、`uuid` | MIT/Apache-2.0（uuid 通常 Apache-2.0/MIT） |
| CLI/路径/文件监听 | `clap`、`directories`、`notify`、`encoding_rs` | 多数 MIT/Apache-2.0；`notify` 为 CC0，需以锁定版本核实 |
| GUI | `slint` | **高风险**：GPLv3 / 商业许可 / 特定免版税许可等多轨，随版本和用途变化；不能默认当作 MIT |

建议在 Phase 1 固化：

- 选定 GUI 框架前完成许可 ADR（Slint 商业/免版税条件、Tauri/Wry/WebView2、egui、iced 等对比）；若选择 GPL 轨道，需明确整个分发作品的许可策略。
- CI 加入 `cargo deny check licenses`（或等价工具），禁止未批准许可证；自动生成 `THIRD_PARTY_NOTICES` 与 SPDX SBOM。
- 发行包附根 `LICENSE`、第三方清单、OFL 全文、站酷条款存档及所选组件许可文本。

## 9. 打包与诊断的隐私/合规缺口

### 9.1 `使用/启动包/pack.ps1`

- `robocopy` 排除 `日志`、`.git`、`sessions`、`archive`、DyHub `data`、诊断包、`settings.json`、`*.log`、`*.jsonl`，随后用默认配置生成新的 `server/data/settings.json`。
- 但未排除 `server/data/library.json`、`server/data/library.log`、`server/data/frames/art_*` 或用户上传的 `bg.jpg` 等运行数据。曲库属于个人内容，上传图片可能含版权或隐私信息。
- 校验逻辑只检查 `settings.json` 是否含 `roomId`/`dyhubSecret`，且对 `server/data/` 下除 `settings.json` 外的文件一律放行，因此无法发现曲库或用户图片残留。
- 动作：打包采用**白名单**（仅源码、默认配置、经许可清单批准的静态资产），增加“文件哈希/路径白名单”检查；对 `library.json`、上传帧、背景图、会话和凭据做阳性断言。

### 9.2 `使用/启动包/diagnose.ps1`

- 仅对 `settings.json` 的 `dyhubSecret` 做 `<redacted>`；其余配置、`library.json`、最近 3 场 sessions 原样复制。
- `sessions` 可能包含观众昵称、弹幕、点歌与时间信息；日志也可能含直播间信息。
- `环境信息.txt` 直接写入 `%APPDATA%\obs-studio\plugin_config\obs-websocket\config.json` 全文，可能包含 OBS WebSocket `server_password`。
- 动作：默认生成脱敏包（哈希化/移除昵称与弹幕文本、裁掉曲库和用户图片、OBS 配置仅保留开关/端口并移除密码与认证信息）；提供“含原始数据”显式二次确认和本地保存选项。

## 10. 发行前合规检查单与未决问题

**必须完成（阻断）：**

- [ ] 确认 31 枚 Dock 图标真实来源，统一 PixelArt / Twemoji 署名、数量与许可文本。
- [ ] 取得或替换 `sakura_white.png` 的裁切再分发许可。
- [ ] 保存 3 个站酷字体的官方再分发许可证据；4 个 OFL 字体附全文。
- [ ] 补齐 `crown.png` 精确来源；存档 Irasutoya 条款快照。
- [ ] 若发行 DyHub，完成 MIT + AGPL-3.0 文件清单、源码提供与修改声明；否则明确“用户自行安装、不捆绑”。
- [ ] 修正 `pack.ps1` 白名单与校验；修正 `diagnose.ps1` 默认脱敏。
- [ ] Phase 1 完成 GUI 框架许可 ADR 与 Rust 依赖许可门禁。

**待核实：**

- DyHub 上游 commit `441276b` 的内部 LICENSE 与 `third_party/douyin-sign` 实际文件；
- 站酷官方条款是否允许字体文件随软件再分发；
- `utawaku_setlist` 当前 CC BY 4.0 条款原文与旧版差异；
- `UtaRack` 及其他视觉参考是否存在可复用代码/素材；
- 最终 Rust 依赖树、传递依赖、TLS 根证书与 GUI 框架的发行轨道。

