# A11y 审查报告

- 审查对象：crates/desktop-ui/src/widgets.slint、crates/desktop-ui/src/ui.rs、crates/desktop-ui/src/editor.slint
- 审查范围：NavButton、ActionButton、TextField、ToggleField、叠层编辑器和总览、点歌队列、待处理、曲库、直播设置、点歌规则、快捷键、弹幕事件、点歌统计、直播管理、关于页面
- 审查方式：静态检查 Slint accessibility 属性、焦点相关属性和键盘事件处理，结合关键页面的交互路径检查
- 本报告只记录发现和建议，没有修改源码

## 结论

当前 UI 的无障碍覆盖属于“按钮和文本有部分基础语义，完整键盘可达性和状态表达不足”。

ActionButton 和 NavButton 已提供 button 角色、可读标签和默认无障碍动作。TextField 内部的 TextInput 可以获得原生文本输入焦点，并且有可见的焦点边框。叠层编辑器中的 Swatch 和 ArtButton 也提供了按钮角色和标签。

主要问题是所有主操作按钮和导航按钮都通过 TouchArea 响应点击，但没有建立可供 Tab 遍历的焦点节点，也没有可见的键盘焦点状态。ToggleField 完全没有无障碍角色、标签或状态表达。输入框的 placeholder 只是绘制出来的 Text，没有成为输入控件的可编程名称。总览中有两个可点击的统计卡片直接使用裸 TouchArea，弹窗也没有焦点进入、焦点限制和 Escape 关闭路径。

因此，鼠标操作路径基本存在，键盘用户、屏幕阅读器用户和需要依赖清晰状态反馈的用户仍然无法完整完成主播工作流。

## 发现汇总

| ID | 严重度 | 区域 | 问题 |
| --- | --- | --- | --- |
| A11Y-01 | 高 | ActionButton、NavButton、所有关键页面 | 自定义按钮没有键盘焦点节点，Tab 无法稳定到达主导航和操作按钮 |
| A11Y-02 | 高 | ToggleField、直播设置、点歌规则、叠层编辑 | 开关没有 accessible-role、accessible-label、勾选状态或默认动作 |
| A11Y-03 | 高 | TextField、曲库、队列、设置、叠层编辑 | 输入框没有明确的 accessible name，placeholder 与视觉标签未绑定 |
| A11Y-04 | 高 | 总览的待处理和失败/跳过卡片 | 裸 TouchArea 负责导航，没有角色、标签、键盘焦点和焦点视觉 |
| A11Y-05 | 高 | 改名、场次确认弹窗 | 没有弹窗语义、初始焦点、焦点限制或 Escape 关闭处理 |
| A11Y-06 | 中 | 队列和叠层编辑器 | “↑”“↓”“+”“−”“‹”“›”等按钮的 accessible label 只有符号，缺少动作和对象 |
| A11Y-07 | 中 | 选中状态和规则策略 | selected、checked 等状态主要只改变颜色，没有向辅助技术暴露状态 |
| A11Y-08 | 中 | 关键页面整体 | 没有发现统一的 FocusScope、forward-focus、focus-on-tab-navigation 或页面级键盘导航策略 |

## 详细发现

### A11Y-01：主按钮和导航按钮没有键盘焦点

证据：

- crates/desktop-ui/src/widgets.slint:3-45 的 ActionButton 使用 TouchArea.clicked，只设置了 accessible-role: button、accessible-label 和 accessible-action-default
- crates/desktop-ui/src/widgets.slint:48-99 的 NavButton 使用同样的 TouchArea.clicked 模式
- ActionButton 和 NavButton 都没有 FocusScope、focus-on-tab-navigation、has-focus 或 key-pressed
- crates/desktop-ui/src/ui.rs:328-428 的侧边栏主导航全部使用 NavButton
- crates/desktop-ui/src/ui.rs 中的队列、待处理、曲库、设置、规则、快捷键、场次管理操作大量使用 ActionButton

在 Slint 1.19 中，TouchArea 本身不是可接受键盘焦点的元素。accessible-action-default 可以为辅助技术提供默认动作，但不能替代键盘 Tab 焦点链。因此当前实现不能保证用户用 Tab 到达“开始直播”“通过”“拒绝”“保存”“导出”“删除”等关键动作。

影响：

- 键盘用户无法从总览进入主导航和主要操作
- 直播开始、结束、审核、跳过、导出和删除等主播关键动作无法通过统一键盘路径完成
- 屏幕阅读器能识别部分按钮时，用户可能仍无法用键盘把焦点移动到这些按钮

建议：

