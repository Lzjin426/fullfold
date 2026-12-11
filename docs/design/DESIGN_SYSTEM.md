# Fullfold 设计系统

状态：**2026-12-11 初稿**。本标准以**已经上线的主界面**为唯一参照：三栏图库、三栏剪藏阅读、悬浮工具栏、侧栏、检查器。文档里每个颜色、圆角、阴影都能在代码里找到出处；和代码对不上时以代码为准。

- 颜色 / 圆角 / 玻璃：`crates/app/src/palette.rs`
- 间距 / 菜单尺度：`crates/app/src/ui/metrics.rs`
- 阴影 / 胶囊原语：`crates/app/src/ui/widgets.rs`
- 主界面布局常量：`crates/app/src/main.rs`（`SIDEBAR_W`、`GRID_PAD_X`、`GRID_GAP`、`CLIP_PAD_X`、`TOP_SAFE_H` 等）
- 主界面四个样板文件：`crates/app/src/ui/sidebar.rs`、`toolbar.rs`、`content.rs`、`reader_pane.rs`

---

## 一、一句话

**主界面就是标准：纯白（深炭）全出血画布 + 轻雾面侧栏 + 一个苹果系统蓝做点缀；所有浮起来的东西只有一种边缘语言——1px 细线加一层投影。**

三条原则：

1. **一个界面只保留一个饱和主色。** 系统蓝（浅色 `#2F7CF6`、深色 `#409CFF`）只用于选中描边、勾选徽章、进度线、当前目录/当前标签、激活按钮前景。激活底色用 `accent_soft`（13% / 18% 透明度），不做大面积饱和填充；主界面里唯一的大面积蓝是 2px 选中描边和 2.5px 进度线。
2. **弹层、卡片、胶囊只用一种边缘处理。** 一律「1px 实线边（`border` 或 `card_border`）+ 一层阴影」；不叠双描边、不描边再加内阴影、不在胶囊里再套方角面板。悬浮交互元素自身不铺不透明底色，未选中、未悬停时一律透明，避免半透明叠出「方块补丁」（`palette.rs` 顶部注释就是这个约束）。
3. **圆角只从档位取。** 20 / 12 / 8 / 6 / 999，加上内容卡片的事实档 10。嵌套用 `concentric_radius(outer, pad)`（按 4px 网格递进），贴 1px 边的子层用 `inner_border_radius(outer, border)`，不混用。

---

## 二、Token

### 2.1 颜色（`palette.rs` 的 `Palette::light()` / `Palette::dark()`）

所有界面颜色只从 `Palette` 取；`accent`、`danger` 之外的彩色（文件夹 8 色、高亮 5 色、来源品牌色）是数据色，不走主题。

