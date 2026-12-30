# Phase 0 · OBS 叠层功能与视觉基线

> 审计基线：`zhouzhou-radio-pig` commit `fe013e8bde036a2dbdb12c4b1bb4e602b8ca2108`（2026-12-29）。
> 审计范围：`使用/overlay/`、`使用/server/` 中与叠层直接相关的接口、`使用/dock/` 中打开编辑器的入口。
> 本报告以源码与本地 HTTP 服务行为为准；审计时本机 **OBS 未运行**，因此本报告是“源码 + 服务端”基线，不声称已完成像素级截图验收。OBS 侧历史性能数据见 `phase0-perf-baseline.md`。

## 1. 加载与运行模型

- 页面入口：`使用/overlay/index.html`，OBS 浏览器源地址为 `http://127.0.0.1:8787/overlay`（README / `使用/overlay/README.md`）。
- 入口页面加载 `overlay.css`，并以 ES module 加载 `overlay.js`；当 URL 查询参数 `edit=1` 时，额外动态 `import('./editor.js')`（`index.html` 底部脚本）。
- `overlay.js` 在普通模式和编辑模式都会执行：建立 SSE、字体/装饰清单加载、`ResizeObserver`、粒子画布等。`render()` 在编辑模式直接返回，编辑页的示例数据由 `editor.js` 的 `sample()` 负责（`overlay.js:73-74`）。
- 普通模式渲染链路：
  1. `GET /fonts/manifest` 注入 `@font-face`，`GET /deco/manifest` 取装饰清单（`overlay.js:10-11`）。
  2. `EventSource('/events')` 接收 `state` 事件，保存 `view = JSON.parse(e.data)`（含 `state` 与 `last`），随后 `applyLayout()`、`reportBounds()`、`render()`（`overlay.js:68-71`）。
  3. 每 250 ms 调一次 `render()`，用 `deriveTimers(state, now)` 推导墙钟/本首/休息/纯唱计时；因此计时不依赖服务端逐秒推送（`overlay.js:71, 75`）。
  4. `reportBounds()` 用防抖 + 800 ms 等待，在舞台宽度约为 1080（±60）时，把面板、队列、揭晓层、装饰图的并集以 1080×1920 坐标上报 `POST /layout/bounds`；4 px 内变化不重复上报；环境粒子开启时固定上报 `{x:0,y:0,w:1080,h:1920}`（`overlay.js:17-37`）。编辑模式不上报（`overlay.js:18`）。
  5. 旧版 URL 偏移参数 `bx/by/bw/bh` 的 `applyOffset()` 在 v7 已直接 `return`，不再生效；当前策略是“源按全画布渲染 + OBS 裁切/贴合”（`overlay.js:14-15`）。

## 2. 四种面板形态

形态由 `settings.layout.panel.form` 决定，默认 `walkman`；合法值 `walkman | list | band | tall`（`overlay.js:51`）。切换形态不会自动改宽度/字号，编辑器中需分别改“形态宽 % / 内部字号 %”，或拖右下角手柄整体缩放（`editor.js:85-86, 164-179`）。

| 形态 | 布局与可见区块 | 关键 CSS / 行为 |
| --- | --- | --- |
| `walkman`（默认，随身听） | 玻璃卡片：状态行（时钟/状态/队列数/菜单点）、画面区（唱片或波形）、歌名与点歌人/原唱 credit、进度条与旋钮、控制排、品牌；队列 `#rows` 移到卡片外成为独立药丸列表；`showHistory=true` 时卡片内显示彩条历史；`showNext` 的“接下来”隐藏（队列行已包含） | `overlay.css:17-108, 202-230`；`overlay.js:39-43, 137-145`；`mountRows()` 把 `#rows` 插到 `#stage` 的 `#reveal` 之前 |
| `list`（今曲 + 一览） | 标题栏（均衡器、`NOW SINGING`、`x/N`）+ 当前歌名/credit + 面板内队列行 + 底部 `prog` 细线；隐藏画面区、状态行、进度条、控制排、导航点、品牌、历史、接下来 | `overlay.css:143-156`；`#rows` 放在 `#panel` 内；`hdr` 显示，`.prog` 显示 |
| `band`（横带） | 横向窄条：小圆唱片 + 左侧歌名/credit + 右侧 32% 宽进度条 + 底部 `prog`；隐藏状态行、标题栏、队列、控制排、导航、品牌、历史、接下来、`No.`、波形；隐藏待确认角标 | `overlay.css:157-164`；`.art` 变为 3.6em 方形圆图；`#pending-badge { display:none !important }` |
| `tall`（竖长） | 窄竖卡：标题栏（均衡器 + `NOW SINGING` + `x/N`）+ 左对齐歌名（最多 3.9em 行高，超出省略）+ 进度条 + 面板内队列行 + 底部 `prog`；隐藏状态行、画面区、控制排、导航、品牌、历史、接下来、时间文字；长标题不跑马灯（`!form-tall` 才滚动） | `overlay.css:165-172`；`overlay.js:94`；`#rows` 在 `#panel` 内 |