1. 将可操作控件包装为可接受焦点的组件，或在组件内部引入 FocusScope
2. 为启用状态提供 focus-on-tab-navigation 和键盘 Enter/Space 触发逻辑
3. 使用 has-focus 增加高对比度焦点边框或焦点底色，不能只依赖 hover 或 pressed
4. 为侧边栏、主内容区和弹窗定义一致的焦点顺序
5. 验证 Tab、Shift+Tab、Enter、Space 在 980px 窗口下仍能完成主要操作

### A11Y-02：ToggleField 没有开关语义和状态

证据：

crates/desktop-ui/src/widgets.slint:184-228 的 ToggleField：

- 没有 accessible-role
- 没有 accessible-label
- 没有 accessible-enabled
- 没有 accessible-action-default
- 没有暴露 checked 的 accessible value 或 selected state
- 只有 TouchArea.clicked 修改 root.checked
- 没有 has-focus 相关的视觉样式

使用位置包括：

- crates/desktop-ui/src/ui.rs:1380-1384，自动开始新场次
- crates/desktop-ui/src/ui.rs:1417-1437，自动通过和粉丝团限制
- crates/desktop-ui/src/editor.slint:8-13 的 Check
- crates/desktop-ui/src/editor.slint:196-229，叠层显示内容和悬停控制条

影响：

辅助技术无法得知这是一个开关、当前是否打开或点击后会改变什么。键盘用户也不能把焦点移到这些开关并切换。

建议：

- 统一将控件暴露为 check-box 或项目采用的 switch 语义
- accessible label 应使用 label，而不是只读画面上的 Text
- 把 checked 映射为辅助技术可读取的状态
- 用 enabled 控制动作和语义
- 用 has-focus 绘制明显焦点环
- 测试“自动通过点歌”“仅限粉丝团成员”“隐藏唱片/波形”等状态切换的读屏反馈

### A11Y-03：TextField 缺少明确名称

证据：

crates/desktop-ui/src/widgets.slint:141-182 的 TextField：

- 内部 TextInput 没有 accessible-label
- placeholder 通过独立的 Text 绘制在 TextField 上方，但没有语义关联
- placeholder 的 Text 没有 accessible-role: none
- 容器本身没有 label 属性
- Field 在 crates/desktop-ui/src/widgets.slint:246-269 中绘制了视觉 Label，但没有把该标签传给内部输入控件

直接使用 TextField 的关键位置包括：

- crates/desktop-ui/src/ui.rs:961-986，总览手动添加歌曲和盲盒
- crates/desktop-ui/src/ui.rs:1299-1321，曲库表单
- crates/desktop-ui/src/ui.rs:1344-1348，曲库批量导入
- crates/desktop-ui/src/ui.rs:2346-2355，修改歌曲名弹窗
- 叠层编辑器中的 EditField，见 crates/desktop-ui/src/editor.slint:5-8 及其大量使用位置

需要说明的是，Slint 的 TextInput 默认具有 text-input 角色和文本值，因此输入本身并非完全没有语义。问题在于当前组件没有稳定的名称，辅助技术可能只能读出当前值或通用输入控件，而无法知道它是“歌曲名”“标签”“直播间 ID”还是“演唱提示词”。

影响：

- 曲库中连续的多个输入框难以区分
- 总览的“歌曲名”和“盲盒标签”不能依赖 placeholder 作为稳定名称
- placeholder 消失后，输入框仍缺少清晰的可访问名称
- 屏幕阅读器和自动化工具可能把装饰性 placeholder Text 当成额外文本节点

建议：

1. 为 TextField 增加 accessible-label 或 label 属性，并绑定到内部 TextInput
2. 视觉标签使用 Field 时同步成为 input 的 accessible name
3. placeholder 仅作为提示，不作为唯一名称
4. 将 placeholder Text 设为非语义装饰，避免与输入控件重复朗读
5. 为多行批量导入输入框提供“批量导入文本”的明确名称和用途说明
6. 为数字输入补充单位和范围说明，必要时使用适合的 spinbox 语义

### A11Y-04：总览存在没有语义的可点击卡片

证据：

- crates/desktop-ui/src/ui.rs:880-902 的“待处理”统计卡片通过 pending-touch := TouchArea 导航到待处理页
- crates/desktop-ui/src/ui.rs:942-955 的“失败 / 跳过”统计卡片通过 workflow-touch := TouchArea 导航到弹幕事件页
- 这两个 TouchArea 没有 accessible-role、accessible-label、默认动作或焦点样式

影响：

总览上有明确的“点击后查看”交互意图，但辅助技术只能看到卡片里的静态文本，不能发现这是一个可操作的导航入口。鼠标用户可以点击，键盘用户和读屏用户无法等价访问。

建议：

- 改用可聚焦的导航按钮或单独的 accessible action
- 标签应表达动作，例如“查看待处理点歌，当前 3 条”和“查看失败与跳过事件”
- 不要把整个卡片的统计文本和操作语义混成一个无名区域
- 加入焦点状态，确保焦点移动到卡片时有清晰反馈