| token | 浅色 | 深色 | 主界面用在哪（出处） |
|---|---|---|---|
| `canvas` | `#FFFFFF` | `#141416` | 图库画布、阅读区底、阅读顶栏/底栏、对话框内容区（`content.rs:152`、`reader_pane.rs:1375/1468/3325`） |
| `sidebar` | `#F4F4F6` | `#1C1C1E` | 侧栏底、检查器底、剪藏中栏底、划词批注栏底（`sidebar.rs:113`、`inspector.rs:94`、`content.rs:142`、`reader_pane.rs:3049`） |
| `raised` | `#FFFFFF` | `#252528` | 悬浮胶囊/弹层/对话框实底、图库卡片底、更新卡、搜索结果框（`content.rs:471`、`menu.rs:300`、`sidebar.rs:1156`） |
| `subtle` | 黑 4.2% | 白 6% | 小药丸底、标签底、回收站横幅底、图片占位、设置卡片底（`widgets.rs:35`、`reader_pane.rs:3269`、`content.rs:709`） |
| `hover` | 黑 5.6% | 白 8.5% | 行/按钮悬停底（`sidebar.rs:61`、`toolbar.rs:39`） |
| `active` | 黑 8.2% | 白 13% | 激活柔灰底：底部浮岛当前视图、设置页当前导航（`content.rs:306`、`settings_modal.rs:312`） |
| `text` | `#1D1D1F` | `#F5F5F7` | 主文字、选中行文字、卡片标题（`sidebar.rs:371`、`content.rs:1631`） |
| `text_secondary` | `#4E4E55` | `#A6A6AD` | 次级文字、未选中图标（`toolbar.rs:48`、`reader_pane.rs:1300`） |
| `text_tertiary` | `#82828A` | `#74747C` | 计数、分组标题、元信息、占位（`sidebar.rs:406`、`content.rs:1646`、`reader_pane.rs:3102`） |
| `accent` | `#2F7CF6` | `#409CFF` | 选中描边/勾选徽章/进度线/当前目录/激活按钮前景（`content.rs:1485`、`toolbar.rs:46`、`reader_pane.rs:2601`） |
| `accent_soft` | 蓝 13% | 蓝 18% | 激活按钮底、拖放高亮、目录当前行底（`sidebar.rs:83`、`content.rs:1564`、`reader_pane.rs:1294`） |
| `danger` | `#E5484D` | `#FF5A5F` | 删除、彻底删除、错误文案、拖到回收站高亮（`sidebar.rs:862`、`content.rs:645`） |
| `divider` | 黑 7.5% | 白 8.5% | 三栏 1px 分隔线、顶栏底边、底栏顶边（`sidebar.rs:118`、`reader_pane.rs:1467`） |
| `border` | 黑 9.5% | 白 13% | 悬浮胶囊/弹层/对话框描边（`widgets.rs:173`、`menu.rs:302`、`overlay.rs:1770`） |
| `card_border` | 黑 5.5% | 白 7.5% | 卡片防融边描边，保护纯白背景图片（`content.rs:1110`、`sidebar.rs:1158`） |
| `badge` | `hsla(0,0%,6%,0.64)` | `hsla(0,0%,5%,0.72)` | 缩略图悬浮尺寸徽章底（`content.rs:1452`） |

派生色（全部由 `palette.rs` 函数计算，不允许在界面里写死）：

| 函数/token | 浅色 | 深色 | 用在哪 |
|---|---|---|---|
| `glass_pill` | 白 80% | `#28282C` 78% | 工具栏胶囊、侧栏头部胶囊（`widgets.rs:171`） |
| `sidebar_active` | 黑 8.5% | 白 14%（玻璃态） | 侧栏选中行底（`sidebar.rs:59`） |
| `sidebar_pill` | 白 42%（玻璃态） | 白 14%（玻璃态） | 侧栏顶部 +/- 胶囊（`sidebar.rs:175`） |
| `seg_trough` | 黑 9.5% | 黑 34% | 空间切换凹槽（`sidebar.rs:247`） |
| `seg_thumb` | 白 92% | 白 22% | 空间切换滑块（`sidebar.rs:261`） |
| `seg_thumb_border` | 黑 8% | 白 18% | 滑块描边（`sidebar.rs:267`） |
| `sidebar_section_text` | `#5F5F67` | `text_tertiary` | 侧栏分组标题/计数（`sidebar.rs:44`） |
| `sidebar_muted_text` | `#43434A` | `text_secondary` | 侧栏未选中标签/图标（`sidebar.rs:279`） |
| `glass_window` | `#F3F3F5` | `#161618` | 不透明窗底（玻璃关闭/全屏） |
| 文件夹 8 色 | `0xF59E0B` `0x3B82F6` `0x8B5CF6` `0x10B981` `0xF43F5E` `0x06B6D4` `0xEA580C` `0x64748B` | 同左 | 文件夹图标本身（`palette.rs:68-77`） |

玻璃规则：macOS 与 Windows 11 22H2+（build ≥ 22621）叠加原生毛玻璃；旧 Windows / Linux / 全屏 / 用户关闭开关时自动退回纯实色。界面代码永远调用 `glass_panel()` / `glass_pill()` 等函数，不判断平台、不写玻璃色值。

### 2.2 圆角档位（`palette.rs:86-98`）