公共行为：

- `panel.singing` 控制唱片旋转（12 s/圈）与 `list` 均衡器动画（`overlay.css:40-45, 148`）。
- 切歌时 `render.lastItem` 变化会给 `#panel` 加 `flash` 1.3 s：高亮描边 + 扫光，标题栏文字高亮（`overlay.js:92-93`，`overlay.css:173-179`）。
- 标题过长时：`walkman` 先缩字（最小 0.62 倍），仍超出才启用跑马灯；`tall` 不滚动；`render` 在标题变化后的下一帧测量（`overlay.js:94`，`overlay.css:60-64`）。
- 队列行采用差量渲染：离场行先加 `.leave` 滑出 460 ms 后重建，新行加 `.enter`；`prefers-reduced-motion: reduce` 时跳过离场动画并禁用相关 CSS 动画（`overlay.js:148-165`，`overlay.css:208-214`）。
- 历史记录：取 `sung` 最近 `panel.listCount` 条倒序显示，最新在上；新增条目有 `enter` 动画；彩条按序号轮换 `--a1/--a2/--a3`（`overlay.js:110-115`，`overlay.css:90-99`）。
- 待确认角标：仅在“已开播且未结束”且 `pending.length > 0` 时显示，数量为 `pending.length`；`band` 形态强制隐藏（`overlay.js:116-118`，`overlay.css:52-53, 164`）。
- 隐藏叠层：`state.hidden === true` 时 `body.overlay-hidden`，`#stage { opacity: 0 }`（`overlay.js:76`，`overlay.css:7`）。

## 3. 主题与自定义颜色

主题由 `layout.panel.theme` 决定，合法值 `sakura | lavender | mint | beige | custom`，默认 `sakura`（`overlay.js:49`）。四套内置主题的 CSS 变量在 `overlay.css:11-14`：

| 主题 | `--rgb`（背景 RGB） | `--ink` | `--sub` | `--a1` | `--a2` | `--a3` |
| --- | --- | --- | --- | --- | --- | --- |
| `sakura` 樱花牛奶 | `250,236,241` | `#6E5563` | `#6F5061` | `#E8B4C4` | `#C7B5E3` | `#F2D3C2` |
| `lavender` 薰衣草 | `238,234,248` | `#5E5873` | `#5F5978` | `#C4B5E8` | `#A9C9E6` | `#EBC7DA` |
| `mint` 薄荷苏打 | `232,244,241` | `#4F6862` | `#4B6960` | `#A9D6CB` | `#C8D9A8` | `#F2D0C4` |
| `beige` 米色 | `244,237,228` | `#6A5D52` | `#68594B` | `#D9BFA8` | `#C9B9C9` | `#B9C8BC` |

- `custom` 由 `layout.panel.custom` 写入 `--rgb/--ink/--sub/--a1/--a2/--a3`；未给出的字段有代码内默认值：`bg #faf2f7`、`ink #6E5563`、`sub #A98C9A`、`acc #E8B4C4`、`acc2 #C7B5E3`、`acc3 #F2D3C2`（`overlay.js:50`，`overlay.js:134`）。编辑器当前只提供“主色/文字/底色”三个取色器（`editor.js:88`），因此 `acc2/acc3` 通常走默认值。
- 队列药丸列表也跟随主题：复制面板的 `--rgb/--ink/--sub/--a1`（不复制 `--a2/--a3`）和字体（`overlay.js:130-135`）。
- 面板背景为 `rgba(var(--rgb), var(--glass))`，`--glass` 来自 `bgOpacity`，默认 0.78；白色描边 + 内高光 + 阴影构成玻璃卡（`overlay.css:18-24`）。

