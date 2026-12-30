# Phase 0 · 快捷键、托盘与启动包行为基线

> 审计基线：`zhouzhou-radio-pig` commit `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108`。
> 范围：`使用/hotkeys/`、`使用/启动包/`、`使用/tools/obs-ws.mjs`、`使用/tools/pin.ps1`、`使用/tools/dyhub-*.mjs`、`使用/tools/e2e-danmaku.mjs`。
> 说明：当前工作区 `使用/tools/dyhub` 是未初始化的 git submodule（gitlink 存在、目录为空），且本机审计时 OBS、DyHub、AutoHotkey、Edge 均未运行；因此启动链路以脚本源码为准，DyHub 自身行为只能引用仓库声明与 gitlink，不能声称已实跑。

## 1. 全局热键（AutoHotkey v2）

### 1.1 架构与数据流

- 主脚本：`使用/hotkeys/baishou.ahk`（`#Requires AutoHotkey v2.0`、`#SingleInstance Force`、`A_IconHidden := true`），通过 `#Include keys.ahk` 读取键位表。
- `keys.ahk` 由服务端生成（文件头注释“由控制台「设置 → 热键」生成，勿手改”）；审计时该文件因服务启动按 `settings.json` 重写而处于 `git status` modified 状态，属预期，不是业务源码改动。
- 绑定循环：`for key, action in Keys → Hotkey(key, PostAction.Bind(action), "On")`。
- `PostAction(name, *)`：用 `WinHttp.WinHttpRequest.5.1` 异步 `POST http://127.0.0.1:8787/action`，Body 为 `{"name":"<action>"}`，`WaitForResponse(1)` 最多等 1 秒；记录 `使用/日志/hotkeys.log`（`A_Now`、动作名、`HTTP xxx` 或 `ERR ...`）；异常时 `ToolTip("舟粥电台：服务未响应 (...)")` 1.5 秒后消失。AHK 不含业务状态机逻辑。
- 键位来源：`settings.hotkeys`（默认 `defaultHotkeys`）：

| 动作名（settings） | 默认键 | 业务语义（由服务端 reducer/动作层解释） |
| --- | --- | --- |
| `startNext` | `F1` | 开始唱 / 唱完切下一首（首次 F1 可触发自动开播；具体边界由核心状态机定义） |
| `break` | `F2` | 中场休息 ⇄ 继续唱（暂停本首/恢复） |
| `draw` | `F3` | 盲盒现场抽（仅当前为未抽盲盒时有效） |
| `undo` | `F4` | 撤销上一步（默认 `undoLevels=1`） |
| `resingOrSkip` | `F5` | 重唱本首 / 跳过（待唱态跳过，PROP-02；由状态决定） |
| `approve` | `F6` | 通过待确认队列最早一条（Dock 可指定具体条目） |
| `reject` | `F7` | 拒绝待确认队列最早一条 |
| `toggleHidden` | `F9` | 隐藏/恢复叠层（`state.hidden` → `body.overlay-hidden`） |

### 1.2 键位编辑

- Dock「设置 → 热键」提供 8 个输入框（`data-hk`），点“应用并重启热键”后 `POST /settings {hotkeys: patch}`，随后页面 reload；服务端 `writeHotkeysFile()` 重写 `使用/hotkeys/keys.ahk`（文件头已注明自动生成）。
- `keys.ahk` 当前内容为 F1–F7 映射到同名动作，F9 映射到 `toggleHidden`；默认配置与当前文件一致。
- 热键/托盘均需管理员权限（`② 继续开播.cmd` 通过 `net session` 检测并 `Start-Process -Verb RunAs` 提权；`start-all.ps1` 注释“需管理员”）。
- 备用方案：`使用/hotkeys/baishou.ps1` 使用 Win32 `RegisterHotKey`，只注册 F1–F7（不含 F9，也不读取 `keys.ahk`/自定义键位），无日志、无托盘；`start-all.ps1` 不启动它，仅在 AHK 不可用时的零安装退路（`hotkeys/README.md`）。