| 档位 | 值 | 常量 | 主界面用在哪 |
|---|---|---|---|
| 对话框 | 20 | `RADIUS_DIALOG` | 新建/重命名/删除确认弹窗（`overlay.rs:1766`）、设置弹窗（`settings_modal.rs:469`）、快捷键速查（`shortcuts.rs:547`）、大图预览卡（`overlay.rs:392`） |
| 内容卡 | 12 | `RADIUS_CARD` | 侧栏更新卡（`sidebar.rs:1155`）、菜单面板（`metrics.rs:39`、`menu.rs:299`）、划词两层胶囊（`reader_pane.rs:2745/2794`）、标注卡（`reader_pane.rs:3119`）、图片备注（`reader_pane.rs:3017`）、阅读器排版弹层（`reader_pane.rs:3502`） |
| 控件 | 8 | `RADIUS_CONTROL` | 侧栏行（`sidebar.rs:72`）、工具栏标题药丸（`toolbar.rs:213`）、阅读器顶栏按钮（`reader_pane.rs:1307`）、对话框按钮/输入壳（`overlay.rs:1590/1697/1720`）、设置导航行（`settings_modal.rs:323`） |
| 小片 | 6 | `RADIUS_CHIP` | TOC 行（`reader_pane.rs:2596`）、侧栏分组 + 按钮（`sidebar.rs:464`）、阅读器版宽选项（`reader_pane.rs:3624`）、阅读器角标（`reader_pane.rs:1323`）、列表缩略图（`content.rs:1613`） |
| Toast | 14 | `RADIUS_TOAST` | 顶部居中 Toast（`notifications.rs:363`） |
| 通知卡 | 16 | `RADIUS_NOTIFICATION` | 右上角持久通知（`notifications.rs:460`） |
| 胶囊 | 999 | `RADIUS_PILL` | 筛选/标签胶囊（`content.rs:72`、`reader_pane.rs:3268`）、顶部胶囊外壳（`widgets.rs:170`）、空间切换胶囊整体 |
| **事实档** | **10** | 尚未进常量 | 图库卡片（`content.rs:1107`）与选中外框 12（`content.rs:1480`）、剪藏流卡片（`content.rs:1107`）、阅读器「纯净/快照」分段外壳（`reader_pane.rs:1918`）、阅读 TOC 面板（`reader_pane.rs:2634`）、侧栏空间切换外壳（`sidebar.rs:246`）、内容弹层 TOC 触发器（`reader_pane.rs:2510`） |

两条递进函数（不要自己减）：

- `concentric_radius(outer, pad)`：带内边距的嵌套容器用，结果落在 4px 网格。例：空间切换外壳 10 + 内边距 2 → 滑块 8（`sidebar.rs:259`）；设置主题分段 10 + 2 → 8（`settings_modal.rs:916`）。
- `inner_border_radius(outer, border)`：紧贴 1px 边框的子层用，精确相减、不取整。例：图库卡片 10 − 1 → 9（`content.rs:1324`），对话框壳 20 − 1 → 19（`overlay.rs:251`）。

### 2.3 阴影（`widgets.rs`）

主界面只认这五种阴影 + 两处内联特例。阴影画在元素底下，所以带阴影的表面必须有不透明底色（`raised` / `sidebar` / `canvas`）。

| 阴影 | 浅色构成 | 深色构成 | 用在哪 |
|---|---|---|---|
| `pill_shadow` | 0 1 2 黑 4% + 0 4 14 黑 8% | 0 1 2 黑 28% + 0 4 14 黑 36% | 工具栏/侧栏头胶囊（`widgets.rs:175`）、底部浮岛（`content.rs:296`）、阅读分段选中（`reader_pane.rs:1945`）、悬浮说明气泡（`reader_pane.rs:1882`）、TOC 触发器（`reader_pane.rs:2514`） |
| `card_shadow` | 0 1 1.5 黑 3% + 0 1 2 黑 1.8% | 0 1 2 黑 30% | 图库卡片（`content.rs:1111`）、侧栏更新卡（`sidebar.rs:1159`） |
| `popup_shadow` | 0 2 6 黑 6% + 0 12 36 黑 14% | 0 2 6 黑 35% + 0 12 36 黑 45% | 菜单/筛选弹层（`menu.rs:303`）、对话框（`overlay.rs:1771`）、设置/快捷键/导出浮层（`settings_modal.rs:474`）、大图预览（`overlay.rs:397`）、Toast/通知（`notifications.rs:367`）、画廊搜索框（`content.rs:499`） |
| `seg_thumb_shadow` | 0 1 3 黑 12% + 0 0.5 1 黑 8% | 0 1 4 黑 38% | 空间切换滑块（`sidebar.rs:268`） |
| `seg_trough_shadow` | 内阴影 0 1 2 黑 6% | 内阴影 0 1 2 黑 35% | 空间切换凹槽（`sidebar.rs:250`） |
| 内联：卡片悬停 | 0 6 20 黑 11% × hover | 0 6 20 黑 32% × hover | 图库卡片悬停抬起（`content.rs:1465/1489`） |
| 内联：选中徽章 | 0 2 6 黑 16% | 同左 | 卡片左上角勾选徽章（`content.rs:1433`） |

