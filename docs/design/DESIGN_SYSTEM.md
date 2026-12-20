# Fullfold 设计系统

> 状态：定稿｜与代码冲突时以代码为准

## 唯一代码真相源

所有颜色、圆角、字号、间距、阴影与共享控件原语均以代码为准，禁止在文档抄写易腐行号或在业务页自造私有样式：

- 颜色、原生毛玻璃与圆角常量：`crates/app/src/palette.rs`
- 间距阶梯、字号与菜单尺度：`crates/app/src/ui/metrics.rs`
- 按钮、阴影、胶囊、图标与图片原语：`crates/app/src/ui/widgets.rs`
- 统一菜单与弹层外壳：`crates/app/src/ui/menu.rs`、`crates/app/src/ui/dialog.rs`
- 三栏主布局常量：`crates/app/src/lib.rs`（`SIDEBAR_W`、`INSPECTOR_W`、`GRID_GAP`、`TOP_SAFE_H` 等）

## 视觉不变量

1. **单一主色克制**：全界面只保留苹果系统蓝（`Palette::accent`）做选中、激活与进度强调；激活底色走 `accent_soft`，不做大面积饱和填色。文件夹 8 色、高亮 5 色与来源标属数据色，不参与主题色语义。
2. **统一表面与边缘语言**：所有浮层、卡片与胶囊遵循「`1px` 细线（`border` / `card_border`）+ 单层阴影」；悬浮交互项未选中、未悬停时保持透明，避免半透明叠出补丁。阴影按层级取 `widgets.rs` 共享函数，禁止在业务页新增内联阴影。
3. **原生毛玻璃透明退化**：所有玻璃底色经 `palette.rs` 派生函数获取（macOS / Windows 11 22H2+ 启用原生毛玻璃，其余平台与全屏自动退回实色），界面代码不判断平台、不硬编码玻璃色值。
4. **圆角档位与 GPUI 裁切约束**：圆角只取 `palette.rs` 档位常量；嵌套内缩统一按 `内圆角 = max(4px, 外圆角 - 内边距)`（`concentric_radius(outer, pad)`，全圆角胶囊保持 `RADIUS_PILL`），紧贴边框的铺满子层与 `img()` 必须配 `inner_border_radius(outer, border)` + `rounded_*`，自定义输入壳加 `.appearance(false)`（由 `scripts/hygiene.py` 强制拦截）。胶囊容器内紧贴边缘的子按钮统一走 `ui/shared/pill.rs`（`pill_icon_btn_shell` / `pill_label_btn_shell`）：与容器同高、全圆角并保持上下左右视觉等距；分段槽与外框同样按同心规则派生滑块圆角，禁止业务页手写私有圆角常量。
5. **字体与尺度阶梯**：间距与字号严格取 `metrics.rs` 常量；新增交互控件（按钮、开关、滑块、菜单、弹窗遮罩）必须复用或扩展 `ui/{widgets,menu,dialog}.rs`，禁止复制全屏遮罩与重复控件（受 `hygiene.py` R5 门禁约束）。
6. **主界面即样板**：新增或重构页面时直接对齐四处主界面样板——工具栏看 `ui/toolbar.rs`、侧栏行看 `ui/sidebar.rs`、卡片看 `ui/content.rs`、阅读区看 `ui/reader_pane.rs`。

## 基础控件与默认轻拟物

层次由表面明度、细边和短阴影共同表达。按钮与滑块可浮起，分组内的辅助文字、行内错误和普通图标保持平面。浅色主操作用深墨底，暗色反转。蓝色用于焦点、勾选与进度。一个操作区只突出一个可执行主动作。

| 分组 | 共享入口 | 使用原则 |
| --- | --- | --- |
| 操作按钮 | `widgets/controls.rs` 的 `button_surface`、`text_button` | 主次和危险实底使用短阴影，幽灵按钮静置透明。按下减弱明度，禁用项不注册点击或悬停。设置行允许紧凑尺寸。 |
| 输入与编辑 | `settings/rows.rs` 的 `input_shell`、GPUI Input | 外壳统一边框和圆角，内部关闭默认外观。焦点用强调色，校验读取提交时的值，输入期间保留编辑快捷键。 |
| 选择与调节 | `ink_toggle`、`checkbox_visual`、GPUI Slider | 开关统一墨色轨道、亮暗反转滑块和关闭态轮廓。标签与控件由同一行响应点击，滑块值取实际状态。 |
| 导航与布局 | `space_switch_parts`、`neutral_seg`、`neutral_seg_option`、`shared/pill.rs` | 侧栏「剪藏 / 图像」使用内凹轨道，滑块上亮下暗，按下时减弱投影。顶部搜索与筛选、添加与信息栏各保留一组胶囊。长列表在自己的区域内滚动。 |
| 菜单与弹窗 | `menu.rs`、`shared/modal_shell.rs`、`quiet_modal/fields.rs` | 菜单按组分隔，弹窗正文独立滚动。导出目标静置叠放，悬停展开，移出延时收回。切换目标保持弹窗位置。 |
| 内容与标注 | `content/tiles.rs`、`widgets::pill`、`reader/annotations` | 图片走原有缩略图与缓存。标签弱于标题，标注色保留数据含义。 |
| 反馈与异常 | `notifications`、`inline_status`、`skeleton`、`empty_state` | 短结果用通知，局部错误放在对应区域。等待时间短时不闪骨架，有旧数据时保留内容。已清空的收件箱无需按钮。 |
| 基础视觉 | `palette.rs`、`metrics.rs`、`motion.rs` | 按钮、输入框、卡片分别取对应圆角。文字取标题、正文、说明阶梯。悬停、分段和弹窗各用对应动效时长，减少动态效果时直接落位。 |

Quiet 缺少连接组件时，在标题所在分组内展示一条平台指引。重新检测是主操作，设置为次操作，手动选择程序用轻量文字按钮。隐藏不可执行的导出确认，仍保留符合条件的手动文件导出和取消操作。

### 开发版原生展示

桌面端以 `FULLFOLD_DEV_EDITION=1` 编译，同时设置 `FULLFOLD_FAKE=1` 和 `FULLFOLD_CONTROLS=1` 才挂载展示页。正式构建不编译此模块。体验时用临时 HOME、APPDATA 和 LOCALAPPDATA，将 `FULLFOLD_QUIET_CLI` 和 `FULLFOLD_OBSIDIAN_CLI` 设为 `off`，以隔离连接器。方向键切换分组，T 切换主题，在选择页按空格切换开关，在菜单页按回车打开导出，Esc 退出输入或关闭弹窗。展示页的保存、删除仅展示反馈，导出弹窗沿用实际业务处理。

演示库只有元数据。用 `FULLFOLD_CONTROLS_THUMBS` 指向含 `0.jpg`、`1.jpg`、`2.jpg` 的样图目录，长边不超过 512 px。样图进入现有缩略图缓存，评分复用检查器星级控件与再次点击清零规则，仅保留本次演示状态。可选的 `FULLFOLD_CONTROLS_SMOKE=1` 会在展示窗口内有限次回放按键和鼠标事件，日常体验不设置此项。