### 1.3 Dock / 叠层中的快捷键表现

- Dock 页面 **没有 `keydown`/`keyup` 键盘监听**（`使用/dock/dock.js` 中无键盘事件处理）；页面上的 `kbd` 键帽只是从 `settings.defaultHotkeys/hotkeys` 读取后显示，实际按键由 AHK 全局热键触发。
- Dock 按钮通过 `[data-action]` 或显式处理函数调用 `POST /action`；SSE `action` 事件只负责按钮闪动 + toast，不执行按键逻辑。
- 叠层控制排 `[data-act]` 在普通 `/overlay` 下点击不发送动作，只有编辑模式 `body.edit` 才发送 `POST /action`（`overlay.js:167-168`）；这与 AHK 全局热键是两条独立通道。
- 错误码提示映射在 `dock.js` 的 `ERR` 表：`not-live`、`already-drawn`、`queue-empty`、`no-pending`、`break`、`not-idle`、`not-blindbox`、`nothing-to-undo`、`no-match`、`exhausted`、`empty`、`nothing-to-restore`（供 UI 反馈，不是键位定义）。

## 2. 托盘常驻与窗口管理

`使用/hotkeys/tray.ahk`（AutoHotkey v2）：

- `Persistent` 常驻；`TraySetIcon(A_ScriptDir "\zhouzhou.ico")`（文件存在时）；`A_IconTip := "舟粥电台 · 左键打开控制台，右键更多"`；`OnMessage(0x404, OnTrayMsg)` 处理托盘消息，`lParam = 0x202`（`WM_LBUTTONUP`）左键打开控制台。
- 菜单（`A_TrayMenu.Delete()` 后重建）：
  1. `打开控制台`（默认项 `Default`）
  2. `控制台置顶（切换）`
  3. `叠层编辑模式`
  4. `一键配置 OBS` → 运行 `启动包\一键配置OBS.cmd`
  5. `导出诊断包` → 运行 `启动包\导出诊断包.cmd`
  6. 分隔线
  7. `停止全部并退出` → 运行 `启动包\一键停止.cmd` 后 `ExitApp`
- `OpenConsole()`：用 Edge `--app=http://127.0.0.1:8787/dock/index.html --window-size=570,900 --window-position=-4000,-4000` 先在屏幕外启动，`SetTimer(FitConsole, -200)` 后探测窗口标题 `舟粥电台 · 控制台 ahk_exe msedge.exe`；读取 `hotkeys\window.txt` 的 `x,y,w,h`（校验 `w/h` 在 400–1000 / 400–1100），默认 `10,480,570,900`；随后 `Loop 16` 每 250 ms `WinMove` 连续贴合（应对 Edge 恢复旧窗/重建 HWND）。
- `OpenEditor()`：Edge `--new-window "http://127.0.0.1:8787/overlay/index.html?edit=1" --window-size=1000,1000`。
- `ToggleTop()`：`WinSetAlwaysOnTop("Toggle", "舟粥电台 · 控制台 ahk_exe msedge.exe")`。
- 注意：`FitConsole` 与 `ToggleTop` 依赖窗口标题前缀 `舟粥电台 · 控制台` 和进程名 `msedge.exe`；原生 GUI 替换后若保留自动化/托盘逻辑，必须保持可识别的窗口标题/标识，或改为直接调用 Win32/原生窗口句柄。

### 2.1 `/window/top` 与窗口置顶