层级约定：贴地卡片用 `card_shadow`；悬浮胶囊/滑块用 `pill_shadow`；点开才出现、点外面就关的菜单与对话框用 `popup_shadow`；内联阴影只在「悬停抬起」和「浮在图片上的勾选徽章」两处使用，新增界面不要自造第三处。

### 2.4 字号层级（实际使用统计，2026-12-11 用脚本统计 `crates/app/src/ui/*.rs`）

| 字号 | 角色 | 主界面出处 |
|---|---|---|
| 26（动态上限） | 阅读正文大标题 | 字号 + 7，封顶 26（`reader_pane.rs:2262`） |
| 15 | 一级标题 | 设置页标题（`settings_modal.rs:396`）、空状态大标题（`empty_state.rs:554`） |
| 13.5 | 三栏标题 | 侧栏库名（`sidebar.rs:222`）、工具栏视图标题（`toolbar.rs:223`）、检查器标题（`inspector.rs:134`）、详情标题（`detail_view.rs:268`） |
| 13 | 正文主行 | 侧栏行（`sidebar.rs:398/586`）、列表行标题（`content.rs:1629`）、图片卡标题（`content.rs:1384`）、Toast 文案（`notifications.rs:391`） |
| 12.5 | 次级标题/元信息 | 菜单项（`metrics.rs:33`）、阅读来源行（`reader_pane.rs:2274`）、对话框按钮（`overlay.rs:1705`）、设置卡片标题（`settings_modal.rs:956`）、更新卡标题（`sidebar.rs:1172`） |
| 12 | 说明/计数 | 侧栏计数（`sidebar.rs:405`）、列表元列（`content.rs:1638`）、筛选条（`content.rs:764`）、分段文字（`sidebar.rs:284`） |
| 11.5 | 小号说明/胶囊 | 筛选胶囊（`content.rs:83`）、设置说明（`settings_modal.rs:963`）、检查器动作（`inspector.rs:80`）、阅读器气泡（`reader_pane.rs:1883`） |
| 11 | 分组标题/弱说明 | 侧栏与菜单分组标题（`sidebar.rs:42`、`menu.rs:162`）、错误提示（`overlay.rs:1686`）、快捷键键帽（`shortcuts.rs:318`） |
| 10.5 / 10 | 缩略图元信息/徽章 | 剪藏卡来源行（`content.rs:1218`）、尺寸徽章（`content.rs:1458`）、高亮计数（`content.rs:1237`） |
| 8.5 | 按钮角标 | 阅读器批注数（`reader_pane.rs:1328`） |

事实档位：11 / 11.5 / 12 三档并存且边界模糊（正文说明经常在 11 与 11.5 之间摇摆，卡片标题在 12.5 与 13 之间摇摆）。收编方向：**13 主行 / 12 说明 / 11 弱说明**三档，11.5 与 12.5 只保留给菜单和对话框。

### 2.5 间距阶梯（`metrics.rs:10-16`）

只用 2 / 4 / 6 / 8 / 12 / 16 / 20；例外：1（列表行距）、3（分隔块上下留白）、5（药丸内 gap）、7（文件夹选择行圆角相关的小间距）、9（菜单行左右内边距、筛选胶囊左右）、10（标准内边距）、14（设置卡片内边距）、28（阅读正文左右内边距）。

主界面专属布局常量（`main.rs:62-82`）：

| 常量 | 值 | 含义 |
|---|---|---|
| `SIDEBAR_W` | 224 | 侧栏默认宽（可拖 180–360） |
| `INSPECTOR_W` | 308 | 检查器宽 |
| `TOP_SAFE_H` | 56 | 图库顶部工具栏让位高度 |
| `GRID_PAD_X` | 16 | 图库左右内边距 |
| `GRID_GAP` | 12 | 图库卡片间距 |
| `CLIP_PAD_X` | 8 | 剪藏中栏左右内边距 |
| `CLIP_CARD_GAP` | 10 | 剪藏卡片间距 |
| `WINDOW_CONTROLS_W` | 124 | Windows 窗口控制区避让宽度 |
| `MAC_TRAFFIC_LIGHT_SAFE_W` | 84 | macOS 红绿灯安全区 |