### A11Y-05：弹窗没有焦点管理

证据：

改名弹窗位于 crates/desktop-ui/src/ui.rs:2317-2379：

- 遮罩层使用空的 TouchArea，没有语义
- 弹窗容器是普通 Rectangle，没有 dialog 角色或标题关联
- TextField 没有显式初始焦点
- 没有 Escape 关闭处理
- 按钮使用 ActionButton，但仍受 A11Y-01 的焦点问题影响

场次确认弹窗位于 crates/desktop-ui/src/ui.rs:2381-2472，存在相同问题。它包含删除、恢复和新建等高影响操作，更需要焦点和读屏上下文管理。

影响：

- 弹窗打开后，焦点可能留在背景页面
- Tab 可能继续进入不可见或背景控件
- 用户无法通过 Escape 取消
- 删除确认的标题、风险说明和确认操作没有明确的 dialog 上下文

建议：

1. 弹窗容器使用 dialog 语义并关联标题
2. 打开时将焦点移到标题、输入框或第一个明确操作
3. Tab 焦点限制在弹窗内部，关闭后恢复到触发按钮
4. Escape 关闭非破坏性弹窗，删除确认需要清晰的取消路径
5. 将删除风险、当前场次不可误删等信息作为可朗读的说明
6. 遮罩层标记为非语义装饰，避免读屏用户进入空的背景点击区域

### A11Y-06：符号按钮的名称不足以表达动作

证据：

由于 ActionButton 的 accessible label 直接绑定 root.label，以下控件会把视觉符号直接作为辅助技术名称：

- crates/desktop-ui/src/ui.rs:1077-1087，队列“↑”“↓”
- crates/desktop-ui/src/editor.slint:260-262，装饰参数“−”“+”
- crates/desktop-ui/src/editor.slint:303-306，贴纸选择“‹”“›”

影响：

“↑”可能表示上移、置顶或上一项，“+”可能表示增加尺寸、添加元素或放大。仅朗读符号无法说明目标对象和动作。

建议：

- 为组件增加可访问名称覆盖属性
- 使用“上移歌曲”“下移歌曲”“减少贴纸大小”“增加贴纸大小”“选择上一个贴纸”“选择下一个贴纸”等完整标签
- 保持按钮视觉上的短符号，但不要让符号成为唯一 accessible name
- 对禁用的边界按钮保留名称，并正确暴露 disabled 状态

### A11Y-07：选中和切换状态主要依赖视觉

证据：

- ActionButton 有 selected 属性，但 crates/desktop-ui/src/widgets.slint:17-40 只用颜色和边框表现，没有可访问选中状态
- NavButton 有 selected 属性，crates/desktop-ui/src/widgets.slint:59-91 只用颜色和左侧指示条表现
- ToggleField 的 checked 只在 crates/desktop-ui/src/widgets.slint:207-218 改变开关颜色和滑块位置
- 点歌规则的“允许 / 标记重复 / 直接拒绝”使用 ActionButton.selected，见 crates/desktop-ui/src/ui.rs:1463-1480
- 叠层编辑器的风格包选择使用 Choice.selected，见 crates/desktop-ui/src/editor.slint:87-102

影响：

低视力用户可以看到颜色变化，但辅助技术无法得知当前导航页、重复点歌策略或风格包选择。仅依赖颜色也会让色觉差异用户难以确认状态。

建议：

- 为导航和互斥选择暴露 selected/checked 状态
- 为重复点歌策略使用明确的 radio group 语义
- 为风格包选择使用 radio 或 selected button 语义
- 状态变化需要有可读的文本或 live status，至少在高影响设置页提供当前选择说明
- 保持颜色之外的边框、文字或图标差异

### A11Y-08：缺少统一的页面级焦点和键盘策略

证据：

对 crates/desktop-ui/src/widgets.slint、crates/desktop-ui/src/ui.rs 和 crates/desktop-ui/src/editor.slint 的静态搜索只发现：

- TextInput.has-focus 用于输入框边框
- input.accepted 用于文本提交
- 没有页面级 FocusScope
- 没有 forward-focus
- 没有 focus-on-tab-navigation
- 没有 key-pressed 或 key-released 作为 UI 组件的通用激活逻辑
- 可交互控件主要依靠 TouchArea.clicked

应用已有主播快捷键回调和热键设置，但这不等价于 UI 控件的键盘焦点可达性。F1 到 F9 可以触发直播动作，却不能替代 Tab、Enter、Space 对导航、表单和确认弹窗的基本支持。

建议：

- 在主窗口建立稳定的焦点容器和焦点顺序
- 让页面切换后焦点进入当前页面标题或第一个主要操作
- 让 ScrollView 内的焦点项能够滚动到可见区域
- 对列表行操作定义可预测的顺序
- 在自动化测试中加入键盘遍历和焦点可见性检查