- Dock 顶栏 `#pin-btn`：点击后 `POST /window/top {on}`；本地 `localStorage['bs-pin']` 记住状态；页面加载 1.5 s 后若 pinned 自动再发一次（`使用/dock/dock.js` 的 pin 逻辑）。
- 服务端 `POST /window/top` 同步调用 `powershell -NoProfile -ExecutionPolicy Bypass -File 使用/tools/pin.ps1 -On 0|1`（8 s 超时），返回 `{ok,on,windows,topped}`（`server.mjs:317`）。
- `pin.ps1`：`EnumWindows` 找可见且标题以 `舟粥电台 · 控制台` 开头的窗口，`SetWindowPos(hwnd, -1 或 -2, ..., SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE)`，再用 `GetWindowLong(-20) & 8` 检查 `WS_EX_TOPMOST`，返回 `found*100 + topped`。只匹配标题，不校验进程名；若存在同名其他窗口会一起处理。

### 2.2 `window.txt` 窗口记忆

- Dock 页面 `pagehide` 时，若 `400 ≤ outerWidth ≤ 1000` 且 `400 ≤ outerHeight ≤ 1100`，用 `navigator.sendBeacon('/window/size', {x:screenX, y:screenY, w:outerWidth, h:outerHeight})` 上报（`dock.js` 的 `pagehide` 处理）。
- 服务端 `POST /window/size`：要求 `w>200 && h>200`，写 `settings.windowBounds`，保存 `settings.json`，并调用 `writeWindowFile()` 写 `使用/hotkeys/window.txt`（`server.mjs:313`）。
- 启动读取有三处，校验略有差异：
  - `start-all.ps1`：`w 400–1000`、`h 400–1100`，且 `x ∈ (-5000,8000)`、`y ∈ (-5000,3000)` 才采用；否则默认 `10,480,570,900`。
  - `tray.ahk` 的 `FitConsole`：只校验 `w/h`，不校验 `x/y`。
  - `_common.ps1` 的 `Resize-ConsoleWindow`：直接读取四元组，不校验范围（由调用方传入）。
- 当前 `window.txt` 内容：`363,302,963,703`。该文件被 `.gitignore` 排除，不进入发行包。

## 3. 启动包脚本链路

所有 `.cmd` 文件 `chcp 65001`，标题为 ASCII（避免中文代码页解析问题）；需要管理员权限的入口先 `net session` 检测，再 `Start-Process -Verb RunAs` 重新启动自身，之后调用对应 `.ps1`。

### 3.1 `① 第一次开播.cmd` → `first-run.ps1`

1. 提权。
2. `install-deps.ps1 -NoPause`：检测 Node、AutoHotkey v2、Edge；缺失时优先 `winget`，否则直接下载安装：
   - Node：从 `https://nodejs.org/dist/index.json` 选 LTS（优先 `v20.*`，否则任意 LTS），下载 `node-<ver>-x64.msi`，`msiexec /qn /norestart`。
   - AutoHotkey：下载 `https://www.autohotkey.com/download/ahk-v2.exe`，`/S` 静默安装。
   - Edge：仅检测两个固定路径；未找到提示手动安装。
   - OBS：未运行且无 `%APPDATA%\obs-studio` 时仅提示安装，不自动装。
3. `setup.ps1 -Reset -NoPause`：重置旧直播间 ID/登录，重新填直播间、扫码登录 DyHub、检查 OBS WebSocket 接口（详见 §3.2）。
4. `start-all.ps1` 启动整套服务。
5. 结束前暂停等待回车（`-NoPause` 时跳过）。

### 3.2 `setup.ps1`（首次配置向导）