常用组合：侧栏内边距 10、行距 1、分组标题上 16 下 4；卡片内边距 10；菜单面板内边距 6、行距 2；对话框左右 16–18、头 16/12、脚 11；阅读正文左右 28、上 22。

### 2.6 控件高度

| 高度 | 用在哪 |
|---|---|
| 52 | 三栏顶栏（`sidebar.rs:194`、`toolbar.rs:109`、`reader_pane.rs:1461`、`inspector.rs:120`、`detail_view.rs:399`） |
| 44 | 侧栏底部栏（`sidebar.rs:946`） |
| 38 | 阅读器底部归类栏（`reader_pane.rs:3317`） |
| 36 | 图库搜索框（`content.rs:491`）、对话框输入壳（`overlay.rs:1587`） |
| 34 | 底部视图浮岛（`content.rs:287`）、撤销 Toast（`content.rs:1756`）、剪藏搜索条（`content.rs:467`）、回收站横幅（`content.rs:705`） |
| 32 | 工具栏胶囊外壳（`widgets.rs:167`）、设置导航行（`settings_modal.rs:321`）、空状态按钮（`empty_state.rs:423`） |
| 31 | 侧栏导航行（`sidebar.rs:68`） |
| 30 | 菜单行（`metrics.rs:27`）、工具栏标题药丸（`toolbar.rs:208`）、对话框按钮（`overlay.rs:1695`）、侧栏库切换（`sidebar.rs:955`） |
| 28 | 阅读器工具 30×28（`reader_pane.rs:1304`）、阅读器更多圆点 30×28（`reader_pane.rs:1351`）、侧栏头部胶囊高 28（`sidebar.rs:170`）、检查器动作按钮 28（`inspector.rs:71`）、侧栏「展开其余标签」行 28（`sidebar.rs:831`） |
| 26 | 工具栏内按钮 28×26（`toolbar.rs:54`）、设置页字号 −/+ 28×26（`settings_modal.rs:1629`） |
| 24 | 侧栏胶囊按钮 26×24（`sidebar.rs:93-101`）、筛选胶囊 24（`content.rs:70`）、阅读器 chip 24（`reader_pane.rs:1926`）、通知图标 24（`notifications.rs:378`） |
| 22 | 标签药丸（`reader_pane.rs:3265`）、Toast 撤销（`content.rs:1775`）、更新卡关闭（`sidebar.rs:1185`）、搜索清除（`content.rs:438`） |
| 20 | 开关 36×20（`settings_modal.rs:109`）、TOC 关闭（`reader_pane.rs:2556`） |
| 18 | 尺寸徽章（`content.rs:1449`）、键帽（`overlay.rs:1658`） |

### 2.7 图标尺寸

| 尺寸 | 用在哪 |
|---|---|
| 15 | 侧栏导航图标（`sidebar.rs:394`）、工具栏内按钮（`toolbar.rs:62`）、阅读器工具（`reader_pane.rs:1313`）、侧栏底栏主题/设置（`sidebar.rs:998/1024`） |
| 14 | 菜单行（`metrics.rs:31`）、侧栏胶囊按钮（`sidebar.rs:101`）、Toast 类型图标（`notifications.rs:385`） |
| 13 | 侧栏分组 +（`sidebar.rs:472`）、标签 #（`sidebar.rs:766`）、检查器动作（`inspector.rs:79`）、对话框关闭（`overlay.rs:1533`）、空状态按钮图标（`empty_state.rs:446`） |
| 12 / 11 | 侧栏计数（12）、文件夹折叠 chevron（11）、筛选 chip 的 ×（11） |
| 10.5 / 9.5 / 10 | 剪藏卡来源图标 10.5（`content.rs:1215`）、高亮计数图标 9.5（`content.rs:1234`）、键帽图标 10（`overlay.rs:1682`） |

---

## 三、和主界面不一致的地方（收编清单）

遍历设置弹窗、快捷键浮层、导出弹窗、信息面板、工具栏、大图预览、通知与空状态后，以下是具体偏离。**优先级按「同一屏内最容易看出来的差异」排序。**

