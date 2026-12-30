# Desktop UI Slint Token Audit

审查日期：2026-12-29
审查范围：crates/desktop-ui/src/**/*.slint
审查目标：找出 spacing、padding、border-radius、输入框高度、按钮高度和相关关键布局中仍然存在的非 Token 值。
本报告只记录问题，没有修改任何 Slint 源码。

## 结论摘要

- 共检查 5 个 Slint 文件：canvas.slint、design-tokens.slint、draft.slint、editor.slint、widgets.slint。
- widgets.slint 的通用按钮、导航、输入框、开关和保存行高度已经基本使用 DesignTokens。
- editor.slint 仍有较多页面级固定高度、固定宽度、内部偏移和少量非 Token 圆角。这是当前最值得优先处理的区域。
- canvas.slint 中存在大量固定像素值，但大部分属于 9:16 叠层预览的绘制几何、装饰尺寸或点击手柄，不应直接套用普通控制台的 8px 间距 Token。外层预览容器和提示区仍可统一。
- draft.slint 没有发现 spacing、padding、border-radius 或像素尺寸属性。design-tokens.slint 中的像素值属于 Token 定义本身，不计入问题。
- 没有发现字面量 padding 或字面量 spacing。现存问题主要是 height、width、x/y 和 border-radius 的固定值。

## Token 基线

当前定义在 crates/desktop-ui/src/design-tokens.slint。

| 类别 | 已有 Token |
| --- | --- |
| 间距 | space-1 到 space-10，4 / 8 / 12 / 16 / 20 / 24 / 32 / 40 / 48 / 64px |
| 圆角 | radius-sm 6px、radius-md 8px、radius-lg 12px、radius-xl 16px |
| 控件高度 | input-height 40px、nav-item-height 44px、button-height 36px |

建议继续使用现有 Token。若确实需要组件专用值，应先扩展 Token 文件，再在组件中引用，避免继续增加散落的固定像素值。

## 优先级一：editor.slint 页面布局值

文件：crates/desktop-ui/src/editor.slint

### 1. 主题色选择器 Swatch

| 行 | 当前值 | 问题 |
| --- | --- | --- |
| 25 | height: 58px | 不是现有高度 Token，且和其他紧凑选择器没有统一依据 |
| 32 | width: min(44px, ...) | 固定图标/色条宽度未使用 Token |
| 33 | height: 10px | 色条高度为字面量 |
| 35 | y: 10px | 色条纵向偏移为字面量 |
| 36 | border-radius: 5px | 非 DesignTokens.radius-* |
| 41-42 | y: 25px、height: 24px | 标签位置和高度为字面量 |

建议将选择器整体高度纳入组件 Token。色条可使用专用 swatch-size 或现有 space-* 组合。圆角应至少改为 radius-sm，标签不应依赖手工 y 坐标堆叠。

### 2. 编辑器标题和预览状态

| 行 | 当前值 | 问题 |
| --- | --- | --- |
| 65 | height: 47px | 标题区高度接近 48px，但没有使用 space-9 |
| 75 | height: 32px | 预览状态芯片高度没有 Token |
| 82-85 | y: 12px、8×8、border-radius: 4px | 状态点的偏移、尺寸和圆角使用字面量 |

建议标题区改成 space-9 或通过内容与 spacing 自动撑开。状态芯片高度可增加 status-height，状态点至少使用 space-1 / space-2。若状态点需要圆形，应使用 border-radius: self.width / 2，避免新增多个近似圆角值。

### 3. 位置与大小工具条

| 行 | 当前值 | 问题 |
| --- | --- | --- |
| 136 | height: 36px | 与 DesignTokens.button-height 数值相同，但没有引用 Token |
| 140 | width: 102px | “居中对齐”按钮宽度为页面专用字面量 |

height: 36px 应直接使用 DesignTokens.button-height。按钮宽度可使用语义 Token，或者让按钮根据文本和水平 padding 自适应，避免以 102px 维持布局。

### 4. 插画按钮和装饰控制

| 行 | 当前值 | 问题 |
| --- | --- | --- |
| 236 | height: 82px | 插画按钮高度为非网格值 |
| 242 | x/y 中包含 40px、8px | 图片尺寸和纵向偏移为字面量 |
| 243 | y: 53px、height: 24px | 标签依赖固定坐标 |
| 258 | height: 36px | StepControl 高度应引用 button-height |
| 260、262 | 按钮 width: 40px | 与 space-8 数值相同，但未引用 Token |
| 261 | width: 74px | 数值没有 Token |
| 281 | height: 72px | 装饰空状态容器为非 Token 高度 |
| 296 | height: 38px | 选中装饰工具条为非 Token 高度 |
| 303、305 | 按钮 width: 38px | 与工具条高度重复，但仍是字面量 |
| 306 | 按钮 width: 65px | “移除”按钮宽度为页面专用字面量 |

