# 叠层编辑 tab 7 审计报告

审计对象

- 主壳层中 tab == 7 到 OverlayEditor 的挂载关系
- crates/desktop-ui/src/editor.slint
- crates/desktop-ui/src/canvas.slint
- crates/desktop-ui/src/console/editor.rs
- crates/desktop-ui/src/draft.slint
- 叠层状态在 model.rs、backend.rs 中的同步与保存边界
- 浏览器叠层适配器 assets/overlay/overlay.js 和 overlay.css

审计结论

叠层编辑已经具备较完整的基础框架。左侧有独立实时画布，右侧按样式、内容、装饰、盲盒、氛围和教程分区，修改会进入 OverlayDraft，保存会通过 UpdateOverlayLayout 写入运行时，撤回会重新读取已保存配置，外部配置变化也能触发冲突提示。装饰列表为空时有明确空状态，未开播和等待点歌状态会在画布中显示。

当前最大问题是预览适配不完整。默认的随身听样式无法预览盲盒揭晓条，非随身听样式的原生画布与浏览器叠层采用了两套不同的布局逻辑，部分设置因此不会在预览中真实反映。窗口最小尺寸也没有满足双栏编辑器的空间要求。

## 发现项

### P1-01 最小窗口宽度不足以容纳双栏编辑器

位置

- crates/desktop-ui/src/ui.rs:89-92 将窗口最小尺寸设为 980 × 610
- crates/desktop-ui/src/editor.slint:450-501 将编辑器固定为横向布局
- 预览栏最小宽度为 300px
- 右侧设置栏最小宽度为 480px
- 两栏间距为 24px
- 编辑器自身左右 padding 合计 48px

在 980px 窗口下，侧边栏约为 192px，内容区再扣除左右页面 padding 后只剩约 756px。编辑器内部可用宽度约 708px，但两个子栏的最小宽度与间距合计为 804px，右侧内容会发生压缩或溢出。当前没有在窄窗口下切换为纵向布局、折叠预览或减少最小宽度的逻辑。

影响

- 最小支持窗口下无法同时完整使用预览和设置
- 保存栏、分区按钮和字段可能被挤出可视区域
- 与 ConsoleWindow 声明的最小窗口尺寸不一致

建议

增加窄窗口断点，将 OverlayEditor 改成上下布局，或者在窄窗口下允许预览栏收缩并保持右侧编辑栏完整可用。修复后应在 980px 宽度下手工检查滚动和保存区。

### P1-02 随身听样式的盲盒揭晓条无法实时预览和拖动

位置

- crates/desktop-ui/src/editor.slint:343 文案承诺可以在左侧画布拖动“盲盒揭晓”条
- crates/desktop-ui/src/canvas.slint:312 的揭晓条只在 !root.use-svg 时创建
- root.use-svg 在随身听样式下为真
- crates/desktop-ui/src/console/editor.rs:522-526 只根据运行时已经存在的 state.reveal.at 判断揭晓是否活动，没有为编辑器生成预览状态

默认的 walkman 样式使用 SVG 预览。编辑器切到“盲盒”分区时，随身听画布不会创建可拖动的揭晓条，SVG 也只有在真实运行时已经发生盲盒抽取时才会绘制揭晓状态。主播无法确认位置、宽度、字号和字体效果，和页面说明不一致。

建议

在编辑器模式下为揭晓层提供独立的预览开关或合成的 preview reveal 状态。该状态只用于画布预览，不应写入真实场次状态。拖动时仍然绑定 reveal-x 和 reveal-y，保存后再由浏览器叠层使用正式布局。

### P1-03 非随身听样式的原生预览与浏览器输出不是同一套布局

位置

- crates/desktop-ui/src/console/editor.rs:530-544 只有 walkman 使用 SVG，其他样式清空 scene_image
- crates/desktop-ui/src/console/editor.rs:548-552 仍然对所有样式调用 build_walkman_scene
- crates/desktop-ui/src/canvas.slint:111-240 使用一套简化的面板、艺术图、标题、进度和控制条结构
- assets/overlay/overlay.css:150-178 对 list、band、tall 使用完全不同的 CSS 结构和尺寸规则

例如浏览器的 band 样式会显示艺术图，并将面板改成横向布局。build_walkman_scene 只在 form == walkman 时提供艺术图几何，原生画布中的 scene-has-art 因此会关闭，横带预览看不到浏览器输出中的艺术图。列表和竖长样式的标题、队列行、进度条以及隐藏项也各自有浏览器规则，原生画布没有等价的布局实现。

影响

- 预览中看到的画面可能与 OBS 浏览器源不一致
- 主播在编辑器里做出的调整无法可靠验证最终直播画面
- “原生画布和浏览器输出使用同一套布局配置”的说明目前只对随身听样式基本成立

建议

为四种样式统一使用同一个场景模型，或让原生画布直接复用浏览器叠层的渲染结果。至少应为 list、band 和 tall 增加对应的场景几何和内容可见性规则，并覆盖艺术图、队列行、进度条和空状态。

### P1-04 非随身听预览没有遵守“队列显示行数”设置

位置

- crates/desktop-ui/src/editor.slint:184 提供“队列显示行数”字段
- crates/desktop-ui/src/console/editor.rs:100 会校验并保存 panel.listCount
- crates/desktop-ui/src/canvas.slint:66 将画布行数绑定到 D.queue-count
- crates/desktop-ui/src/canvas.slint:252-261 按队列数量创建行，并使用“待唱歌曲”占位文本