## 4. 面板装饰（decos）

`layout.panel.decos` 是可叠加的对象，布尔开关对应 `#panel` 的类：

| 字段 | 类 | 视觉/行为 | 源码 |
| --- | --- | --- | --- |
| `ribbon` | `deco1` | 左上角 45° 斜丝带，文字 `ribbonText`，默认 `LIVE`；颜色用 `--a1` | `overlay.css:187-188`；`overlay.js:53-55` |
| `star` | `deco2` | 面板内左侧闪烁星 `✦`（1.25 s 循环，缩放/旋转/透明度） | `overlay.css:189-190` |
| `ticket` | `deco3` | 票券切口：左右半圆 mask + 虚线边框；面板背景透明度乘 0.55 | `overlay.css:191-193` |
| `ring` | `deco4` | 彩虹 `conic-gradient` 流光环，mask 只保留边框 | `overlay.css:194` |

另有自由装饰件 `layout.deco[]`：每项 `{img, x, y, size, rot, opacity}`，`img` 取自 `/deco/manifest`（当前 4 张 Irasutoya 插画：`star.png`、`heart.png`、`note.png`、`crown.png`），以 `/deco/<img>` 加载；`x/y` 是画布百分比，`size` 以舞台宽度 1% 的 `--u` 为单位，`rot` 为角度，`opacity` 默认 1（`overlay.js:63-65`，`overlay.css:106-108`）。编辑模式可拖拽、改大小/旋转/透明、删除（见 §8）。

## 5. 氛围粒子（ambient）

`layout.ambient = { on, kind, density, speed }`，默认 `{on:false, kind:'snow', density:40, speed:1}`（`settings.default.json`，`overlay.js:172-176`）。

- `kind`：`snow`（白圆）、`sakura`（粉色椭圆花瓣）、`heart`（粉色心形贝塞尔）、`star`（黄色五角星）；全部由 Canvas 2D 自绘，不依赖第三方雪花/粒子素材（`overlay.js:175`）。
- 粒子数为 `round(density * 1.4)`；`density` 编辑器范围 5–200，`speed` 范围 0.2–4（`overlay.js:173`，`editor.js:108-109`）。
- Canvas 按 `devicePixelRatio` 上限 2 倍尺寸建立；`document.hidden` 时停止 `requestAnimationFrame`，恢复可见时重新 `seed()` 并继续（`overlay.js:173, 176-177`）。
- 开启后 `reportBounds()` 固定上报全画布 `1080×1920`，不再自动缩到组件范围（`overlay.js:25`，`editor.js:109`）。
- 注意：`prefers-reduced-motion` 目前只关闭队列/切歌/标题的 CSS 动画，不关闭 Canvas 粒子与波形（`overlay.css:214`）；原生迁移若需无障碍一致性，应明确是否补上。

## 6. 揭晓层（reveal）

- `layout.reveal = {x, y, w, font, size}`，默认 `{x:10, y:52, w:80, font:'站酷快乐体', size:8}`；`x/y/w` 为舞台百分比，`size` 以 `--u` 为单位（`overlay.js:66`，`overlay.css:102`）。
- 显示条件：`state.reveal` 存在，且 `0 <= now - reveal.at < revealSeconds * 1000`（`revealSeconds` 默认 3）（`overlay.js:88, 166`）。
- `revealMode = 'micro-roll'` 且 `reveal.roll` 长度 > 1 时：前 1000 ms 每 250 ms 轮播 `roll[0..n-2]`，带 `✦` 包裹；随后显示 `抽到了《<reveal.title>》`。`revealMode = 'fade'` 时直接显示标题。最后 400 ms 加 `fade-out`（`overlay.js:166`，`overlay.css:102-104`）。
- 揭晓层使用当前主题的 `--rgb/--ink`，并继承主题类（`overlay.js:66`）。