建议把 ArtButton 改为布局驱动的上下结构，减少 x/y 定位。StepControl 使用 DesignTokens.button-height，小按钮宽度可以使用 space-8。38px、65px、74px 需要决定是采用内容自适应，还是增加明确的组件宽度 Token。

### 5. 教程页的地址栏和复制按钮

| 行 | 当前值 | 问题 |
| --- | --- | --- |
| 403 | height: 40px | 与 input-height 相同，却没有引用 Token |
| 409 | x: 9px | 地址文字的左右内嵌未使用 Token |
| 410 | width: parent.width - 18px | 与 9px 偏移耦合，难以保持统一 |
| 421 | width: 86px | 复制按钮宽度为字面量 |

建议地址栏容器直接使用 DesignTokens.input-height。TextInput 的左右位置使用 space-2 或 space-3，并通过两个边距表达宽度，而不是写 -18px。复制按钮应采用内容自适应或语义宽度 Token。

### 6. OverlayEditor 外壳中的固定尺寸

| 行 | 当前值 | 问题 |
| --- | --- | --- |
| 457-459 | min/preferred/max-width: 300/360/410px | 左侧预览栏的三档宽度未集中定义 |
| 469 | height: 30px | 预览栏标题行没有 Token |
| 476 | min-height: 280px | 画布预览区域最小高度为页面字面量 |
| 499-500 | min/preferred-width: 480/640px | 右侧编辑栏宽度未集中定义 |
| 503 | height: 70px | 右侧编辑器标题卡片高度为字面量 |
| 523 | height: 36px | 分区标签行应引用按钮高度或专用 Tab 高度 |
| 531 | height: 50px | 样式提示区高度为字面量 |
| 536 | width: parent.width - 110px | 提示文字和按钮通过 110px 偏移耦合 |
| 541 | x/y/width: parent.width - 88px / 8px / 78px | 教程按钮使用绝对定位和多个非 Token 值 |
| 544 | height: 42px | 冲突提示区高度为字面量 |
| 564 | height: 54px | 底部保存区高度为字面量 |

外层 spacing: DesignTokens.space-6、padding: DesignTokens.space-6、卡片圆角和内层 padding 已经正确接入 Token。下一步应优先处理右侧标题、Tab、提示条和底部操作条。提示条建议使用 HorizontalLayout 加 horizontal-stretch，避免 width: parent.width - 110px 和 x: parent.width - 88px 形成脆弱的手工对齐。

min-height: 0px 是 Slint 中常见的可收缩布局哨兵值，不属于视觉间距，不建议为它建立 Token。

## 优先级二：widgets.slint 通用组件残留值

文件：crates/desktop-ui/src/widgets.slint

### 已经符合 Token 的部分

- ActionButton 的普通高度使用 DesignTokens.button-height。
- ActionButton 的紧凑高度使用 DesignTokens.space-7。
- NavButton 的普通高度使用 DesignTokens.nav-item-height。
- TextField 的单行高度使用 DesignTokens.input-height。
- ToggleField 高度使用 DesignTokens.input-height。
- SaveRow 高度使用 DesignTokens.button-height。
- 通用 Card 的 padding、spacing 和圆角均使用 Token。
- 输入框内部 x/y、宽度和多行高度已经使用 Token 组合。

### 仍需关注的值

| 行 | 当前值 | 优先级 | 说明 |
| --- | --- | --- | --- |
| 67 | width: 3px | 低 | 导航激活指示条是视觉标记，可保留专用值，也可增加 nav-indicator-width |
| 105 | min-height: 104px | 中 | MetricCard 的最小高度未进入 Token。若该组件继续保留，应增加语义高度或改为内容驱动 |
| 119 | width: 5px | 低 | 指标卡片色条宽度为视觉标记，可增加 metric-accent-width |
| 209 | border-radius: DesignTokens.space-3 | 中 | 数值已经被 Token 管理，但使用的是 spacing Token。应改为语义圆角 Token，或使用 self.height / 2 表达开关轨道的胶囊形状 |
| 258 | preferred-width: 160px | 中 | Field 的默认宽度没有语义 Token。窄窗口下可能影响字段分配 |
| 296 | width: 102px | 中 | “撤回更改”按钮宽度为固定页面值 |
| 301 | width: 135px | 中 | 主保存按钮宽度为固定页面值 |

按钮和输入框的高度没有发现未 Token 化的关键问题。这里的主要问题是固定宽度和 MetricCard 最小高度，以及圆角命名空间混用。

## 优先级三：canvas.slint 预览画布值

文件：crates/desktop-ui/src/canvas.slint

Canvas 是叠层实时预览和输出几何的实现。它不是普通控制台表单，因此不应把所有内部绘制尺寸强行映射到全局间距 Token。以下分为两类。

### 可考虑接入 Token 的外层编辑器值