D.list-count 只参与保存和随身听 SVG 的服务端场景计算，非随身听的原生画布并没有使用它。预览可能显示超过设置数量的行，或者在没有真实歌曲详情时重复显示“待唱歌曲”。这会让主播误以为设置没有生效或误判最终排版。

建议

使用 min(D.queue-count, D.list-count) 控制预览行数，并为预览提供与真实队列对应的歌曲标题、点歌人和当前项状态。listCount == 0 的语义应和浏览器叠层保持一致。

### P2-01 非随身听氛围预览是静态的，速度和帧率设置没有反映

位置

- crates/desktop-ui/src/editor.slint:375-387 提供粒子数量、速度和 FPS 设置
- crates/desktop-ui/src/canvas.slint:98-105 只根据粒子索引和数量计算固定位置
- 该分支没有使用 D.speed，也没有使用 D.render-fps，粒子位置不随预览时间变化

随身听 SVG 由 Rust 渲染器使用速度和帧率计算，其他样式的原生画布却显示静态粒子。主播无法通过预览判断动画密度、速度和性能表现。

建议

让非随身听分支使用与 SVG 渲染器相同的时间和速度计算，或明确将这些设置标为只影响随身听样式。若采用定时更新，应根据 render-fps 节流，而不是每个 UI tick 都重绘。

### P2-02 同步状态文案在有未保存修改时仍显示“预览与输出同步”

位置

- crates/desktop-ui/src/editor.slint:490
- 同一组件在 493 行另有“预览已更新，保存后才会同步到直播配置”的说明

当 D.dirty == true 且叠层没有隐藏时，状态芯片仍显示“预览与输出同步”，下面的辅助文案才说明保存前不会同步到直播配置。两个状态相互冲突，主播容易把“本机预览同步”理解为“OBS 已经同步”。

建议

将状态芯片拆成明确的三态，例如“已保存并同步”“本机预览有未保存修改”“直播叠层已隐藏”，并在冲突时使用独立的“外部配置已变化”状态。

### P2-03 无效输入会静默沿用上次有效预览，字段本身没有即时错误反馈

位置

- crates/desktop-ui/src/console/editor.rs:505-516 在 form_patch 失败时回退到 preview-layout
- crates/desktop-ui/src/console/editor.rs:545-546 仍会将回退后的布局写回预览缓存
- crates/desktop-ui/src/editor.slint:493 只显示普通的未保存提示
- 保存时才在 console/editor.rs 的 on_save 中通过 notice 返回错误

这种容错可以避免预览突然变空，但主播在编辑字段时看不到哪个字段无效，预览也可能继续展示旧值。直到点击保存才知道修改没有被接受。

建议

为数字和颜色字段提供即时校验状态，保存按钮在存在错误时禁用或给出明确错误数量。回退旧布局时应同时显示“预览沿用上次有效值”的提示。

### P2-04 冲突处理能检测并覆盖，但没有展示冲突字段或二次确认

位置

- crates/desktop-ui/src/console/editor.rs:341-347 通过 baseline 与当前布局签名检测外部变化
- crates/desktop-ui/src/editor.slint:543-555 显示冲突条
- crates/desktop-ui/src/editor.slint:577 将保存按钮改为“覆盖并保存”
- crates/desktop-ui/src/console/editor.rs:215-225 保存时直接派发整个布局补丁

冲突检测和“撤回加载新配置”路径已经存在。继续保存会明确覆盖外部配置，但 UI 没有告诉主播哪些字段发生了冲突，也没有在点击覆盖前提供二次确认。当前实现适合单人本地编辑，多个编辑入口并存时仍有误覆盖风险。

建议

至少展示“外部修改了样式 / 内容 / 装饰”等字段级摘要。若冲突存在，覆盖按钮应先弹出确认，确认后再写入整个布局。

## 已确认通过的能力

- tab == 7 正确挂载 OverlayEditor
- 左侧有 9∶16 预览画布，支持面板拖动、面板宽度调整和装饰拖动
- 右侧同时提供样式、内容、装饰、盲盒、氛围和教程分区
- 样式、内容、装饰、盲盒和氛围修改都会设置 D.dirty
- 底部保存栏提供保存与撤回入口
- 保存成功后清除 dirty 和 conflict，并重新同步窗口状态
- 撤回会清空未保存草稿并重新读取已保存配置
- 外部布局变化可通过 baseline 检测为冲突
- 装饰为空时显示“还没有添加装饰”的空状态
- 未开播和等待点歌状态会在实时画布中显示
- 后端对面板、揭晓、粒子和帧率字段做了范围校验
- cargo check -p zhouzhou-desktop-ui 通过，仅有两个既有未使用 import 警告
- cargo test -p zhouzhou-desktop-ui console::editor::tests --lib 通过，7 项测试全部通过

## 建议修复优先级

1. 先解决 P1-02、P1-03 和 P1-04，确保主播看到的预览确实代表最终输出
2. 解决 P1-01，保证声明的最小窗口尺寸可用
3. 再处理 P2-01 到 P2-04，改善动画反馈、输入校验和冲突决策
4. 增加四种样式的截图或场景级回归测试，覆盖空状态、未开播、播放中、盲盒揭晓、外部冲突和窄窗口

本次审计只新增本报告文件，未修改任何源码。