## 7. 唱片、波形、上传图片与显示开关

- `panel.artMode`：`disc`（默认）或 `wave`（`overlay.js:57`）。
  - `disc`：`#discImg` 使用 `layout.panel.artImage` 指向的 `/frames/<name>` 作为背景；否则为 conic-gradient 唱片；12 s 旋转，`singing` 或编辑模式时运行（`overlay.js:60, 108`，`overlay.css:39-50`）。
  - `wave`：`#wave` Canvas 绘制 30 根圆角柱 + 中线；仅 `status === 'singing'` 且 `artMode === 'wave'` 时以 rAF 动画（`overlay.js:119-128`）。编辑模式用 `drawWavePreview()` 持续画预览（`editor.js:42-54`）。
- `panel.showArt === false`：`#panel.noart` 隐藏 `.art`，标题放大到 `2.5em * --title-scale`（`list` 为 `2.3em`）；在 `walkman` 下编辑器会自动切换配套尺寸：关闭画面 `w=68, scale=1.3`，开启画面 `w=52, scale=1`（`overlay.js:58`，`overlay.css:215-219`，`editor.js:127-133`）。默认 `settings.default.json` 中 `showArt=false`、`scale=1.3`、`w=68`。
- `panel.barSec`：本首预估时长（秒，默认 240），用于进度条与右侧时间；实际进度为 `min(1, songMs / (barSec*1000))`，休息态进度归零（`overlay.js:105-107`）。
- `panel.listCount`：队列行/历史显示条数（默认 5，编辑器限制 0–12）（`overlay.js:85, 111`，`editor.js:93, 121`）。
- 显示分区开关：`showArt`（唱片区）、`showCredit`（歌手/点歌人/原唱 credit）、`showNext`（接下来）、`showList`（队列行）、`showHistory`（历史记录，默认 false）、`showBrand`（品牌小字，默认 true）。`showHistory` 与 `showList` 可同时开，`walkman` 下会同时显示面板内历史和卡片外队列（`overlay.js:62`，`editor.js:97-100`）。
- 文本：`brandText` 默认 `舟粥电台`；`hdrText` 默认 `NOW SINGING`；`statusTexts` 支持 `idle/singing/break/empty/prestream/ended` 覆盖（`overlay.js:61, 79-82`）。
- 悬停控制条：`panel.hoverbar !== false` 时 `#panel.hoverable`，鼠标悬停显示 F4（撤销）/舟粥电台/F1（下一首）控制条；编辑模式常显（透明度 0.6）。`overlay.js:167-168` 的 `[data-act]` 点击处理 **只在 `body.edit` 时发送 `POST /action`**；普通 `/overlay` 页面中控制排和悬停条只是视觉元素，点击不会调用动作（与“OBS 交互窗口可用”的注释存在实现差异，迁移时需明确是否保留编辑页交互或改成显式交互模式）。
- 状态行：`#clock` 显示开播墙钟 `fmt.clock(wallMs)`；`#qcount` 仅在直播中显示队列数量；`#cnt` 显示 `x/N`；`#prog` 细线显示 `x/N` 百分比（`overlay.js:79-96`）。
- 当前歌名：无当前歌时显示 `statusTexts.empty ?? '等待点歌'`；盲盒未抽显示 `盲盒 · <值>`；否则显示 `title`（`overlay.js:89`）。点歌人显示规则：`nick` 且 `source !== 'manual'` 才显示“xxx 点”；credit 拼接原唱/作词/作曲（`overlay.js:98-101`）。

## 8. 编辑模式（`?edit=1`）

打开方式：Dock「布局」页的 `#open-editor` 调 `window.open('/overlay/index.html?edit=1','layout','width=1000,height=1000')`，先尝试复用同名窗口（`使用/dock/dock.js` 的 `open-editor` 处理）。`tray.ahk` 的“叠层编辑模式”则用 Edge `--new-window` 打开同一 URL。

### 8.1 能力清单

