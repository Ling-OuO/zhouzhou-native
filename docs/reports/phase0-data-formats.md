# Phase 0 数据文件格式与持久化审计

| 项目 | 值 |
| --- | --- |
| 审计基线 | `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108` |
| 数据根目录 | `使用/server/data/` |
| 源码依据 | `使用/server/server.mjs`、`使用/server/lib/eventLog.mjs`、`使用/server/lib/obs.mjs`、`使用/server/data/README.md` |
| 编码总则 | JSON/JSONL 使用 UTF-8；事件 JSONL 为 LF 分隔且无 BOM；`keys.ahk` 为 UTF-8 BOM；启动脚本 `.ps1` 为 UTF-8 BOM，`.cmd` 为 ASCII+CRLF（测试约束） |

## 1. 文件清单

| 路径 | 格式 | 生命周期/写入者 | 是否入备份 |
| --- | --- | --- | --- |
| `server/data/settings.default.json` | JSON | 仓库默认模板；只读 | 否 |
| `server/data/settings.json` | JSON | 启动首次生成；设置/窗口/动作修改时覆盖写 | 是 |
| `server/data/library.json` | JSON | 曲库增删改/批量/导入时覆盖写 | 是 |
| `server/data/library.log` | JSONL | `POST /library` 成功变更后追加 | 否 |
| `server/data/sessions/<sessionId>.jsonl` | JSONL | 当前场事件；服务启动/重置/恢复创建 | 否 |
| `server/data/sessions/archive/<sessionId>.jsonl` | JSONL | 旧场归档；`init/reset/restore` 移动或保留 | 否 |
| `server/data/sessions/.last-dismissed` | 纯文本 | 忽略/重置时写 sessionId | 否 |
| `server/data/frames/*` | PNG/WebP/JPG | `/frames` 上传；仓库存量示例图 | 否 |
| `server/data/bg.{jpg,jpeg,png,webp}` | 图片（可选） | 用户手动放置；`/bg/image` 读取 | 否 |
| `hotkeys/keys.ahk` | UTF-8 BOM 文本 | 启动及设置热键时生成 | 否 |
| `hotkeys/window.txt` | ASCII 文本 | 启动及 `/window/size` 生成 | 否 |
| `server/fonts/manifest.json`、`server/deco/manifest.json` | JSON | 静态资源清单 | 否 |

`data/README.md` 声明运行数据不入库；当前工作目录中已有运行生成的 `settings.json`、sessions 与 `keys.ahk` 变更，属于本机运行态，不应作为源代码基线。

## 2. `settings.json`

### 2.1 加载与合并

- 启动：读取 `settings.default.json` 与 `settings.json`；若 `settings.json` 不存在则复制默认值（`server.mjs:335-340`）。
- 若 `settings.hotkeys` 缺失，仅补 `defaultHotkeys`（`337`）。
- 默认值补齐：`layout`、`timers`、`style` 仅在缺失时补；已有 settings 不会自动深合并全部新默认字段（`341-343`）。
- `dyhubSecret` 为空时生成 `bs-` + 两段 `Math.random().toString(36)`，写盘（`340`）。
- 服务启动会立即生成 `hotkeys/keys.ahk` 与 `hotkeys/window.txt`（`338`）。

### 2.2 字段表

