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
4. **圆角档位与 GPUI 裁切约束**：圆角只取 `palette.rs` 档位常量；嵌套内缩用 `concentric_radius(outer, pad)`，紧贴边框的铺满子层与 `img()` 必须配 `inner_border_radius(outer, border)` + `rounded_*`，自定义输入壳加 `.appearance(false)`（由 `scripts/hygiene.py` 强制拦截）。
5. **字体与尺度阶梯**：间距与字号严格取 `metrics.rs` 常量；新增交互控件（按钮、开关、滑块、菜单、弹窗遮罩）必须复用或扩展 `ui/{widgets,menu,dialog}.rs`，禁止复制全屏遮罩与重复控件（受 `hygiene.py` R5 门禁约束）。
6. **主界面即样板**：新增或重构页面时直接对齐四处主界面样板——工具栏看 `ui/toolbar.rs`、侧栏行看 `ui/sidebar.rs`、卡片看 `ui/content.rs`、阅读区看 `ui/reader_pane.rs`。
