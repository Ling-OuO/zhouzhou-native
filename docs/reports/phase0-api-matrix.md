# Phase 0 HTTP / SSE / 静态资源兼容矩阵

| 项目 | 值 |
| --- | --- |
| 审计基线 | `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108` |
| 主入口 | `使用/server/server.mjs:287-351` |
| 监听 | `127.0.0.1:${PORT ?? 8787}`（仅本机） |
| 通用行为 | 路由按 `req.url.split('?')[0]` 匹配；全局设置 `access-control-allow-origin: *` 与 `access-control-allow-private-network: true`；`OPTIONS *` 返回 `204`，允许 `GET,POST,OPTIONS` 与头 `content-type,x-dyhub-signature` |
| 请求体 | `readRawBody` 上限为字符串长度 `>1e6`，超限 `req.destroy()` 并抛错；`readBody` 解析失败抛 `invalid json`，最终通常为 `500`（不是 `400`） |
| 兜底 | 未匹配路由 `404 {"error":"not-found","url":...}`；未捕获异常 `500 {"error":"internal","message":...}` |

## 1. 路由总表

| 方法与路径 | 请求 | 成功响应 | 失败/边界 | 副作用与说明 |
| --- | --- | --- | --- | --- |
| `OPTIONS *` | 任意 | `204`，allow-methods/headers | — | 全局 CORS 预检；无响应体 |
| `POST /shutdown` | 任意/空 | `200 {"ok":true,"bye":true}` | — | 50ms 后 `process.exit(0)`；无鉴权，仅本机 |
| `GET /fonts/manifest` | — | `200` JSON 数组（`server/fonts/manifest.json`，缺失为 `[]`） | 文件解析失败回退 `[]` | 只读 |
| `GET /fonts/system` | — | `200` 字体名称字符串数组 | 查询失败返回 `[]` | 查 HKLM/HKCU 注册表、GBK 解码、清洗去重、中文排序；进程内缓存 |
| `GET /frames` | — | `200` 文件名数组 | 目录缺失返回 `[]` | 仅返回 `.png/.webp/.jpg`（不区分大小写） |
| `POST /frames` | JSON `{name?,data}` | `200 {"ok":true,"name":sanitizedName}` | `200 {"ok":false,"error":...}`（始终 200） | 清洗 `name`（非 `[\w.\-]` 替换 `_`，截 60）；去 data URL 前缀；base64 解码；<100 字节报 `empty`；写 `DATA/frames/<name>` |
| `GET /backup` | — | `200 {version:1,exportedAt:ISO,settings,library}` | — | 导出含 `dyhubSecret`；不含 sessions/library.log |
| `POST /backup` | JSON `{settings,library?}` | `200 {"ok":true,"songs":n}` | `200 {"ok":false,"error":"bad backup"}`；解析错误走 500 | `settings` 必须为真；根层浅合并；若 `library.songs` 是数组则整体替换；写 `settings.json`、`library.json`；`push()` |
| `GET /deco/manifest` | — | `200` JSON（缺失 `[]`） | — | 读 `server/deco/manifest.json` |
| `GET /bg/image` | — | `200` 图片（`bg.jpg/jpeg/png/webp` 首个存在） | `404` 空体 | `cache-control:no-store`，CORS `*` |
| `GET /health` | — | `200` 健康对象（见 §2） | — | 触发 `ahkRunning`、`obsStatus`、`probeDyhub`；后者可能启动后台重连/Webhook 自愈 |
| `GET /state` | — | `200 {state,timers,last,serverTime}` | — | 每次全量 `fold`；向队列/当前项注入 `credit`/`cue` |
| `GET /events` | SSE | `200 text/event-stream`；`retry: 2000` + 初始 `state` 帧 | 连接异常断开 | 加入 SSE 客户端集合；15s 心跳；无 `Last-Event-ID` |
| `POST /action` | JSON `{name,args?}` | `200`（见 §3） | `409`（动作错误）；JSON 错误走 500 | 动作事件追加、SSE `action` + `state`；部分动作写 settings/归档/重置 |
| `POST /ingest/danmaku` | 原始 JSON body + headers | **始终 `200`**（见 §4） | JSON 解析错误也 200 `{ok:false,error:'invalid-json'}` | HMAC、适配器、路由、事件追加、统计、`push()` |
| `POST /library/import` | JSON `{url}` | `200 {ok:true,provider,name,total,added,skipped}` | `200 {ok:false,error}`（始终 200） | 抓网易云/QQ 歌单；按归一化歌名去重；写入 `library.json`；**不写 `library.log`** |
| `GET /library` | — | `200` 完整 `{songs:[...]}` | — | 只读内存曲库 |
| `POST /library` | JSON `{op,...}` | `200`（见 §5） | `400`；解析错误走 500 | 增删改/批量；成功写 `library.json`、追加 `library.log`、`push()` |
| `GET /settings` | — | `200` settings 对象 | — | 只读内存 settings |
| `POST /settings` | JSON patch | `200` 完整 settings | 解析错误走 500 | 根层浅合并；`style/statusTexts` 深合并；写盘、`push()`；layout→`scheduleFit()`；hotkeys→重写 `keys.ahk` 并重启 AHK；**不写事件** |
| `POST /window/size` | JSON `{x,y,w,h}` | `200 {"ok":true}` | 条件不满足时仍 200 但无副作用 | 仅 `w>200 && h>200` 时取整保存 `settings.windowBounds`、写 `window.txt` |
| `POST /layout/bounds` | JSON `{x,y,w,h}` | `200 {"ok":true}` | 条件不满足时仍 200 但无副作用 | 仅 `w>0 && h>0` 时设置 `lastBounds` 与 `settings.layout.bounds`；异步写盘；1.5s 防抖贴合 OBS |
| `POST /fix/reconnect` | 任意 | `200`（实际通常 `{"ok":true}`，见 §6） | — | 清零重连/Webhook 检查时间并调用 `probeDyhub()`；可能因 5s 缓存不立即发网 |
| `POST /obs/sync-bounds` | 任意 | `200 {ok:true,bounds,fit}` | 异常也 `200 {ok:false,error}` | `lastBounds` 为空则 `fit:null`；否则调用 `fitOverlaySource(lastBounds)` |
| `POST /window/top` | JSON `{on}` | `200 {ok:true,on,windows,topped}` | 异常 `200 {ok:false,error}` | 执行 `powershell tools/pin.ps1 -On 1/0`；解析 stdout 数值（`/100` 与 `%100`） |
| `GET /settings/defaults` | — | `200` `settings.default.json`（缺失 `{}`） | — | 只读 |
| `GET /recap` | — | `200 text/markdown; charset=utf-8` | — | 用 `state()` + `deriveTimers()` + `log.get().sessionId` 生成；无 JSON 包装，全局 CORS/private-network 头仍由 `setHeader` 保留 |
| `GET /` | — | `302 Location: /dock` | — | 不保留 query |
| `GET/ANY /overlay`、`/dock`、`/bg` | 可带 query | `302 Location: /.../index.html?<原 query>` | — | 显式保留 query（用于叠层偏移参数） |
| `* /overlay/*` | 任意方法 | 静态文件 200/304 | 403 路径越界；404 缺失 | 映射 `使用/overlay/` |
| `* /dock/*` | 任意方法 | 静态文件 200/304 | 同上 | 映射 `使用/dock/` |
| `* /shared/*` | 任意方法 | 静态文件 200/304 | 同上 | 映射 `使用/server/lib/`（浏览器共享 reducer） |
| `* /bg/*` | 任意方法 | 静态文件 200/304 | 同上 | 映射 `使用/server/bg/` |
| `* /fonts/*` | 任意方法 | 静态文件 200/304 | 同上 | 映射 `使用/server/fonts/` |
| `* /deco/*` | 任意方法 | 静态文件 200/304 | 同上 | 映射 `使用/server/deco/` |
| `* /frames/*` | 任意方法 | 静态文件 200/304 | 同上 | 映射 `DATA/frames/` |