| 字段 | 默认/来源 | 类型 | 实际用途/说明 |
| --- | --- | --- | --- |
| `port` | `8787` | number | 默认文件有，但服务监听使用 `process.env.PORT ?? 8787`，未读取 `settings.port` |
| `autoApproveLevel` | `5` | number | 灯牌等级阈值；`999` 等价关闭自动通过 |
| `requireOwnFanClub` | `false` | boolean | 默认文件与 data README 有；服务端代码未使用 |
| `queueMax` | `0` | number | `>0` 且 `queue.length>=queueMax` 时请求标 `full:true`，不拒绝 |
| `undoLevels` | `1` | number | 连续撤销级数；`applyAction F4` 读取 |
| `revealMode` | `"micro-roll"` | string | 前端揭晓模式；服务端只透传 |
| `revealSeconds` | `3` | number | 前端揭晓时长；服务端只透传 |
| `breakCountdownMinutes` | `0` | number | 前端休息倒计时；服务端只透传 |
| `dyhubSecret` | `""` | string | DyHub HMAC 密钥；空则跳过签名校验；备份会导出 |
| `anchor` | `{name:"",roomId:"",uid:"",note:"..."}` | object | `anchor.roomId` 用于房间硬约束、探针匹配、webhook 注册；`name/uid/note` 仅配置 |
| `hotkeys` | F1–F7 + F9 | object | 生成 `keys.ahk` 的键位映射 |
| `defaultHotkeys` | 同上 | object | `hotkeys` 缺项时的默认合并来源 |
| `canvas` | `"9:16"` | string | 前端画布预设 |
| `statusTexts` | `idle/singing/break/empty` 四文案 | object | 前端状态艺术字；`/settings` 会与旧值深合并 |
| `layout.canvas` | `"9:16"` | string | 布局画布 |
| `layout.panel` | 见 §2.3 | object | 叠层面板布局/字体/显示开关/主题/形态/装饰 |
| `layout.deco` | 默认心形/星形两项 | array | 贴图装饰 `{img,x,y,size,rot,opacity}` |
| `layout.reveal` | `{x,y,w,font,size}` | object | 揭晓层布局 |
| `layout.ambient` | `{on,kind,density,speed}` | object | 氛围粒子 |
| `layout.bounds` | 可选 | object | `/layout/bounds` 写入，用于 OBS 裁切 |
| `timers` | `{totalMode:"wallclock"}` | object | 服务端只保存/透传；实际计时口径由 reducer 固定实现 |
| `autoApproveEnabled` | `true` | boolean | `!== false` 才开启自动通过 |
| `autoApproveFanClubOnly` | `false` | boolean | 为真时自动通过还要求 `badge.level > 0` |
| `perUserQueueMax` | `0` | number | `>0` 时同一昵称在 `queue+pending` 达上限即 `per-user-cap` |
| `duplicatePolicy` | `"allow"` | string | `allow`/`reject`/`notify`；缺省按 `allow` |
| `overlayFit` | `true` | boolean | `false` 时 `scheduleFit` 不自动贴合；`/obs/sync-bounds` 仍可手动触发 |
| `autoStartOnLive` | 文件中无，代码默认开 | boolean | `!== false` 才允许房间 live 自动开始 |
| `autoStartBlockedAt` | 可选，动作写入 | number(ms) | 手动结束时刻；阻止同一场直播被自动重新开始 |
| `windowBounds` | 可选，`/window/size` 写入 | `{x,y,w,h}` | 控制台窗口记忆；同步写 `window.txt` |
| `style` | 服务端补齐 | object | `font,colorTitle,colorText,colorAccent,colorBg,opacity,cardRadius,statusFont,statusWeight,statusColor` |

### 2.3 `layout.panel` 字段

默认（`settings.default.json`）：

```json
{
  "x": 5, "y": 15, "w": 68,
  "bgOpacity": 0.78, "accent": "#ff8fc7",
  "songFont": "站酷快乐体", "timerFont": "得意黑", "songSize": 5.2,
  "showList": true, "showBlindbox": true, "showCredit": true, "showNext": true,
  "theme": "sakura", "scale": 1.3, "artMode": "disc", "artImage": "",
  "barSec": 240, "listCount": 5, "brandText": "舟粥电台", "showBrand": true,
  "form": "walkman", "decos": {}, "hdrText": "NOW SINGING",
  "hoverbar": true, "showArt": false, "showHistory": false
}
```

### 2.4 写入路径与差异