- 若 `settings.json` 不存在，从 `settings.default.json` 复制。
- `-Reset`：尝试调用 `POST http://127.0.0.1:8757/api/rooms/<oldRoom>/disconnect`；清空 `anchor.roomId/uid/name/roomIdInternal` 并写回 `settings.json`；尝试同步 `POST /settings`；若未填新 ID 则取消首次开播。
- 直播间 ID：WinForms 小窗（`System.Windows.Forms`）让用户粘贴分享链接或 ID，正则 `(\d{10,16})` 提取；写入 `settings.anchor.roomId`，默认名称“我的直播间”；写回 `settings.json`，并尝试 `POST /settings`。
- DyHub 扫码（可选）：若 8757 未监听，以 `DYHUB_HOST=127.0.0.1`、`DYHUB_COLLECTOR=lightweight` 启动 `node dist\index.js`（工作目录 `使用/tools/dyhub`），等端口 25 s；`-Reset` 时调用 DyHub `/api/accounts` 并删除各账号 `cookie/login`；`node dyhub-login.mjs start` 发起扫码；每 5 s 轮询 `/api/accounts` 的 `hasLogin/hasCookie`，最多 36 次（3 分钟）。
- OBS 接口：读取 `%APPDATA%\obs-studio\plugin_config\obs-websocket\config.json`，仅当 `server_enabled === true` 且 `auth_required !== true` 认为可用；只提示，不改 OBS 配置。

### 3.3 `② 继续开播.cmd` → `start-all.ps1`

1. 检查 Node；缺失则调用 `install-deps.ps1 -NoPause`；仍缺失则退出。
2. 检查 `使用\tools\dyhub\dist\index.js`；不存在直接报错退出（当前仓库未初始化 submodule 时就会卡在这里）。
3. `settings.json` 不存在则复制默认；`anchor.roomId` 为空则调用 `setup.ps1 -NoPause`。
4. **Node 服务**：若 127.0.0.1:8787 未监听，用 `Start-ProcessLogged` 以 `cmd /c` 后台启动 `node server\server.mjs`（工作目录 `使用\`，日志 `使用\日志\server-YYYYMMDD.log`），等待端口 15 s。
5. **热键 + 托盘**：检查 AHK 可用性；按进程命令行分别匹配 `baishou` 与 `tray.ahk`，未运行则启动；1 s 后确认两个进程都在。
6. **DyHub 弹幕源**：若 127.0.0.1:8757 未监听，设置 `DYHUB_HOST=127.0.0.1`、`DYHUB_COLLECTOR=lightweight` 后台启动 `node dist\index.js`（工作目录 `使用\tools\dyhub`，日志 `使用\日志\dyhub-YYYYMMDD.log`），等待 25 s；端口就绪且配置了房间时执行：
   - `node tools\dyhub-connect.mjs <room>`（确保账号并以房间 ID 连接）
   - `node tools\e2e-danmaku.mjs register`（向 DyHub 注册 Webhook `http://127.0.0.1:8787/ingest/danmaku`，带 `settings.dyhubSecret`）
   - 查 `/api/accounts` 判断是否登录态，输出“已登录/游客态”。
7. **控制台**：读取 `window.txt`（带范围校验）或默认 `10,480,570,900`；用 Edge `--app=http://127.0.0.1:8787/dock/index.html?v=<Unix秒> --window-size=<w,h> --window-position=<x,y>` 启动；1.2 s 后 `Resize-ConsoleWindow` 用 Win32 `EnumWindows` 找到标题以 `舟粥电台 · 控制台` 开头的可见窗口并 `MoveWindow` 到记录位置。Edge 不存在时提示手动访问 `http://127.0.0.1:8787/dock`。
8. **OBS（可选）**：仅当 `obs64` 正在运行且 obs-websocket 配置 `server_enabled=true && auth_required!==true`：
   - `node tools\obs-ws.mjs add-overlay`
   - `node tools\obs-ws.mjs refresh 舟粥电台叠层`
   - `node tools\obs-ws.mjs vcam` 查询；未 `outputActive:true` 则 `vcam start`
   - 不启动 OBS，不修改 OBS 其他来源/画布设置。
9. 等 3 s 后 `GET /health` 汇总服务、DyHub、房间状态、客户端连接数，并打印开播流程提示。

### 3.4 `一键配置OBS.cmd` → `configure-obs.ps1`