### 1.1 静态文件细节（`server.mjs:255-275`）

- 静态前缀按数组顺序匹配：`/overlay/`、`/dock/`、`/shared/`、`/bg/`、`/fonts/`、`/deco/`、`/frames/`。
- `decodeURIComponent` 后 `normalize`，去掉开头的 `../` 或 `..\`；空相对路径回退 `index.html`；最终 `join(dir, rel)` 必须 `startsWith(dir + sep)`，否则 `403` 空体。
- 未找到返回 `404` 文本 `not found`。
- MIME 表含 `.webp/.html/.js/.mjs/.css/.json/.svg/.png/.ttf/.otf/.woff2`；未知扩展名 `application/octet-stream`。
- 字体/图片（`.ttf/.otf/.woff/.woff2/.png/.webp/.jpg/.jpeg`）长期缓存：`public, max-age=31536000, immutable`，不发 ETag。
- 其它静态资源：`cache-control: no-cache`；发 `ETag: "<sizeHex>-<mtimeMsHex>"`；`If-None-Match` 完全相等返回 `304`。
- 静态分支**不检查 HTTP 方法**，任意方法都可能返回文件内容（由 Node 对 HEAD 等做底层处理）。

## 2. `GET /health` 响应字段

`server.mjs:302-304`：

```json
{
  "ok": true,
  "ahk": false,
  "obs": {"reachable": false},
  "lastEventAt": 1798540472922,
  "lastActionAt": 1798540000000,
  "lastDanmakuAt": {"userscript": null, "dyhub": null},
  "dedupDropped": 0,
  "danmaku": {
    "accepted": 0, "auto": 0, "pending": 0, "ignored": 0,
    "duplicate": 0, "roomBlocked": 0, "lastDecision": null
  },
  "dyhub": {"reachable": true, "status": "live", "step": "listening", "msgs": 0, "startedAt": 123},
  "clients": 0,
  "sessionId": "2026-12-29_183030",
  "anchor": "10000000001"
}
```

- `ahk`：`tasklist` 检查 `AutoHotkey64.exe`，10 秒缓存。
- `obs`：`obsReachable()` 后查询 `GetSceneList/GetSceneItemList/GetVirtualCamStatus`，10 秒缓存；成功时含 `scene/overlay/overlaySize/vcam`。
- `dyhub`：5 秒缓存；不可达 `{reachable:false,status:'unknown',msgs:0,step:'',startedAt:null}`；可能附加 `lastReconnectResult/webhook/webhookReRegistered`。
- `lastEventAt`：当前场日志最后一条事件的 `t`，空场为 `null`。
- `lastActionAt`：任意 `/action` 调用（含失败动作）都会先更新（`server.mjs:99`）。
- `lastDanmakuAt`：进入 `/ingest/danmaku` 并识别 source 后即更新，早于 HMAC/适配器校验。
- `danmakuStats` 初始只有 6 个计数键与 `lastDecision`；`per-user-cap`/`duplicate-song` 会动态新增键；适配器 `null` 只加 `ignored` 不更新 `lastDecision`；坏签名不计数。

## 3. `POST /action` 动作矩阵

响应约定：

- 成功：HTTP `200`，普通动作 `{ok:true,events:[...]}`；`reset` `{ok:true,reset:true}`；`restore` `{ok:true,restored:true}`；`dismissRestore` `{ok:true}`。
- 失败：HTTP `409`，`{ok:false,error:"<code>"}`（`unknown-action` 还带 `name`）。
- 每次调用先设 `lastActionAt=Date.now()`（包括随后失败）。

| `name` | `args` | 事件/效果 | 额外服务端副作用 |
| --- | --- | --- | --- |
| `reset` | — | 不调用 reducer；归档当前场、开新场、写 `session_new` | `push()`；清空/替换 `last`；默认 `keepLast=false` |
| `restore` | — | 归档当前场、复制上一场、追加 `session_restore` | 无上一场返回 `409 nothing-to-restore`；成功后 `push()` |
| `dismissRestore` | — | 不写事件 | 清除 `last`，写 `.last-dismissed`；`push()` |
| `startStream` | — | `session_start` | 若 `state().endedAt` 先 `reset(keepLast:true)` 再继续 |
| `endStream` | — | `session_end`（需 `startedAt && !endedAt`） | 写 `settings.autoStartBlockedAt` 并落盘 |
| `F1` | — | idle→`song_start`（必要时先 `session_start`）；singing→`song_finish` | 若已结束先 `reset(keepLast:true)` |
| `F2` | — | `break_start` / `break_end` | — |
| `F3` | — | `blindbox_draw`（由 `blindDraw` 注入随机） | — |
| `F4` | — | `undo{targetSeq}` | 用当前日志计算可撤销目标 |
| `F5` | — | singing→`song_resing`；idle→`song_skip` | — |
| `F6`/`approve` | 可选 `requestId`；缺省最早 pending | `request_approve` | `approve` 在已结束场次会先 `reset`；**`F6` 不在重置白名单** |
| `F7`/`reject` | 可选 `requestId` | `request_reject` | — |
| `addSong`/`addBlindbox` | `value` | `queue_add{kind,value}` | 若已结束先 `reset(keepLast:true)` |
| `removeItem` | `itemId` | `queue_remove{itemId}` | 无存在性校验 |
| `moveItem` | `itemId,toIndex` | `queue_move` | 无存在性校验 |
| `endSession` | — | `session_end` | 无 `not-live` 校验；写 `autoStartBlockedAt` |
| `renameItem` | `itemId,title` | `queue_rename` | — |
| `toggleHidden` | — | `overlay_hidden` | — |
| `updateSettings` | `patch` | `settings_update` | 服务端根层浅合并 settings 并写盘；**不深合并 `style/statusTexts`** |
| 其它 | — | — | `409 unknown-action` |

成功追加事件后：`endStream/endSession` 写阻塞时间；广播 SSE `action {name,at}`；若 `updateSettings` 写 settings；`push()` 广播完整 `state`。

### 3.1 已结束场次的自动重置白名单

`server.mjs:106-110` 实际白名单：`startStream`、`F1`、`addSong`、`addBlindbox`、`approve`。

- 命中且 `state().endedAt` 为真：先 `log.reset(Date.now(),{keepLast:true})` 并 `push()`，再重新 `state()` 应用动作。
- 未包含 `F6`、`endSession`、`restore` 等。`F6` 会在已结束场次上直接通过 pending；`approve` 会重置后因新场无 pending 返回 `no-pending`，旧 pending 留在归档场。

## 4. `POST /ingest/danmaku` 响应矩阵

`server.mjs:202-220,308`；始终返回 HTTP `200`：

| 情形 | 响应体 | 计数/副作用 |
| --- | --- | --- |
| JSON 解析失败 | `{ok:false,error:"invalid-json"}` | 不更新 `lastDanmakuAt` |
| 解析成功 | 先判定 source：仅 `body.source==='userscript'` 为 `userscript`，其它全部按 `dyhub` | `lastDanmakuAt[source]=Date.now()` |
| DyHub secret 非空且签名错 | `{ok:false,error:"bad-signature"}` | 不增加 `danmakuStats`，不落事件 |
| 适配器返回 `null` | `{ok:true,ignored:true}` | `danmakuStats.ignored++`；`lastDecision` 不变 |
| 路由 `ignored` | `{ok:true,decision:"ignored"}` | `ignored++` |
| 路由 `duplicate` | `{ok:true,decision:"duplicate"}` | `duplicate++`、`dedupDropped++` |
| 路由 `room-not-allowed` | `{ok:true,decision:"room-not-allowed"}` | `roomBlocked++` |
| 路由 `locked` | `{ok:true,decision:"locked"}` | `locked` 动态计数键 |
| 路由 `per-user-cap` | `{ok:true,decision:"per-user-cap"}` | 动态计数键 |
| 路由 `duplicate-song` | `{ok:true,decision:"duplicate-song"}` | 动态计数键 |
| 路由 `auto` | `{ok:true,decision:"auto",events:[request_auto]}` | `auto++`、`accepted++`、追加事件、`push()` |
| 路由 `pending` | `{ok:true,decision:"pending",events:[request_in]}` | `pending++`、`accepted++`、追加事件、`push()` |

说明：

- 缺少 `roomId` 时用 `settings.anchor.roomId` 补齐（`server.mjs:209-210`）。
- DyHub 校验规则：`type==='chat'`；`data.content` 去 `[...]` 表情占位后 trim；纯表情/空文本返回 `null`；`fansClub.level` 可转数字则生成 badge；昵称截 40；`ts=Number(body.ts)||Date.now()`；`roomId` 转字符串或空。
- 油猴校验规则：必须 `source==='userscript'`、非空 `text`、**必须存在 `badge` 字段且不能为 `undefined`**（可为 `null`）；`badge.level` 可转数字则归一化，否则 badge 为 `null`；昵称截 40。
- HMAC：`x-dyhub-signature` 必须匹配 `sha256=<hex>`；对原始 body 计算 HMAC-SHA256，`timingSafeEqual`；`secret` 为空时直接通过。
- 路由顺序：房间硬约束（`anchor.roomId` 存在且 input 有 roomId 且不等）→ `state.locked` → 指令解析 → 3 秒去重 → 每人上限 → 重复歌策略 → 自动通过判定。
- 去重 Map 上限 200（淘汰最早 key）；key 为 `nick + '\0' + kind:value`，不是原始文本；同一人不同指令 kind/value 不互判重复。
- 重复歌策略仅对 `kind==='song'` 生效，且比较 `queue + pending` 中已有歌曲标题（`title || value`，归一化大小写/空白/标点）。
- 自动通过：`autoApproveEnabled !== false`、`badge` 非空、`autoApproveLevel < 999`、`level >= threshold`、且若 `autoApproveFanClubOnly` 为真则 `level > 0`。
- `queueMax` 只影响 `request_in.full`，不会拒绝请求。

## 5. `POST /library` 操作矩阵

`server.mjs:158-173,311`：

| `op` | 输入 | 成功响应 | 失败响应（HTTP 400） | 说明 |
| --- | --- | --- | --- | --- |
| `add` | `title` 必填；`tags[]`；`artist/lyricist/composer/cue` | `{ok:true,count}` | `{ok:false,error:"empty"}` | 生成 `nextId`；title 不截断；tags trim/去空；缺失字段存空字符串 |
| `update` | `id` 必须存在；可选各字段 | `{ok:true,count}` | `{ok:false,error:"not-found"}` | 空 title 更新也不报错；即使没提供可改字段也会 `changed=true` 写盘/日志 |
| `delete` | `id` 必须存在 | `{ok:true,count}` | `{ok:false,error:"not-found"}` | 从数组 splice |
| `bulk` | `text`：每行 `歌名 | 标签1, 标签2` | `{ok:true,count}` | 空文本 `{ok:false,count}` | 解析后每个条目用 `nextId(library)` 覆盖临时 ID；支持 `,，、` 分隔标签 |
| 其它 | — | — | `{ok:false,error:"unknown-op"}` | — |

成功变更后写 `library.json`、追加 `library.log` 一行 `{t,op,body}`（异常被 catch 忽略）、`push()`。`library.json` 中 `tags` 外的字段由 add/update/import 写入。

### 5.1 `POST /library/import`

- URL 含 `163.com`：提取 `playlist/<id>` 或 `?id=`，POST 网易云 API；取 `playlist.name` 与 `tracks[].name/ar[].name`。
- URL 含 `y.qq.com`：提取 `playlist/<id>` 或 `disstid/id`，必要时先跟随重定向；GET QQ API；兼容 JSON/JSONP；取 `cdlist[0].dissname` 与 `songlist[].songname/singer[].name`。
- 其它 URL 抛错；网络超时各 12 秒；响应始终 `200`，错误体 `{ok:false,error}` 截 120 字符。
- 按 `normTitle` 去重；新增项 `{id,title(截60),tags:[playlistName截12],artist,lyricist:'',composer:'',cue:''}`。
- 仅在 `added>0` 时写 `library.json` 并 `push()`；**不追加 `library.log`**。

## 6. `/fix/reconnect`、OBS 与窗口接口细节

### 6.1 `/fix/reconnect` 实际缺陷

`probeDyhub()` 返回扁平对象 `dyhubProbe.data`（`server.mjs:39-71`），但路由写成：

```js
json(res, 200, { ok: true, dyhub: d.data });
```

`d.data` 为 `undefined`，`JSON.stringify` 会省略该键，实际响应通常为 `{"ok":true}`。此外 `probeDyhub()` 先检查 5 秒缓存（`40` 行）；在缓存窗口内调用 `/fix/reconnect` 虽清零 `lastReconnect/lastWebhookCheck`，仍会直接返回缓存，不触发网络重连或 Webhook 检查。

### 6.2 OBS 贴合链路

- 触发：`POST /layout/bounds` → `scheduleFit()` 1.5s 防抖；`POST /settings` 且 patch 含 `layout` → `scheduleFit()`；启动 2.5s 后若 `settings.layout.bounds` 存在则恢复并触发。
- `scheduleFit` 条件：`settings.overlayFit !== false`、`lastBounds` 存在、`obsReachable()` 为真；将 bounds 四舍五入到 4px 网格；与 `lastFitInput` 各边差 <8px 时跳过。
- `/obs/sync-bounds` 不走防抖/缓存，直接对 `lastBounds` 调用 `fitOverlaySource`；若尚未上报 bounds，`lastBounds` 为 `null`，返回 `{ok:true,bounds:null,fit:null}`。
- `fitOverlaySource`（`obs.mjs:22-47`）：读取 OBS 视频设置；按 `baseWidth/1080`、`baseHeight/1920` 缩放 bounds 并加 `pad=24`；将源 URL 固定为 `http://127.0.0.1:8787/overlay`、宽高设为画布；通过 `SetSceneItemTransform` 设裁切并保留用户拖动偏移；`lastApplied` 相同裁切则 `{skipped:true}`；`bounds` 大于画布返回 `{error:'bounds larger than canvas'}`。
- 端口硬编码：OBS URL 固定 `8787`，DyHub Webhook 注册 URL 也固定 `http://127.0.0.1:8787/ingest/danmaku`（`server.mjs:65`），与 `PORT` 环境变量不一致。

