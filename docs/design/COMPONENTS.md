# Fullfold 共享组件

与 [设计系统](DESIGN_SYSTEM.md) 一起读。按任务找入口，按 [焦点与快捷键](FOCUS_AND_SHORTCUTS.md) 绑定行为。

路径从 `crates/app/src/` 起算。

英文标题是组件角色。代码名用反引号标出。「待收编」列出尚未达标的实现。

## 先选入口

| 我要做什么 | 首选入口 | 由谁负责 |
| --- | --- | --- |
| 执行动作 | `text_button` | `ui/widgets/controls.rs` |
| 排工具键 | `pill_single_group`、`pill_group` | `ui/widgets.rs`、`ui/shared/pill.rs` |
| 切换模式 | `ghost_seg`、`ghost_seg_option` | `ui/widgets.rs` |
| 弹出选项 | `menu_panel` | `ui/menu.rs` |
| 承载模态内容 | `backdrop`、`centered` | `ui/shared/modal_shell.rs` |
| 输入名称、确认删除 | `dialog_meta`、`render_dialog` | `ui/dialog.rs`、`ui/overlay/dialog.rs` |
| 报告结果 | `show_notice`、`notify_failure` | `app/notices_and_capture.rs` |
| 排设置卡与行 | `section`、`setting_row` | `ui/settings/rows.rs` |
| 开关、复选 | `toggle_switch`、`checkbox_visual` | `ui/widgets/controls.rs` |
| 解释图标 | `with_icon_tip` | `ui/tooltip.rs` |

先用现有变体。缺状态、尺寸或定位能力时扩展以上入口，在最小适用范围共享。

业务页提供数据、动作、禁用原因和真实锚点。禁止复制组件后调整数值。

## 外观与内容

- 颜色读 `palette.rs` 的 `Palette` 和语义函数。设置用 `ui/settings/style.rs` 的 `SettingsStyle`。
- 禁止业务页裸写十六进制色值、私配描边和阴影。用户输入的色号与素材取色属于数据。
- 间距、字号、图标和控件尺寸读 `ui/metrics.rs`。圆角取 `palette.rs`。
- 标题与正文先查 `t_title_l`、`t_title_m`、`t_body`、`t_caption`。图标走 `icon_el`。
- 普通卡片投影用 `card_shadow`，浮层用 `popup_shadow`。有壳的控件不再套一层阴影。
- GPUI 的 `overflow_hidden()` 不裁圆角。铺满图片或贴边异色子层按 `inner_border_radius` 显式裁圆。
- 缩略图飞行动效从 `ui/shared/tile_rects.rs` 的 `TileRectRegistry` 取可见矩形。素材图先查 `rounded_asset_img`。尺寸变化后核对四角，不得露底、压扁或拉伸。

## Button 与 Pill

- `text_button(p, key, kind, hover)` 由 `ui/widgets/controls.rs` 实现，经 `ui/widgets.rs` 导出。每个可操作实例有稳定且唯一的键。
- `TextButtonKind::Primary` 用于主提交，同一决策区只突出一个动作。取消用 Secondary 或 Ghost。
- DangerSoft 用于危险入口，Danger 用于最终危险提交，AccentSoft 用于轻量强调。危险色不决定默认焦点。
- 需要自定义内容先查 `button_surface`。禁用同时撤掉点击、激活键与可点击反馈，原因仍可读。
- 单钮用 `pill_single_group` 包 `pill_single_icon_btn_shell`，外框 32×32，内钮 28×28。
- 多钮用 `pill_group` 包 `pill_icon_btn_shell` 或 `pill_label_btn_shell`，外高 32，图标钮 30×28。
- 侧栏等材质差异用两种壳对应的 `_with_bg` 版本。按钮内部不再描边。
- 切换用选中态，执行用按压态。悬停结束后仍能看出当前模式。键盘焦点与选中分别可见。
- 适应取 `is_fit`，原倍取 `is_actual`。小图适应时即便倍率为 100% 也只亮适应。

## Card、SettingsRow 与 Input

- Card 是表面角色。设置内由 `section` 组合 `group_surface` 和行间分隔，勿给每一行再包卡。
- 同一对象的属性共卡。独立可选对象分卡。说明、轻操作可直接落在外壳。
- `setting_row(s, title, desc, ctl)` 排标题、说明与控件。整行触发用 `setting_row_clickable`。
- 图文复杂时用对应的 `_custom` 入口。行与子控件共用同一动作时，一次点击只改变一次状态。
- 设置操作优先 `small_button`、`ghost_button`。下拉沿用 `select_trigger`、`select_popover`、`select_option_row`。
- 设置输入用 `input_shell` 与 `ControlWidth`。自绘输入壳内必须用 `Input::new(&input).appearance(false)`。
- 输入状态随编辑会话保存。校验失败保留原文与插入点，原因贴字段显示，优先 `inline_status`。
- 空值、组字、无可撤回内容也属于输入态。注册焦点与按键归属后才能接回车提交。
- Switch 用 `toggle_switch`，设置用 `ink_switch`。复选框用 `checkbox_visual`，点击区域由所在行承接。
- 开关切换后以真实设置为准。保存失败回到原值并显示原因，不提前宣告成功。

## Menu 与 Popover