- 前置：OBS 进程 `obs64` 必须正在运行；obs-websocket 配置必须免密启用（同上判断），否则提示并退出，脚本不会替你修改 OBS 配置。
- 若带 `-ApplyVideo` 参数（`.cmd` 默认不带）：先 `obs-ws.mjs vertical`，即把画布/输出设为 1080×1920@60、更新“背景/舟粥电台叠层”源尺寸并 `StartVirtualCam`；这是可选开发开关，不是默认“一键配置OBS”行为。
- 默认只做：`obs-ws.mjs add-overlay`（缺失时添加，存在时只更新设置并保留用户摆放/裁切）+ `obs-ws.mjs refresh 舟粥电台叠层`；随后读 `%APPDATA%\obs-studio\global.ini` 的 `BrowserHWAccel` 并提示 true/false/未读到；`Start-Sleep 8` 后 `POST http://127.0.0.1:8787/obs/sync-bounds`，等待叠层上报并让 OBS 源缩到组件范围。
- `add-overlay` 创建的浏览器源名固定为 `舟粥电台叠层`，`inputKind: browser_source`，设置：
  - `url: http://127.0.0.1:8787/overlay`
  - `width/height`: 当前 OBS 画布尺寸（数值，不能是字符串）
  - `shutdown_when_not_visible: false`
  - `reroute_audio: false`
  - `restart_on_activate: true`
  - `css: 'body { background-color: rgba(0,0,0,0) !important; }'`
  - `webpage_control_level: 0`
  - 新建时把 sceneItem transform 归零（position 0,0、alignment 5、boundsType NONE、scale 1）；已存在时保留位置/裁切。

### 3.5 `一键停止.cmd` → `stop-all.ps1`

1. `POST http://127.0.0.1:8787/shutdown`（3 s 超时）请求服务优雅退出并保存本场；等 800 ms。
2. 结束所有 `AutoHotkey64` 进程（`Stop-Process -Force`），等 1 s 并报告。
3. 查找监听 `127.0.0.1:8757` 的 PID，若其命令行匹配 `node` 则强制停止；否则不杀。
4. `Close-ConsoleWindows`：`EnumWindows` 关闭所有标题以 `舟粥电台` 开头的窗口（`PostMessage WM_CLOSE`），包括控制台/编辑器等。
5. 不主动关闭 OBS、直播伴侣、DyHub 以外的其他进程。

风险提示：会杀掉本机所有 AutoHotkey v2 脚本，不仅 `baishou.ahk/tray.ahk`；若用户同时运行其他 AHK 脚本会被误杀，原生应用应改为按 PID/句柄精确管理。

### 3.6 `导出诊断包.cmd` → `diagnose.ps1`

- 生成 `%TEMP%\zz-diag-<stamp>`，压缩到 `使用\诊断包-<stamp>.zip`，完成后打开资源管理器选中文件。
- 内容：`日志/` 全量复制；`配置/settings.json`（把 `dyhubSecret` 替换为 `<redacted>`）；`配置/library.json`（若存在，未脱敏）；`sessions/` 最近 3 个 `.jsonl`；`环境信息.txt`（时间、OS、Node/AHK/Edge 版本、OBS 是否运行、8787/8757 端口、`/health` JSON、`http://127.0.0.1:8757/api/rooms` JSON、OBS WebSocket 配置原文、相关进程计数）。
- **隐私/安全发现**：`OBS websocket config` 被原样写入诊断包，如果 OBS 配置了 `server_password` 会泄露；`library.json` 与最近 3 场事件日志可能含观众昵称/弹幕/点歌内容；日志可能含房间 ID、账号状态等。诊断包仅适合发给可信开发者，原生应用应默认脱敏更多字段（密码、cookie、房间号、观众昵称等）。

### 3.7 `打包发行.cmd` → `pack.ps1`