### 3.1 卡片底与描边出现第二套方言

- 主界面标准：卡片/更新卡 = `raised` 底 + `card_border` 边 + `card_shadow`（`sidebar.rs:1155-1159`、`content.rs:1107-1111`）。
- 偏离：设置弹窗、导出弹窗、检查器里的分组卡 = `subtle` 底 + `divider` 边，没有阴影（`settings_modal.rs:940-946`、`quiet_modal.rs:1382-1383`、`inspector.rs:694/735`）。两套卡片在同一窗口的不同层级里同时出现，深浅模式都明显。
- 收编：设置/导出页的分组卡改 `raised + card_border`；`subtle` 只留给药丸、标签、图片占位。

### 3.2 按钮有多套高度与圆角（7 种高度、5 种圆角）

| 位置 | 现状 | 出处 |
|---|---|---|
| 工具栏图标按钮 | 28×26，圆角 13（胶囊） | `toolbar.rs:54-56` |
| 侧栏图标按钮 | 26×24，圆角 12 | `sidebar.rs:93-95` |
| 阅读器工具按钮 | 30×28，圆角 8 | `reader_pane.rs:1304-1307` |
| 对话框按钮 | 高 30，圆角 8，字号 12.5 | `overlay.rs:1695-1728` |
| 空状态按钮 | 高 32（卡片内 28），圆角 **16**，字号 12.5 | `empty_state.rs:423-435` |
| 入门页按钮 | 高 42 / 40，圆角 **10** | `onboarding.rs:179-188` |
| 导出弹窗按钮 | 高 30，圆角 8 | `quiet_modal.rs:1667-1670` |

空状态的圆角 16 是主界面之外最大的视觉跳变；入门页 42/10 是第二处。空状态主按钮还是 `accent` 实底白字，而对话框主按钮是**墨黑实底**（`dialog.rs:290-310` 的 `primary_style`）——同一套强调色在两处语义相反。

### 3.3 圆角 99 与 999 两套胶囊

- 主界面标准：所有胶囊用 `RADIUS_PILL = 999`（`content.rs:72`、`reader_pane.rs:3268`、`widgets.rs:34`）。
- 偏离：设置弹窗的「即将支持」「更新数量」「推荐」等状态胶囊写 `rounded(px(99.))`（`settings_modal.rs:200`、`569`、`1309`、`1414`、`1927`、`1958`）；快捷键浮层的「当前空间」标签写 `rounded(px(999.))`（`shortcuts.rs:386`）。99 与 999 在低高度上肉眼几乎一样，但语义上是第三、第四种写法。
- 收编：状态胶囊一律 `RADIUS_PILL`。

### 3.4 开关没有 token，且有两套实现

- `settings_modal.rs:106-125`：36×20，轨道圆角 10、滑块 16×16 圆角 8，开 `accent` / 关 `border`。
- `quiet_modal.rs:222-235`：36×20，轨道 `RADIUS_PILL`、滑块 `RADIUS_CONTROL`，开 `accent` / 关 `border`。
- 两套尺寸相同、圆角不同；palette 没有开关常量。主界面目前没有开关（只有分段），开关是设置页独有的控件。
- 收编：抽 `switch` 到共享组件，轨道 36×20（`RADIUS_PILL`），滑块 16×16（`RADIUS_CONTROL`），两处共用。

### 3.5 弹层遮罩有三套浓度

- 对话框：`hsla(0,0,0, 0.24 / 0.48)`（浅/深，`overlay.rs:1875-1880`）。
- 设置 / 快捷键 / 导出：`hsla(0,0,0.04, 0.48)`（深浅同值，`settings_modal.rs:457`、`shortcuts.rs:591`、`quiet_modal.rs:1889`）。
- 大图预览：`hsla(0,0,0.02, …)` + 定格背景（`overlay.rs:418-419`）。
- 收编：普通模态统一 0.24（浅）/ 0.48（深）；有背景定格的大图预览单独一档。

### 3.6 阴影层级没有拉开

- 菜单、对话框、设置、Toast、通知、大图预览全部用同一个 `popup_shadow`（`menu.rs:303`、`overlay.rs:1771`、`settings_modal.rs:474`、`notifications.rs:367/464`、`overlay.rs:397`）。
- 后果：设置弹窗（最重的表面）和 Toast（最轻的提示）投影一样深，层级感消失。
- 收编：至少拆出 `menu_shadow` / `dialog_shadow` / `toast_shadow` 三档，菜单比对话框浅一档，Toast 再浅一档。