- `menu_panel(id, width)` 统一面板。选项用 `menu_item`、`menu_item_checked`、`menu_choice_item`。
- 分组用 `menu_section`、`menu_sep`。文件夹长列表走 `menu_folder_list`。
- 右键菜单内容先查 `ui/menu/plan.rs`，绘制入口为 `ui/overlay/menu.rs` 的 `render_context_menu`。
- 按钮下拉取触发钮本帧实际矩形，交 `overlay_pos.rs` 的 `place`。禁止用距窗口右边或顶部的常数代替锚点。
- 真右键坐标才用 `place_point`。划词读实际行框，跨行避开选区，禁止用点击点拼 `0×20` 假框。
- 优先贴触发边，空间不足翻向，再回拉。把返回的 `max_height` 交面板限高，超出内部滚动。
- 可用宽度按当前分栏净宽算，测量、定位、绘制用同一宽度。长标签允许换行或省略并提供完整值。
- 缩放、滚动、折叠侧栏、开合检查器后重测。触发项消失就关闭，禁止沿用上次坐标。
- 外点只收当前浮层，不激活背后的列表项。子菜单关闭回父项。

## ModalShell 与 Dialog

- `ui/shared/modal_shell.rs` 提供遮罩和布局。全窗用 `backdrop` 与 `frame`，居中按需用 `centered` 或 `top_centered`。
- 局部承载用 `local_frame`。遮罩浓度读 `scrim_alpha`。同一层禁止再画全屏遮罩。
- 壳不管理焦点。调用方负责抓焦、圈住 Tab、锁背景滚动、关闭还焦及原生网页层避让。
- `ui/dialog.rs` 管文案、风险和校验，先查 `dialog_meta`、`dialog_validate_for_state`、`primary_style`。
- `ui/overlay/dialog.rs` 负责显示。点击、回车与根键盘必须复用同一提交条件，忙碌时拒绝重复执行。
- 新建与改名允许校验通过后回车。永久删除、清空默认聚焦取消，只有明确选择危险动作才能执行。
- 确认文本、计数和后台请求使用同一范围。整库含图库与剪藏时说清两者，混合内容用“项”。
- 目标集合变更须重新确认。无法确定范围就禁用提交。断开连接说明受影响的浏览器、资料库与保留内容。
- 弹层可中断重开。旧退场回调不得关闭新层或抢回焦点。动效参数读 `motion.rs`，推进看 `app/animation.rs`。
- 系统减动态或应用关闭动效时直接落位，停止循环扫光，仍完成还焦、解锁和资源释放。

## Toast、Notice、Tooltip 与 Badge

- 短结果用 `show_notice`，可撤回结果先查 `show_undo_notice`，需处理的失败用 `notify_failure`。
- `ui/notifications.rs` 管状态，`ui/notifications/render.rs` 的 `render_notice_layers` 管绘制。
- 撤回绑定具体操作。超时、切库、已消费后不得改撤另一项。失败保留明确重试动作。
- 通知与剪贴板提示按实际矩形避让，绘制、命中和原生网页排除区域同步。排队期间不计可见超时。
- 普通提示不抢焦点。配对授权按模态处理，写明目标资料库，默认拒绝。
- 图标提示用 `with_icon_tip`，传 `active_tip()`、稳定键、`TipPlacement`、文字和当前有效快捷键。
- `hover_tip_layer` 只展示，不挡鼠标，全窗同一时刻最多一个。严禁业务页自造气泡。
- Badge 按语义选取。动图角标用 `animated_corner_badge`，更新入口见 `ui/update_badge.rs`，草稿见 `ui/reader/annotations/drafts.rs`。
- 没有通用 Badge 构造器。跨页复用同类角标时先提取共享入口。角标不得盖住勾选和关闭热区。

## 看图与批量操作

- 主图库和外部库详情共用 `ui/detail_view.rs` 与 `image_zoom_controls`。倍率只读；适应和 1:1 按用户当前缩放模式互斥点亮（小图或窗口恰好 100% 时也区分选择，手动缩放两者不亮）。底部胶囊用不透底深色底，序号与百分比预留固定宽度；「切反色底」是完整半白半黑圆形，仅透明图显示。视频不显示图片缩放。
- 图片快看的实况键与右分隔线按素材能力一起出现。对照窗的实况键位于右下角。两者均复用 `ui/shared/pill.rs`，避开窗口控制区。
- 多选时底栏承载批量命令，检查器优先提供总大小、已选列表与整理字段。标签、选单和更多菜单由按钮实测矩形定位。

## 待收编

以下是迁移清单，禁止照抄。检查按文件、符号和违规模式记录存量，修掉即删，禁止整目录豁免。

| 存量位置 | 退出条件 |
| --- | --- |
| `ui/tooltip.rs`、`ui/reader/pane.rs`、`ui/reader/header_layout.rs` | 合并双套气泡，按真实按钮与排版尺寸避让，去固定偏移和猜字宽 |
| `ui/reader/annotations/toolbar.rs` | 真实选区行框替换假框，首行、末行、多行均不压字 |
| `ui/settings/extension_sessions.rs` | 断开确认条改走共享确认，取消还焦，成功后落到可用入口 |
| `ui/reader/bottom.rs` | 排版面板按净宽布局，四个字体名在窄栏仍可读 |

验收覆盖浅深色、1040×660 最小桌面窗、双栏展开、长文案、纯键盘和快速开关。

交互验收记录实际触发点、最终焦点和执行对象。静态检查不能证明原生层遮挡、输入法或动画表现。

## 合入前用四个场景核对

| 场景 | 必须看到的结果 |
| --- | --- |
| 展开检查器后打开标签，再改变栏宽 | 面板跟随按钮，末项可滚到，外点不改素材选区 |
| 图库回收站有 8 项，剪藏另有 3 项 | 若执行整库清空，确认须写两空间共 11 项。默认回车删除 0 项 |
| 通知叠加剪贴板提示与网页视频 | 三者热区与可见边界一致，排队提示首次可见后才开始计时 |
| 动效关闭后连续打开、取消、重开 | 新弹层保持可用，旧层不再截键或抢焦点 |