- `robocopy 使用 <Stage> /E`，排除：`日志`、`.git`、`sessions`、`archive`、`使用\tools\dyhub\data`、`使用\诊断包`；排除文件 `settings.json`、`*.log`、`*.jsonl`。
- 复制 `settings.default.json` 为 `server\data\settings.json`；复制 `README-安装说明.md` 到包根；`Compress-Archive` 成 `dist\舟粥电台-发行包-<stamp>.zip`。
- 校验 zip：检查 `accounts/`、`edge-profile`、`sessions/`、非 `server/data/` 下的 `/data/` 路径；若 `server/data/settings.json` 中匹配到 `roomId` 数字或 `dyhubSecret: bs-...` 则标记 `(personal config!)`。
- **隐私/安全发现**：当前排除规则未排除 `使用/server/data/library.json`（若存在）、`使用/server/data/frames/art_*`（用户上传唱片图）、`使用/server/data/bg.jpg` 等潜在个人数据；校验正则只检查 `server/data/settings.json`，且把 `server/data/` 下所有文件视为允许。原生发行/打包脚本应显式排除所有用户数据目录（或仅白名单打包默认资产）。

### 3.8 其他脚本

- `打包发行.cmd` / `导出诊断包.cmd` / `一键配置OBS.cmd` 不提权；`② 继续开播`、`① 第一次开播`、`一键停止` 提权。
- `_common.ps1`：定义 `$Use`、`$Tools`、`$Logs`、`$Node`（PATH 中 node，否则 `C:\Program Files\nodejs\node.exe`）、`$Ahk`（PATH 中 `AutoHotkey64`，否则 `C:\Program Files\AutoHotkey\v2\AutoHotkey64.exe`）、`$Edge`（x86/Program Files 两路径）；`Start-ProcessLogged` 用 `cmd /c` 追加日志到按天文件；`Test-Port` 只匹配 `127.0.0.1:<port> ... LISTENING`；`Resize-ConsoleWindow`/`Close-ConsoleWindows` 通过内联 C# P/Invoke 实现。
- `使用/tools/dyhub-connect.mjs`：通过 DyHub HTTP API `http://127.0.0.1:8757` 获取/创建账号（优先名“主播账号”、已登录账号或第一个；否则创建 `guest`），`POST /api/rooms/connect {roomId, accountId}`。
- `使用/tools/dyhub-login.mjs`：`start` 时创建/复用“主播账号”，`POST /api/accounts/<id>/login {}` 发起扫码；`status` 每 5 s 轮询最多 24 次，判断 `hasLogin/hasCookie`。
- `使用/tools/e2e-danmaku.mjs`：`register` 调 `POST http://127.0.0.1:8757/api/webhooks` 注册 `http://127.0.0.1:8787/ingest/danmaku` 与 `settings.dyhubSecret`；`fake` 用 HMAC-SHA256 构造测试弹幕并调用 `/ingest/danmaku`，同时验证错误签名。
- `使用/tools/resolve-link.mjs`：跟随最多 6 次重定向，从 URL/页面提取 `live.douyin.com/<digits>` 或 `web_rid`；需要外网访问抖音。
- `使用/tools/smoke.mjs`：Phase 1 冒烟脚本，直接调用 `/action`、`/library`、`/state`、`/recap` 验证基本流程（会改动当前状态，生产数据慎用）。

## 4. OBS WebSocket 工具矩阵（`使用/tools/obs-ws.mjs`）

- 协议：obs-websocket v5，`op` 0/1/2/6/7；`obsAuth` 按 `base64(sha256(base64(password)+salt)+challenge)` 计算；配置从 `%APPDATA%\obs-studio\plugin_config\obs-websocket\config.json` 读取；可用环境变量 `OBS_WS_URL`（默认 `ws://127.0.0.1:<server_port||4455>`）、`OBS_WS_PASSWORD` 覆盖；连接超时 6 s；退出前 `process.exit(0)`。
- 运行依赖：Node 全局 `WebSocket`、`fetch`、top-level await、`node:fs/crypto`；零 npm 依赖。注意 README 写 Node 20+，但全局 `WebSocket` 在 Node 20 可能需实验开关，实际建议 Node 22+（本机 Node 24.24.0）。
- 实际实现的命令分支（按源码）：