## 关键页面影响矩阵

| 页面 | 可读内容 | 可操作语义 | 键盘可达性 | 主要问题 |
| --- | --- | --- | --- | --- |
| 总览 | 文本和数量基本可读 | 主按钮有按钮语义，两个统计卡片没有 | 不完整 | A11Y-01、A11Y-03、A11Y-04 |
| 点歌队列 | 歌曲和状态文本可读 | 队列操作使用 ActionButton | 不完整 | A11Y-01、A11Y-06 |
| 待处理 | 点歌人、规则信息和通过/拒绝文本可读 | 通过/拒绝有按钮语义 | 不完整 | A11Y-01、A11Y-05 相关复用 |
| 曲库 | 列表文本可读 | 编辑、删除、保存有按钮语义 | 不完整 | A11Y-01、A11Y-03 |
| 直播设置 | 视觉标签和说明完整 | 自动开始使用 ToggleField | 不完整 | A11Y-01、A11Y-02、A11Y-03 |
| 点歌规则 | 规则说明和输入视觉清晰 | 选项和开关可鼠标操作 | 不完整 | A11Y-01、A11Y-02、A11Y-07 |
| 快捷键 | 字段标签可见 | 恢复和保存有按钮语义 | 不完整 | A11Y-01、A11Y-03 |
| 弹幕事件 | 事件文本和决策文本可读 | 当前页面主要是只读列表 | 基本无可操作焦点需求 | 需要保持事件顺序和状态朗读，暂无交互控件 |
| 点歌统计 | 摘要、排行和空状态可读 | 当前页面主要是只读内容 | 基本无可操作焦点需求 | 需要关注长列表的朗读顺序 |
| 直播管理 | 场次信息可读 | 新建、导出、恢复、删除有按钮语义 | 不完整 | A11Y-01、A11Y-05 |
| 叠层编辑 | 视觉结构完整 | 按钮、风格、贴纸和开关可鼠标操作 | 不完整 | A11Y-01、A11Y-02、A11Y-06、A11Y-07 |
| 关于与许可 | 文本可读 | 无主要业务操作 | 影响较小 | 主要依赖文本朗读顺序 |

## 建议的修复优先级

### 第一优先级：建立可达操作

1. 修复 ActionButton 和 NavButton 的 Tab 焦点、Enter/Space 激活和焦点视觉
2. 修复 ToggleField 的开关语义、checked 状态、键盘操作和焦点视觉
3. 将总览的两个裸 TouchArea 改为可访问的导航操作
4. 处理改名和场次确认弹窗的初始焦点、焦点范围、Escape 和焦点恢复

### 第二优先级：补足控件名称和状态

1. 给 TextField 提供 label 到内部 TextInput 的 accessible name 绑定
2. 给上下、加减、前后切换按钮提供描述性 accessible label
3. 将导航选中、规则策略选中、风格包选中和开关 checked 状态暴露给辅助技术
4. 为禁用控件正确暴露 disabled 状态

### 第三优先级：页面级验证

1. 用键盘从总览完成开始直播、进入队列、审核一条点歌、开始播放、跳过和结束直播
2. 用键盘完成直播设置、点歌规则、快捷键和叠层编辑的保存
3. 用键盘在直播管理中导出、恢复并安全取消删除
4. 用 Windows 屏幕阅读器或至少通过 Slint accessibility tree 检查控件名称、角色和状态
5. 验证窗口切页、ScrollView 滚动和弹窗关闭后焦点不会丢失

## 验收清单

- [ ] Tab 可以到达侧边栏所有可用导航项
- [ ] Tab 可以到达当前页面所有主要操作
- [ ] Enter 或 Space 可以激活焦点中的按钮和开关
- [ ] 所有焦点都有清晰、非颜色单独依赖的视觉状态
- [ ] 每个输入框都有稳定的 accessible name
- [ ] 每个开关都能读出名称和当前开关状态
- [ ] 互斥选择能读出当前选项
- [ ] 队列中的符号按钮能读出完整动作
- [ ] 总览可点击统计卡片能通过键盘访问
- [ ] 弹窗打开后焦点进入弹窗
- [ ] 弹窗 Tab 不会跑到背景页面
- [ ] Escape 能关闭适用的弹窗
- [ ] 弹窗关闭后焦点回到触发它的按钮
- [ ] 删除确认包含可朗读的风险说明
- [ ] 关键工作流可以完全不依赖鼠标完成

## 验证记录

- 已检查三份 Slint 文件中的 accessible-*、TouchArea 和焦点相关属性
- 已按页面分支检查 ConsoleWindow 的主要工作流页面
- 已确认本次没有修改源码或其他文件

