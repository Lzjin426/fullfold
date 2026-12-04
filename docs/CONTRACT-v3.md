# 契约 v3：收件箱与全局捕获（第一批）

> 基线：master `c92a805`（Resurf 三栏）。
> 两条线：`feat/inbox-core`（核心库）与 `feat/sidebar-clean`（界面，接续侧栏清理）。
> 主控负责集成与验收；执行方只在本分支提交，不 push、不合并。

## 1. 术语与语义

| 概念 | 定义 |
|---|---|
| 收件箱 Inbox | `status = inbox`，新捕获进来的默认状态 |
| 已整理 Filed | `status = filed`，处理过、仍在日常使用 |
| 归档 Archived | `status = archived`，收起来，不在「全部」出现 |
| 全部 | 收件箱 + 已整理，不含归档、不含回收站 |
| 未分类 | 不属于任何文件夹（与 status 正交，保留现有语义） |
| 回收站 | `deleted_at` 非空；回收站与恢复**不改变** status |

## 2. 数据模型（核心库）

### 2.1 状态字段
- 新增 `pub enum ItemStatus { Inbox, Filed, Archived }`，`Default = Filed`。
- `Item` 增加 `pub status: ItemStatus`。
- `item.json` 增加 `"status": "inbox" | "filed" | "archived"`。
- 兼容：字段缺失或值无法识别 → 按 `Filed` 处理（旧库不涌进收件箱）；不需要批量改写旧文件。
- 导入（拖拽、粘贴、文件选择、文件夹导入、全局捕获）一律写 `inbox`。
- `trash` / `restore` / `purge` / `empty_trash` 不修改 status。

### 2.2 写入
- `Patch` 增加 `pub status: Option<ItemStatus>`。
- 单条与批量 `patch` / `patch_many` 都支持。
- 修改 status 时同步更新 `item.json` 和索引，`updated_at` 语义不变。

### 2.3 查询
- `Filter` 增加 `pub inbox: bool` 与 `pub archived: bool`（默认 false）。
- 过滤规则（互斥优先）：
  1. `trashed = true`：只看回收站。
  2. 否则 `archived = true`：只看归档（不含回收站）。
  3. 否则默认：收件箱 + 已整理，排除归档与回收站。
  4. `inbox = true`：在 3 的基础上再限定 `status = inbox`。
- `text`、`tags`、`folders`、`colors`、`exts`、`untagged`、`uncategorized` 与 status 正交组合。

### 2.4 计数
- `Counts` 增加 `pub inbox: usize`、`pub archived: usize`。
- `all` 改为「未归档且未回收」；`uncategorized`、`untagged`、`favorite` 同样排除归档与回收站。
- `tags()` 与 `folders()` 的计数排除归档与回收站。

### 2.5 索引
- `SCHEMA_VERSION` 1 → 2；打开旧库时检测版本不一致自动重建索引。
- `items` 表增加 `status` 列并建立查询所需索引；不在 SQL 里存枚举名以外的冗余。

### 2.6 测试（必须）
- 旧 `item.json` 无 status → 读出 `Filed`。
- 新导入 → `Inbox`；`patch(status)` → `Filed` / `Archived` 落盘正确。
- 回收站与恢复后 status 不变。
- 查询：默认排除归档；`inbox=true` 只出收件箱；`archived=true` 只出归档；`trashed=true` 行为不变。
- 计数：inbox / all / archived / trashed 与构造数据一致；标签、文件夹计数不含归档。
- 旧 12 个测试全部通过。

## 3. 界面（接续 feat/sidebar-clean）

### 3.0 视觉边界（硬约束）
- **现有前端风格一律不改**：布局、间距、圆角、字号、配色、图标、动效参数保持 c92a805 原样。
- 本批只允许「加法」：新增收件箱/归档两个入口、收件箱顶部处理条（变体 B）、批量动作、状态提示。
- 例外只有两条，且都是用户点名：删除「已收藏」「未打标签」两行；macOS 预览顶栏让开红绿灯。
- 液态玻璃作为叠加层加在左右面板上，不重做面板结构；macOS 用原生 vibrancy，Windows 用 Acrylic/叠层，内容区保持实底。

### 3.1 侧栏
- 系统组顺序：**收件箱（计数）**、全部、未分类、归档（计数）、回收站。
- 「已收藏」「未打标签」两行已删，不回来。
- 文件夹组、标签组不变；折叠态图标与展开态一一对应。

### 3.2 启动落点
- 打开库后：收件箱有条目 → 落在收件箱；否则落在全部。

### 3.3 收件箱视图
- 标题「收件箱 · N」；网格/列表沿用现有三种视图。
- 空态：「收件箱清空了」+ 一个「去全部看看」按钮。
- 选中后可用：打标签、移动文件夹、完成整理、归档、删除（沿用选择工具条）。

### 3.4 归档视图
- 标题「归档 · N」；选中后可「取消归档」。
- 归档项不出现在全部、未分类、标签与文件夹视图的计数里。

### 3.5 快捷键（焦点在网格、非输入态时）
- `E`：完成整理（inbox → filed）。
- `Shift+E`：归档（任意状态 → archived）。
- 归档视图里 `U`：取消归档（archived → filed）。
- 操作后 toast：「已整理 N 项」「已归档 N 项」「已取消归档 N 项」。
- 输入框聚焦时不触发。

### 3.6 检查器
- 不改字段布局；不新增状态编辑控件（状态只通过 3.5 与工具条改变）。

## 4. 全局捕获（app 层）

- 应用运行时注册系统热键 `Ctrl+Alt+V`。
- 触发后读取剪贴板：
  - 图片字节 → 导入当前库，`status = inbox`。
  - 文件路径（图片）→ 同上。
  - 文本、空剪贴板 → 不导入，提示「剪贴板里没有图片」。
- 不抢焦点、不前置主窗口；完成后 toast 或系统通知：「已收入收件箱 N 项」「重复 N 项」。
- 未打开图库 → 提示「先打开一个图库」。
- 热键注册失败（被占用）→ 不崩溃，设置菜单里显示「全局捕获快捷键被占用」。
- 实现建议：独立线程 + message-only window + `RegisterHotKey`，命中后把任务交给现有导入管线；剪贴板读取复用现有实现。
- 本批不做：区域截图、监控文件夹、可配置热键。

## 5. 集成与验收（主控）

1. 新导入 3 种方式各一次 → 收件箱计数 +N，全部计数同步。
2. 旧库（无 status）打开 → 收件箱 0，全部数量与升级前一致。
3. 收件箱多选 3 张 → E → 计数 -3，磁盘 3 份 `item.json` 为 `filed`。
4. 多选归档 → 从全部消失、归档 +N；U 取消归档后回到全部。
5. 归档不影响回收站：删除归档项、恢复后仍在归档。
6. 后台按 `Ctrl+Alt+V`（剪贴板为截图）→ 收件箱 +1，窗口不前置。
7. 剪贴板为纯文本 → 只提示，不入库。
8. 输入框聚焦时按 E / Shift+E 不会误触发。
9. 一万条库：收件箱/全部切换与计数耗时无可感退化。
10. `cargo build --release` 0 error，核心库测试全过。

## 6. 不在本批
- 智能列表、OCR、图内标注、AI、区域截图、监控文件夹、标签层级。