| 写入路径 | 合并语义 | 是否写事件 | 备注 |
| --- | --- | --- | --- |
| 启动补齐 | 读取已有值；缺失补 defaults/hotkeys/layout/timers/style | 否 | 已有 `settings.json` 不整体合并 defaults |
| `POST /settings` | 根层浅合并；`style/statusTexts` 深合并 | 否 | `layout` 触发 `scheduleFit`；`hotkeys` 重写 `keys.ahk` 并重启 AHK |
| `POST /action updateSettings` | 根层浅合并 | 是：`settings_update` | 若 patch 内是局部 `style/statusTexts`，会整体替换而非深合并 |
| `POST /backup` | 根层浅合并 `b.settings` | 否 | 不校验版本或字段 |
| `POST /window/size` | 设置 `windowBounds` | 否 | 条件不满足不写 |
| `POST /layout/bounds` | 设置 `layout.bounds` | 否 | 异步写盘（错误被吞） |
| `endStream/endSession` | 设置 `autoStartBlockedAt` | 否（但动作本身写事件） | 直接 `saveJson` |

风险：`saveJson` 直接 `writeFile(JSON.stringify(data,null,2))`，无临时文件/原子替换/fsync；并发写（如 `/layout/bounds` 的异步写与动作写）可能覆盖较新的内存值。

## 3. `library.json`

结构：

```json
{
  "songs": [
    {
      "id": "s_1_m..._...",
      "title": "晴天",
      "tags": ["流行", "周杰伦"],
      "artist": "周杰伦",
      "lyricist": "",
      "composer": "",
      "cue": ""
    }
  ]
}
```

- 初始加载失败回退 `{songs:[]}`（`server.mjs:344`）。
- `id` 由 `nextId(library)` 生成：`s_<songs.length+1>_<Date.now base36>_<randomInt base36>`（`blindbox.mjs:70-73`）。`parseBulk` 独立调用时会生成 `s_<startId+index>`，但 `/library bulk` 会覆盖为 `nextId`（`server.mjs:165`）。
- `add`：`title` trim 非空；`tags` 数组转字符串、trim、去空；`artist/lyricist/composer/cue` trim；`title` 不截断。
- `update`：按 `id` 查找；更新提供的 `title/tags/artist/lyricist/composer/cue`；空 `title` 不拒绝；无字段变更仍写盘/记日志。
- `import`：标题截 60；标签取歌单名截 12；缺失字段写空字符串；按归一化歌名跳过重复。
- 服务端读取 `creditFor/cueFor` 时按归一化标题匹配：`artist/lyricist/composer` 任一非空才注入 `credit`；`cue` 截 200 注入当前/队列项（`server.mjs:80-86`）。
- 兼容旧条目不要求 `artist/lyricist/composer/cue` 字段；代码对缺失值使用空字符串/空判断。

## 4. `library.log`

每行一个 JSON 对象：

```json
{"t":1798540235073,"op":"add","body":{"op":"add","title":"晴天","tags":["流行"],"artist":"周杰伦"}}
```

| 字段 | 说明 |
| --- | --- |
| `t` | `Date.now()` 毫秒 |
| `op` | `add/update/delete/bulk` |
| `body` | 原始 HTTP 请求体（可能含任意字段） |

- 仅在 `POST /library` 发生实际变更时追加（`server.mjs:167-170`）。
- 追加失败被 `.catch(() => {})` 静默忽略。
- `POST /library/import` 不写 `library.log`。
- 无序号、无哈希、无回滚语义，仅审计追溯。

## 5. 场次 JSONL 与归档

### 5.1 命名与目录

```text
使用/server/data/sessions/
  <YYYY-MM-DD_HHmmss>.jsonl              # 当前场（通常仅一个）
  .last-dismissed                        # 被忽略/重置的上一场 ID
  archive/
    <YYYY-MM-DD_HHmmss>.jsonl            # 历史场，永久保留
```

- `newSessionId(now)` 使用本地时区 `YYYY-MM-DD_HHmmss`（`eventLog.mjs:64-68`），**仅秒级精度**，无随机后缀。
- `seq` 正常从 1 连续递增；`append`/`appendAll` 用 `events.length+1`，不是 `max(seq)+1`。
- 单行结构：`{"seq":1,"t":...,"type":"...","p":{...}}`，`JSON.stringify` 紧凑格式，末尾 `\n`。
- `readAll` 忽略空行与解析失败行（`70-72`），不会修复文件。

### 5.2 生命周期