| 命令 | 作用 | 启动脚本是否使用 |
| --- | --- | --- |
| `probe` | `GetVersion/GetVideoSettings/GetSceneList/GetSceneItemList`，列出来源与画布 | 开发/诊断 |
| `add-overlay [w] [h]` | 在当前场景创建或更新浏览器源 `舟粥电台叠层`；新建时归零 transform，已有源保留位置/裁切 | `start-all`、`configure-obs` |
| `refresh [name...]` | `PressInputPropertiesButton(refreshnocache)`，默认刷新 `舟粥电台叠层` 和 `背景` | `start-all`、`configure-obs`（显式传叠层名） |
| `vcam [start|stop]` | 查询/启动/停止 OBS Virtual Camera | `start-all` |
| `verify` | 列出来源、启停状态、尺寸与设置（调试） | 开发 |
| `cleanup` | 移除名为 `浏览器` 的来源并重置叠层 transform（历史清理） | 开发 |
| `active` | 查询来源活动状态、场景项 transform、OBS stats、推流状态 | 开发 |
| `kinds` / `devices` | 列出输入类型 / 摄像头与麦克风设备（`devices` 会临时创建再删除输入） | 开发 |
| `addcam [cam] [mic]` | 创建/更新“摄像头”“麦克风”输入并排序（叠层在最上） | 历史/开发 |
| `green` | 创建/调整“绿幕底”颜色源并置底 | 历史/开发 |
| `projector [type]` | `OpenVideoMixProjector` 打开节目投影窗口 | 历史/开发 |
| `bg` | 创建/更新 `背景` 浏览器源（`http://127.0.0.1:8787/bg`）并置底 | 开发/历史 |
| `snow [file]` | 若本地雪花特效 HTML 存在，创建/更新 `雪花特效` 浏览器源并放到叠层下面；默认路径 `开发/资产/obs-snow-effects-v3-free/...html`，本机不存在则返回 `skipped` | 非启动链路；仅手工调用 |
| `vertical [W H fps]` | `SetVideoSettings` 1080×1920@60，更新背景/叠层源尺寸并 `StartVirtualCam` | 仅 `configure-obs.ps1 -ApplyVideo`（`.cmd` 默认不传） |
| `shot [source] [file]` | `GetSourceScreenshot` 保存 PNG | 开发 |
| `toggle <name> [off]` | `SetSceneItemEnabled` 切换来源启停 | 开发 |

> 注：文件头注释提到的 `status` 分支在当前源码中不存在；迁移/重写时应以实际行为为准，不要承诺 `status` 命令。

## 5. 外部依赖清单