| 行 | 当前值 | 建议 |
| --- | --- | --- |
| 64 | max(9px, root.unit * 3.5) | 9px 是画布最小线高，若只用于预览可保留，否则增加 overlay-min-line |
| 68 | border-radius: 14px | 外层预览容器可改为 DesignTokens.radius-xl，但需要先导入 Token |
| 74-75 | x: 12px、y: 9px、-24px、height: 23px | 顶部提示区属于编辑器外壳，建议使用 Token 和布局容器 |
| 83、86 | -30px、-100px、y: 38px | 预览画布可用外层布局来表达边距，减少硬编码 |
| 333 | x: 8px、y: root.height - 52px、height: 40px、width: root.width - 16px | 底部提示区明显属于编辑器 UI，建议使用 space-2、input-height 和布局容器 |

这些值直接影响左侧预览工作区的可读性和窄窗口表现，优先级高于画布内部装饰值。

### 应保留为画布渲染参数，或单独建立 Overlay Token

| 行 | 当前值 | 说明 |
| --- | --- | --- |
| 115 | root.unit * 4 | 面板圆角随画布单位缩放 |
| 122、127、130-131 | -2px、16px、4px、8×8 | 丝带、星标和票券切口的装饰几何 |
| 144、150、155 | 1.4、self.width / 2 | 唱片和圆形装饰的比例几何 |
| 163-165 | 1px、/15、比例高度 | 波形绘制参数 |
| 253、257、259 | 3px、border-radius: 3px、x: 5px、-9px | 队列行在叠层画布中的紧凑排版 |
| 266-267 | 2px、3px、border-radius: 4px | 已唱记录画布元素 |
| 273、276-277 | 18×18、radius: 5px、14px 字号 | 编辑手柄的命中区域和视觉提示 |
| 295 | border-width: 1px | 画布装饰选中边框 |
| 316-318 | min-height: 28px、border-radius: self.height/2、2px 边框 | 盲盒揭晓条的输出几何 |

这些值服务于叠层的比例和绘制效果。若未来需要统一，建议建立独立的 OverlayTokens，不要把画布的比例参数混入控制台布局 Token。

## 间距和圆角一致性问题

1. 页面层 spacing 已经较完整地使用 DesignTokens.space-*，主要缺口在固定尺寸属性和绝对定位。
2. editor.slint 的 border-radius 大多已经使用 DesignTokens.radius-*，但 Swatch 的 5px、状态点的 4px 仍为字面量。
3. widgets.slint 的开关轨道使用 DesignTokens.space-3 作为圆角。虽然数值可追溯，但命名语义不一致，建议改为 radius-* 或几何表达式。
4. canvas.slint 未导入 DesignTokens，外层容器因此仍使用 14px、3px、4px、5px 等固定圆角。
5. 未发现普通页面中直接写 padding: 13px、spacing: 19px 等离散值。现有非网格值主要集中在组件高度、按钮宽度、像素偏移和画布专用几何。

## 输入框和按钮高度审查

### 已通过

- ActionButton 普通模式：DesignTokens.button-height
- ActionButton 紧凑模式：DesignTokens.space-7
- NavButton 普通模式：DesignTokens.nav-item-height
- NavButton 紧凑模式：DesignTokens.space-7
- TextField 单行：DesignTokens.input-height
- TextField 多行：DesignTokens.space-10 + DesignTokens.space-6
- ToggleField：DesignTokens.input-height
- SaveRow：DesignTokens.button-height

### 仍需处理

- editor.slint:136 的 36px 工具条高度
- editor.slint:258 的 36px StepControl 高度
- editor.slint:403 的 40px 地址栏高度
- editor.slint:523 的 36px Tab 行高度
- editor.slint:25、236、281、296、503、531、544、564 等页面专用高度

其中 36px 和 40px 已分别对应现有 button-height 与 input-height，应直接引用 Token。其他高度需要结合内容和窄窗口测试决定是采用现有 Token 组合，还是扩展少量语义高度 Token。

## 建议的处理顺序

1. 先处理 editor.slint 中与普通控制台布局直接相关的值：工具条、地址栏、Tab、提示条、保存区和 Swatch。
2. 统一固定按钮宽度，优先改为内容自适应。确实需要统一宽度时，在 design-tokens.slint 增加语义名称，而不是继续写 86px、102px、135px。
3. 修正 widgets.slint:209 的圆角 Token 语义，并评估 MetricCard 的 104px 最小高度。
4. 将 canvas.slint 外层预览容器、顶部状态提示和底部提示区与控制台 Token 对齐。
5. 对画布内部的 3px、4px、5px、18px、28px 等绘制值保持独立。若未来需要统一，新增 OverlayTokens，不要把画布的比例参数混入控制台布局 Token。
6. 完成后运行 Slint 编译和窄窗口手工检查，重点观察 980px 宽度下右侧编辑栏、提示条和底部操作区是否被固定宽度挤压。

## 验证记录

本次使用文本扫描检查了：

- 所有 *.slint 文件中的像素字面量
- spacing
- padding 及四向 padding
- border-radius
- height、min-height、preferred-height
- width、min-width、preferred-width

本次没有运行源码修改、格式化或构建命令，以确保只产生本报告文件。工作区已有的其他未提交改动未纳入本次审查提交。
