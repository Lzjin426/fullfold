# 版本更新记录模板

适用于所有面向用户的版本更新文案：

- 应用内「设置 → 关于 → 版本历史」与侧栏更新卡（`crates/app/src/whats_new.rs`）
- `README.md` / `README.zh-CN.md` 的「Recent updates / 最近更新」
- GitHub Release 正文的「本版更新」

三处同源同分类：同一版本、同一组分类、同一条目，不各写一套。发版步骤见 [CONTRIBUTING.md](../CONTRIBUTING.md#6-正式发版)。

## 分类（固定顺序，空分类不写）

| 顺序 | 中文 | 英文 | 写什么 | 判定 |
|---|---|---|---|---|
| 1 | 新增 | New | 以前没有的能力、入口、页面、格式或平台支持 | 用户以前做不了，现在能做了 |
| 2 | 改进 | Improved | 已有功能的体验、速度、外观、兼容性变好 | 以前能做，现在更顺手、更清楚或更快 |
| 3 | 修复 | Fixed | 已有功能出过的毛病被修好 | 以前是坏的，现在正常了 |
| 4 | 移除 | Removed | 真删掉的能力、入口或权限（仅确有删除时出现） | 以前能用，现在明确不提供了 |

- 一条只归一类，按用户最大感知归类，不重复写；既新增又修 bug 的按主要意图归类。
- 删功能或破坏性改变不许藏在「改进」里，写进「移除」并说清现在怎么办。
- 分类内按用户感知影响从大到小排，不按开发提交顺序。

## 条目写法

`- **短标题**。一句用户视角的说明。`

- 当前版本写 3–6 条极简亮点，每条 1 句话，中文每条（含短标题）不超过 40 字；短标题 2–12 字，说清是什么。
- 只写用户能感知的结果；不写内部文件名、函数名、提交号、工程黑话或实现细节。
- 所有小修合并进最后一条「其他 / Other」；版本历史保留既有记录与合理结构，避免无限膨胀。
- 中英文一一对应、简洁并排；GitHub Release 与软件内 What's New 共用同一组条目。

## 三处文案模板

### 1. README（最新一节按 3–6 条极简分类，旧版本压到 3 行内）

`scripts/version_assets.py` 强校验：最新一节必须按分类写，旧版本每节最多 3 行且严格降序。

中文 `README.zh-CN.md`：

```md
- **0.1.5**（2026-12-20）：一句话总览本版。
  - **新增**
    - **短标题**。一句说明。
  - **改进**
    - **短标题**。一句说明。
  - **修复**
    - **短标题**。一句说明。
```

英文 `README.md`：

```md
- **0.1.5** (Dec 20, 2026): one-line summary.
  - **New**
    - **Title.** One sentence.
  - **Improved**
    - **Title.** One sentence.
  - **Fixed**
    - **Title.** One sentence.
```

### 2. 应用内（`crates/app/src/whats_new.rs`）

- 每条 `Highlight` 带 `kind: Some(ChangeKind::New | Improved | Fixed | Removed)`；旧版本条目保留 `kind: None` 平铺展示，不追改历史。
- 「设置 → 关于 → 版本历史」按固定分类顺序分组，并显示分类标题；侧栏更新卡在有 `card` 摘要时按摘要平铺，没有时按同样分类分组显示短标题。
- 中文文案同时补进 `crates/app/src/i18n/dict_whats_new.rs`（含「新增」「改进」「修复」「移除」四个分类标题的英文）。
- 当前发版版本的所有条目必须有分类（单测校验）。

### 3. GitHub Release 正文

「本版更新」用与 README 最新一节相同的分类结构，中英文并排/对应；下载资产说明（含条件扩展下载）与 CLI 一行保留，底部安装说明用 `<details><summary>安装说明 / Installation</summary> ... </details>` 折叠。

```md
### 本版更新 / What's New

#### 新增 / New
- **短标题 / Short title**：一句说明。 / One sentence.

#### 改进 / Improved
- **短标题 / Short title**：一句说明。 / One sentence.

#### 修复 / Fixed
- **其他 / Other**：合并小修。 / Combined minor fixes.
```

## 发版前自检

- 三处同一版本、同一分类、同一内容；README 最新一节有分类（小写/全角标点保持一致），旧版本 ≤ 3 行。
- 当前版本 3–6 条、中文每条 ≤ 40 字、中英文对应；小修合并到最后一条「其他 / Other」。
- `python3 scripts/version_assets.py --check` 与 `cargo test -p fullfold-app whats_new` 通过。