- 页面进入即 `body.edit`，右侧固定 `#editor` 面板，四个页签：`panel`（面板）、`deco`（装饰）、`reveal`（揭晓层）、`ambient`（氛围）；顶部有“示例数据：开/关”开关（默认关，关掉会 `location.reload()`）（`editor.js:3-4, 80-116, 148-160`）。
- **面板页**：
  - 四形态切换（walkman/list/band/tall）；形态宽 `p-w`（10–95%）、内部字号 `p-scale`（50–220%）；
  - 四主题 + 自定义色；自定义色当前三色：主色 `acc`、文字 `ink`、底色 `bg`；
  - 面板装饰勾选：角落丝带/闪烁星/票券切口/流光环；丝带文字；标题小字 `hdrText`；悬停控制条开关；
  - 面板透感滑块 15–95（`bgOpacity`）；
  - 画面图形 `disc/wave`，选图片/移除图片；进度条预估时长 30–900 秒；下出曲数 0–12；品牌小字；位置 X/Y；歌名字体/数字字体下拉（打包字体 + `/fonts/system` 系统字体）；
  - 显示分区 6 个复选框；`showArt` 在 walkman 下自动配尺寸（见 §7）。
- **装饰页**：从 `/deco/manifest` 添加装饰件（默认 `x=40,y=60,size=8,rot=0,opacity=1`）；画布点选、拖动；选中后可改大小/旋转/透明；删除按钮或 `Delete`/`Backspace`；拖动坐标限制 `x/y ∈ [-20,100]`（`editor.js:77, 101-105, 136-140, 180, 183`）。
- **氛围页**：开关、类型（雪/樱花/爱心/星星）、数量 5–200、速度 0.2–4；说明开启后叠层铺满全画面（`editor.js:106-109, 125`）。
- **揭晓页**：位置 X/Y/宽、字体、字号；编辑页默认在非揭晓页隐藏 `#reveal`，切到揭晓页才显示以便定位（`editor.js:110-116`）。
- **拖动/缩放**：面板拖动（x 0–95、y 0–97）、揭晓层拖动（同范围）、装饰件拖动；右下角 `#resize-handle` 同时按同一倍率调整 `panel.w`（10–95）与 `panel.scale`（0.5–2.2），拖动时 `body.dragging` 关闭过渡/阴影（`editor.js:161-183`，`overlay.css:117-118, 232-234`）。
- **图片上传**：`<input type=file accept="image/*">` → FileReader 转 data URL → `POST /frames {name:'art_'+原文件名, data}`；服务端清洗文件名并写入 `使用/server/data/frames/`，返回 `{ok,name}`；成功后写 `panel.artImage`（`editor.js:92, 141`，`server.mjs:297`）。
- **保存**：`POST /settings {layout}`；按钮文案“保存并同步到 OBS”，HTTP 2xx 显示“✓ 已保存，OBS 已同步”（`editor.js:114, 144`）。注意前端这里只验证 `/settings` 响应；实际 OBS 源贴合依赖 `/layout/bounds` 上报与服务端 `scheduleFit()` / `/obs/sync-bounds` 链路（`server.mjs:314-316`），并非编辑器直接调用 OBS。
- **退出与脏检查**：`#e-exit` 清 dirty、`history.replaceState(null,'',location.pathname)` 后 reload；`beforeunload` 在 dirty 时阻止离开（`editor.js:145, 184`）。
- **编辑模式样式**：`#stage` 顶部 36px、虚线外框、三分法参考线、选中组件粉色描边、装饰可见、拖拽时禁用 `backdrop-filter/box-shadow`；小屏媒体查询把舞台缩到 54vh 并让编辑面板贴底（`overlay.css:110-138, 200-201`）。

### 8.2 编辑模式数据加载

`editor.js:185-189` 并发请求：

- `GET /fonts/manifest`（打包字体清单）
- `GET /fonts/system`（系统字体列表）
- `GET /deco/manifest`（装饰清单）
- `GET /state`（当前完整视图）

然后 `structuredClone(st.state.settings.layout)` 深拷贝到本地 `layout`，保存前只改本地对象；失败时回退 `{panel:{},deco:[],reveal:{}}` 并仍执行 `draw()`。

## 9. `settings.layout` 结构

以下为 `使用/server/data/settings.default.json` 的默认结构（审计时本机 `settings.json` 的 layout 与其一致，仅个性化内容可能变化）：