| 操作 | 行为 | 源码 |
| --- | --- | --- |
| 启动 `init` | 创建 `sessions/archive`；读取 `.last-dismissed`；找文件名排序最后的 `.jsonl` | `23-27` |
| 续接 | 最后事件不是 `session_end` 且距最后事件 `<2h` → 继续使用该文件/事件；若 `last` 为空，从最新归档开始找第一个事件数 >1 的场，仅当该场非 dismissed 且 `sung>0 || totalMs>0` 时设为 `last`（随后停止查找） | `28-49` |
| 归档旧场 | 非续接时把最新文件 `rename` 到 `archive/<同名>`；其余较早的 sessions 文件也移入 archive | `51-57` |
| 新场 | 生成新 ID，创建 `session_new` 并追加为第 1 行 | `58-61` |
| `reset(now,{keepLast})` | 当前场总结并归档；`keepLast=false` 时标记 dismissed 且清 `last`；`keepLast=true` 时保留上一场供恢复；创建新 `session_new` | `129-146` |
| `restore(now)` | 要求 `last` 存在；归档当前场；复制 `last.path` 到新场文件；追加 `session_restore{fromSessionId}`；标记旧 ID dismissed、清 `last` | `149-167` |
| `dismissLast()` | 清 `last`，写 `.last-dismissed` | `100` |
| `listArchived()` | 返回 `archive/` 下 `.jsonl` 文件名排序数组 | `170` |

### 5.3 上一场与摘要

`summarize(events)` 返回：

```json
{"sung": 2, "totalMs": 245500, "startedAt": 1000, "endedAt": 250000, "wallMs": 249000}
```

- `sung`：原始 `song_start` 事件数量（不跳过 undo）。
- `totalMs`：`foldTotalMs(events)`（`111-127`）：
  - 跳过被任意 `undo.targetSeq` 命中的事件；
  - 处理 `song_start/song_finish/song_resing/break_start/break_end`；
  - **不处理 `song_skip/queue_remove`**；当前未 finish 的片段也不计入；
  - 同一套暂停累计逻辑，但不如 reducer 完整。
- `startedAt`：首个 `session_start.t`；`endedAt`：最后一个 `session_end.t`。
- `wallMs = max(0, (endedAt ?? 最后事件 t ?? startedAt) - startedAt)`；无 `session_start` 则为 0。
- `last` 仅保留最近一个满足 `(sung>0 || totalMs>0)` 且 `sessionId !== dismissed` 的归档场；`GET /state` 的 `last` 为 `{sessionId, sung,totalMs,startedAt,endedAt,wallMs}`（`server.mjs:87-88`）。

### 5.4 关键边界/风险

1. **同秒 ID 撞名**：`reset`/`restore` 若与当前或归档文件同秒，`rename` 可能因目标已存在而失败且错误被吞，随后向同路径追加，导致两个场混写；Rust 迁移需使用稳定唯一 ID（如 ULID/UUID）或显式冲突处理。
2. **恢复后 sessionId 双值**：`restore` 当前文件名/`log.current.sessionId` 为新 ID，但复制的首条 `session_new.p.sessionId` 为旧 ID；`fold` 输出 `state.sessionId` 为旧 ID。`/health.sessionId` 与 `/recap` 使用新 ID，`/state.state.sessionId` 使用旧 ID。
3. **2 小时续接判断**：只看最新文件最后事件类型与 `now - last.t`，不检查 `startedAt`；若最后事件为 `undo` 等非 `session_end` 且 2h 内会续接。
4. **空/坏文件**：若最新文件为空/全坏行，`events.length===0` 时不会归档该文件；会归档其它旧文件并新建，留下空文件。下次按文件名排序仍可能选中新文件（通常更晚），但需清理策略。
5. **序号连续性**：`seq=events.length+1` 依赖日志连续；坏行被 `readAll` 丢弃后新写入会复用已有行的 `seq`，造成重复。
6. **无跨进程锁/fsync**：Promise 链只串行当前进程内操作；两个服务实例或崩溃窗口可能写坏 JSONL。

## 6. `.last-dismissed`