### 6.3 窗口接口

- `/window/size`：`w/h > 200` 时 `windowBounds={x:Math.round(b.x)||0,y:...,w:Math.round(b.w),h:Math.round(b.h)}`，写 settings 与 `hotkeys/window.txt`；否则静默成功。
- `/window/top`：执行 PowerShell 脚本并解析 stdout；`windows=Math.floor(Number(out)/100)`、`topped=Number(out)%100`；脚本异常返回 200 `{ok:false,error}`。

## 7. 后台任务与 API 的耦合

| 后台任务 | 周期/缓存 | 副作用 |
| --- | --- | --- |
| `autoStart` 定时器 | 每 10s | `probeDyhub()`；条件满足时可能 `log.reset(keepLast:true)` + 追加 `session_start` + `push()` |
| `probeDyhub` 房间探针 | 5s 缓存 | GET `DYHUB_URL/api/rooms`；更新 `dyhubProbe.data`；可后台 POST `/api/rooms/connect`、GET/POST `/api/webhooks` |
| OBS 状态 | 10s 缓存 | 查询 OBS websocket；`obsReachable` 只检查本地配置是否存在 |
| AHK 状态 | 10s 缓存 | `tasklist` 检查进程 |
| `scheduleFit` | 1.5s 防抖 | OBS websocket `SetInputSettings/SetSceneItemTransform` |

## 8. 兼容实现建议

1. 保持 `/state`、`/events` 的 JSON 字段与 SSE 帧名，先支持旧 Dock/叠层。
2. 对 `/action` 的 `200/409` 和错误码逐项差分；`/ingest/danmaku` 必须保持“业务失败仍 200”。
3. 将 `settings` 与 `action updateSettings` 的合并/持久化差异做成明确决策，不要在一个实现里混用。
4. 修复 `/fix/reconnect` 时若改变响应体需版本化或同步客户端；至少保留 `ok` 与 `dyhub` 扁平结构。
5. 移除 8787 硬编码时需同时兼容现有 OBS 源与 DyHub webhook，否则 `PORT` 变更会断链。
6. 所有未鉴权的本机运维接口（`/shutdown`、`/backup`、`/window/top` 等）在原项目中存在；原生化后应保留仅本机绑定并考虑本地鉴权/来源校验。