```json
{
  "canvas": "9:16",
  "panel": {
    "x": 5, "y": 15, "w": 68,
    "bgOpacity": 0.78,
    "accent": "#ff8fc7",
    "songFont": "站酷快乐体",
    "timerFont": "得意黑",
    "songSize": 5.2,
    "showList": true,
    "showBlindbox": true,
    "showCredit": true,
    "showNext": true,
    "theme": "sakura",
    "scale": 1.3,
    "artMode": "disc",
    "artImage": "",
    "barSec": 240,
    "listCount": 5,
    "brandText": "舟粥电台",
    "showBrand": true,
    "form": "walkman",
    "decos": {},
    "hdrText": "NOW SINGING",
    "hoverbar": true,
    "showArt": false,
    "showHistory": false
  },
  "deco": [
    { "img": "heart.png", "x": 55.5, "y": 11.5, "size": 9, "rot": -14, "opacity": 1 },
    { "img": "star.png", "x": 3.5, "y": 47, "size": 6.5, "rot": 12, "opacity": 1 }
  ],
  "reveal": { "x": 10, "y": 52, "w": 80, "font": "站酷快乐体", "size": 8 },
  "ambient": { "on": false, "kind": "snow", "density": 40, "speed": 1 }
}
```

补充说明：

- `panel.decos` 可能包含 `ribbon/star/ticket/ring` 布尔值以及 `ribbonText` 字符串；`overlay.js:53-55`、`editor.js:64-65, 89, 123-124`。
- `panel.custom` 在选中 `custom` 主题时存在，字段 `bg/ink/sub/acc/acc2/acc3`（编辑器只写 `acc/ink/bg`，其余可由迁移/手工配置提供）；`overlay.js:50, 134`。
- 默认 JSON 中还有 `canvas`、`panel.accent`、`panel.songSize`、`panel.showBlindbox`，当前 `overlay.js`/`editor.js` 未读取它们（属于兼容保留/遗留字段）；迁移时应保留原值并决定是否映射或标记废弃，避免用户配置丢失。
- 服务端 `POST /layout/bounds` 会把最近一次上报的 `bounds` 写回 `settings.layout.bounds`（`server.mjs:314`）；这是运行时字段，不是编辑器表单字段。

## 10. 叠层直接依赖的 HTTP 接口

| 接口 | 方向 | 用途 | 源码/调用点 |
| --- | --- | --- | --- |
| `GET /overlay/index.html`、`/overlay/overlay.js`、`/overlay/overlay.css`、`/overlay/editor.js` | 浏览器静态资源 | 页面与编辑模式 | `server.mjs` 静态路由；`index.html` |
| `GET /events` | SSE | 推送 `state` 事件（`{state,last}`）与 `action` 事件；连接打开后立即发一次 `state` | `overlay.js:68-70`；`server.mjs:306` |
| `GET /state` | JSON | 编辑器首次加载当前状态 | `editor.js:186`；`server.mjs:305` |
| `GET /fonts/manifest` | JSON | 打包字体清单（`family/file`） | `overlay.js:10`；`editor.js:186`；`server.mjs:294` |
| `GET /fonts/system` | JSON | 本机已装字体列表 | `editor.js:186`；`server.mjs:295` |
| `GET /fonts/<file>` | 静态 | `@font-face` 加载字体 | `overlay.js:10`；`server.mjs:228` |
| `GET /deco/manifest` | JSON | 装饰插画清单 | `overlay.js:11`；`editor.js:186`；`server.mjs:300` |
| `GET /deco/<img>` | 静态 | 面板/画布装饰图 | `overlay.js:64`；`editor.js:77`；`server.mjs:229` |
| `GET /frames/<name>` | 静态 | 唱片上传图 | `overlay.js:60`；`server.mjs:230` |
| `POST /frames` | JSON | 编辑器上传图片（data URL → 文件） | `editor.js:141`；`server.mjs:297` |
| `GET /settings`、`GET /settings/defaults` | JSON | 默认布局/恢复默认（Dock 用） | `dock.js`；`server.mjs:312, 318` |
| `POST /settings` | JSON | 保存 `layout` 或热键/配置 | `editor.js:144`；`server.mjs:319` |
| `POST /layout/bounds` | JSON | 叠层上报组件包围盒（自动贴合） | `overlay.js:25, 33`；`server.mjs:314` |
| `POST /obs/sync-bounds` | JSON | 触发 OBS 源贴合到最近 bounds | `configure-obs.ps1`；`server.mjs:316` |
| `POST /action` | JSON | 编辑模式控制按钮发动作（`{name}`） | `overlay.js:168`；`server.mjs` |
| `GET /health` | JSON | Dock 状态灯/OBS 检查用；叠层本身不依赖 | `dock.js`；`server.mjs:302` |