- 内容：单个 `sessionId` 字符串，无换行、无 JSON（`eventLog.mjs:14-15`）。
- 写入时机：`dismissLast()`、`reset(...,{keepLast:false})`、`restore()` 标记旧场。
- 读取：`init` 时 `trim()`；空/缺失视为 `''`。
- 用途：重启后不再把该场作为“上一场可恢复”提示。
- 注意：`keepLast=true` 的 `reset` 不标记 dismissed；若旧场为空（`sung=0 && totalMs=0`），`last` 会被置空但不会写 dismissed。

## 7. `hotkeys/keys.ahk`

生成规则（`server.mjs:146-153`）：

```ahk
; 由控制台「设置 → 热键」生成，勿手改
Keys := Map(
  "F1", "F1",
  "F2", "F2",
  "F3", "F3",
  "F4", "F4",
  "F5", "F5",
  "F6", "F6",
  "F7", "F7",
  "F9", "toggleHidden",
)
```

- 编码：UTF-8 **带 BOM**（文件开头 `\uFEFF`），换行由内容模板决定（模板字符串 LF）。
- 来源：`{...defaultHotkeys, ...settings.hotkeys}`；仅 8 个固定键：`startNext,break,draw,undo,resingOrSkip,approve,reject,toggleHidden`。
- 键名清洗：删除 `[^A-Za-z0-9^!#+\-]` 之外字符；空值变成空字符串，不做合法性校验。
- 第二列是固定动作标识：`F1..F7` 与 `toggleHidden`；不是用户自定义动作名。
- 启动时必写；`POST /settings` 且 patch 含 `hotkeys` 时重写并尝试启动 AHK。

## 8. `hotkeys/window.txt`

- 内容：`x,y,w,h` 四个整数，逗号分隔，**无换行**（`server.mjs:155`）。
- 示例：`363,302,963,703`。
- 来源：`settings.windowBounds`；无 bounds 时写空字符串。
- 写入时机：启动、`POST /window/size` 成功。
- 消费方：AHK/窗口定位脚本（本审计范围只确认写入格式）。

## 9. 上传帧与背景图

- `frames/`：`POST /frames` 保存 `{name,data}`；name 清洗规则 `replace(/[^\w.\-]/g,'_').slice(0,60)`；base64 解码后 `<100` 字节视为 `empty`；返回清洗后的文件名。`GET /frames` 只列 `.png/.webp/.jpg`。
- 背景图：固定按 `bg.jpg → bg.jpeg → bg.png → bg.webp` 查找 `server/data/`；`/bg/image` 返回首个存在文件，`cache-control:no-store`。

## 10. 备份格式

`GET /backup`：

```json
{
  "version": 1,
  "exportedAt": "2026-12-29T10:30:00.000Z",
  "settings": { "...": "完整 settings" },
  "library": { "songs": [] }
}
```

- 包含 `dyhubSecret`、`anchor.roomId`、`windowBounds`、`layout.bounds` 等敏感/本机配置。
- 不含 sessions、archive、library.log、上传帧、字体/装饰资源。
- `POST /backup` 仅要求 `settings` 为真；忽略 `version/exportedAt`；根层浅合并 settings；`library.songs` 为数组时整体替换，否则保留当前曲库。

## 11. Rust 数据迁移建议

1. 第一阶段保持 JSONL 只读兼容与 JSON 字段映射，避免过早改事件语义。
2. 为 `settings` 和 `library` 建立明确 schema 版本与默认合并规则；区分根层/嵌套合并，避免 `/settings` 与 `updateSettings` 双路径继续漂移。
3. 场次 ID 使用全局唯一值，但导入旧日志时保留原文件名/首事件 ID 映射，并修复或显式兼容恢复后的双 ID。
4. 若迁移到 SQLite，保留原始事件 JSON/载荷列或不可变审计表，确保可回放/可导出旧 JSONL。
5. 写盘使用临时文件+原子替换（settings/library），事件追加考虑 fsync/批量提交与单实例锁。
6. 对旧数据做启动校验：坏行、重复 `seq`、同秒文件、孤立归档、dismissed ID、缺失字段。