### 3.7 信息面板与主界面的行/缩略图尺度不一致

- 检查器动作按钮：28 高、圆角 8、字号 11.5（`inspector.rs:71-80`）。
- 检查器区块卡：`subtle` 底、`divider` 边（`inspector.rs:694/735/796`）。
- 内部缩略图：34×34 圆角 6 在列表行里（`content.rs:1610-1613`）；检查器缩略图半径 **7**（`inspector.rs:463`）、多选头部卡半径 9（`inspector.rs:897`），三处各写各的。
- 收编：检查器动作按钮对齐阅读器工具（30×28、RADIUS_CONTROL、字号 12）；缩略图统一 6；区块卡对齐 `raised + card_border`。

### 3.8 大图预览一屏四种圆角

- 外壳 20（`overlay.rs:392`）、图片 8（`overlay.rs:325`）、左右导航圆钮 19（`overlay.rs:518`）、工具栏图标钮 7（`overlay.rs:491`）、缩放百分比 6（`overlay.rs:167`）。
- 收编：外壳保留 20；图片 8；导航钮与工具栏按钮统一 8；百分比文字不要再套圆角底。

### 3.9 主界面自身还有两处要收编

- **内容卡片 10 不在档位表**：图库/剪藏卡片、阅读分段外壳、TOC 面板、侧栏空间切换外壳都用 10。建议正式加 `RADIUS_PANEL = 10` 进 `palette.rs`，而不是继续写散数。
- **内联阴影**：卡片悬停 0 6 20 与勾选徽章 0 2 6 是主界面唯一的两处内联阴影。建议进 `widgets.rs` 变成 `card_hover_shadow()` / `check_badge_shadow()`，避免被外围界面复制成更多变体。
- **字号 11 / 11.5 / 12 三档混用**：见 2.4。收编时先做「同一类文字只取一档」的机械替换，不调视觉。

### 3.10 Toast 与通知卡的圆角/描边

- Toast 14（`RADIUS_TOAST`）、通知 16（`RADIUS_NOTIFICATION`），主界面卡片 12、菜单 12。
- 通知卡描边还会混入语义色：`mix(p.border, tint, 0.18)`（`notifications.rs:463`），主界面的卡片边只有 `card_border` / `border` 两种。
- 收编方向：提示类表面可以保留 14/16 做「轻/重」区分，但描边统一用 `border`，语义色只出现在图标与浅底块上。

### 3.11 内边距与间距各行其是

- 主界面：卡片内边距 10（`sidebar.rs:1150`、`content.rs:1168`）、菜单面板 6（`metrics.rs:23`）、对话框头 16–18 / 脚 11（`overlay.rs:1547-1550/1748-1749`）、阅读正文 28（`reader_pane.rs:2255`）。
- 偏离：设置页正文左右 24、上下 14（`settings_modal.rs:383-437`），设置卡片内边距 14（`settings_modal.rs:945/1598`），快捷键浮层页头 20/16/12（`shortcuts.rs:485-487`）、搜索框左右 9（`shortcuts.rs:459`），导出弹窗卡片 10 与 14 混用（`quiet_modal.rs:1531/1382`）。
- 收编：固定四档——卡片 10、面板 6、对话框 16/18、页面级 24；说明性间距继续用 `SPACE_*` 阶梯，不再出现 13/14/18 等散数。

---

## 四、怎么用、怎么扩

- 新界面先用主界面的四个样板文件「对齐同位置」：工具栏对 `toolbar.rs`，行对 `sidebar.rs`，卡片对 `content.rs`，阅读区对 `reader_pane.rs`。
- 颜色只取 `Palette`；圆角只取 `palette` 常量 + `concentric_radius` / `inner_border_radius`；阴影只取 `widgets.rs` 的五个函数；间距只取 `metrics::SPACE_*` 与主界面布局常量。
- 新增组件：先在 `docs/design/COMPONENTS.md` 的盘点表里登记「现有写法、次数、迁移优先级」，再抽公共组件；抽出来后同步 `components-gallery.html`。
- 修改主界面视觉：先改本文档的 token 表，再改代码；不要让代码先长出第 N 种写法。