间接依赖（由 Dock/启动脚本调用，叠层显示结果依赖其数据）：`/action` 产生的状态事件、`/library`、`/library/import`、`/backup`、`/fix/reconnect`、`/window/size`、`/window/top`、`/recap`、`/shutdown`、`/ingest/danmaku`。完整兼容矩阵由核心/HTTP 审计报告覆盖。

## 11. 浏览器 / Node 版本依赖备注

- 浏览器侧是原生 ES module（`<script type="module">`、动态 `import()`、`import ... from '/shared/reducer.mjs'`），并使用 `?.`、`??`、对象展开、`structuredClone`（编辑器）、`ResizeObserver`、`EventSource`、Pointer Events、`navigator.sendBeacon`（Dock）、Canvas `roundRect()`（波形/预览）。
- CSS 使用 `:has()`（`overlay.css:69`）、`aspect-ratio`、`conic-gradient`、`mask-composite: exclude` / `-webkit-mask-composite: xor`、CSS 自定义属性、`prefers-reduced-motion`。其中 `:has()` 与 Canvas `roundRect()` 需要较新的 Chromium；建议以 **Chromium 99+** 作为最低浏览器基线，并在目标 OBS Studio 的 CEF 版本上实测（OBS 30+ 通常满足，但必须验证，不能只凭源码假设）。OBS 侧另需关闭“不可见时关闭源”以符合节流前提（`使用/overlay/README.md`）。
- `overlay.js` 本身不使用 top-level await；`editor.js` 使用异步 IIFE；`使用/tools/obs-ws.mjs` 使用 top-level await 与全局 `WebSocket`，属于 Node 侧要求，不是浏览器侧要求。
- 原 README 要求 Node.js 20+；但 `obs-ws.mjs` 未 `import WebSocket` 而直接使用全局 `WebSocket`，Node 20 默认可能不可用（需实验 flag），实际稳定运行建议 Node 22+；本机实测 Node `v24.24.0`。该差异应在原生替换前记录为环境风险。
- 服务端 `server.mjs` 为零依赖 Node 服务，浏览器端不依赖构建工具、打包器或 npm 运行时；叠层静态文件直接由 Node 服务提供。

## 12. 迁移时必须保留 / 需要决策的点

1. **必须保留**：四种形态的可见区块与布局差异、四套主题色值、`panel.decos` 四装饰、`layout.deco[]` 自由装饰、ambient 四类粒子、reveal 两种模式、唱片/波形/上传图、`showHistory/showList` 同时显示逻辑、`reportBounds()` 的 1080×1920 坐标语义、`edit=1` 编辑器能力与 `settings.layout` 兼容读取。
2. **需要明确**：普通 `/overlay` 的控制排点击目前不生效（仅 `body.edit` 生效）；若希望 OBS 交互窗口直接控制，需要在原生兼容层中补显式交互模式或调整判断。
3. **需要明确**：`canvas/accent/songSize/showBlindbox` 等遗留字段是否继续写入默认配置、如何迁移；`panel.custom` 的 `sub/acc2/acc3` 是否在编辑器开放。
4. **需要明确**：`prefers-reduced-motion` 是否覆盖 Canvas 粒子/波形；`backdrop-filter` 已从当前 CSS 移除（LOG-066），迁移时不要无意加回造成 OBS CEF 透明页性能回退。
5. **验证缺口**：本报告未做 OBS 内实际渲染截图对比；Phase 4 兼容层完成后，应在目标 OBS 版本、1080×1920@60、四形态 × 五主题（含 custom）× 编辑模式上做视觉回归与截图基线。