| 依赖 | 用途 | 获取/检测方式 | 备注 |
| --- | --- | --- | --- |
| Node.js | 运行 `server.mjs`、DyHub、工具脚本 | `node` 或 `C:\Program Files\nodejs\node.exe`；缺失时 `install-deps.ps1` 用 winget 或 Node 官方 LTS MSI（优先 20.x） | 实测 Node v24.24.0；`obs-ws.mjs` 的全局 WebSocket 需较新 Node（建议 22+，需在 20 上验证） |
| AutoHotkey v2 | `baishou.ahk` 全局热键、`tray.ahk` 托盘 | `AutoHotkey64` 或 `C:\Program Files\AutoHotkey\v2\AutoHotkey64.exe`；缺失时 winget 或 `ahk-v2.exe /S` | 需要管理员权限注册全局热键/托盘；停止脚本会杀所有 AutoHotkey64 |
| Microsoft Edge | 控制台 `--app` 窗口、编辑器窗口 | 固定检测 `C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe` 或 `C:\Program Files\Microsoft\Edge\Application\msedge.exe` | 原生目标要求主应用不再依赖 Edge/WebView2 |
| OBS Studio | 浏览器源叠层、虚拟摄像头、obs-websocket | 需用户自行安装；脚本仅检测 `obs64` 与 `%APPDATA%\obs-studio` | 本机审计时未运行；需要启用 WebSocket 且免密；`BrowserHWAccel` 影响性能 |
| obs-websocket v5 | OBS 控制接口 | OBS 自带插件；配置文件 `%APPDATA%\obs-studio\plugin_config\obs-websocket\config.json` | 脚本不修改配置；支持可选密码环境变量 |
| DyHub | 抖音弹幕采集与 Webhook 中转 | git submodule `使用/tools/dyhub`，固定 `441276b`；`start-all` 要求 `dist\index.js` | 当前工作区 submodule 未初始化（目录空）；需 `git submodule update --init --recursive` 并按其上游构建/发行说明取得 `dist`；登录 cookie 存于 DyHub `data`，不入库/发行包 |
| PowerShell 5.1+ / .NET WinForms | 启动/停止/诊断/配置脚本、`setup.ps1` 输入框、`Add-Type` P/Invoke | Windows 10/11 自带 | 中文路径/编码已在原项目踩坑；原生应用应去除该依赖 |
| 网络（首次配置/登录/导入） | 下载 Node/AHK、抖音扫码、曲库导入 | `Invoke-WebRequest`/`fetch` | 离线环境无法自动装依赖或扫码；导入功能需要外网 |
| `开发/资产/obs-snow-effects-v3-free` | 可选“雪花特效”源 | 本地文件，不在仓库/发行包 | 未读取其代码；不可随原生应用分发，遵守其禁止 AI 读取与再分发条款（见许可证报告） |

## 6. 原生应用需要保持/改进的契约

**必须保持的行为语义**

- 八个动作名及默认键位：`F1 startNext`、`F2 break`、`F3 draw`、`F4 undo`、`F5 resingOrSkip`、`F6 approve`、`F7 reject`、`F9 toggleHidden`；热键仅发 `{name}` 到动作层，不在热键层写业务逻辑。
- 托盘入口能力：打开控制台、切换置顶、打开叠层编辑、运行 OBS 配置、导出诊断包、停止全部并退出；左键默认打开控制台。
- 窗口尺寸/位置记忆（`window.txt` 语义）与控制台置顶（`/window/top` 语义）。
- 启动顺序与端口：服务 8787 → 热键/托盘 → DyHub 8757 → 连接房间 + 注册 Webhook → 控制台 → 可选 OBS 叠加层/虚拟摄像头；日志按天落在 `使用/日志/`。
- 首次配置的“重置直播间/登录”与免密 obs-websocket 检测；不擅自改 OBS 其他来源/分辨率。

**原生实现应修复/明确的问题**

1. 用原生进程/句柄管理替代 AHK 的“按标题查找”和 `stop-all` 杀全部 AutoHotkey64；避免误杀无关脚本与窗口。
2. 用原生窗口 API/应用内嵌面板替代 Edge `--app`、`msedge.exe` 标题匹配与 WinForms；同时保留窗口位置/尺寸记忆与置顶状态。
3. 诊断包默认脱敏 OBS WebSocket 密码、观众昵称/弹幕、房间 ID、cookie 等；不要原样打包 `library.json`/`sessions`。
4. 发行打包采用白名单资产，显式排除 `library.json`、`frames/art_*`、`bg.jpg`、用户上传、设置、会话、日志与 DyHub data。
5. 明确 Node 版本下限（`obs-ws.mjs` 全局 WebSocket 与 Node 20 声明的差异），或原生重写 OBS 客户端时直接使用 Rust WebSocket 实现。
6. DyHub 仅作为过渡期兼容外部组件；启动前检测缺失并给出可操作的安装/构建指引，避免静默卡死。
