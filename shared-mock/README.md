# shared-mock 轻样本库

仓库内置的中英文轻量示例图库：**100% 合成脱敏**，用于无焦点 UI 巡检、老库升级回环、官网轻量试玩与本地手工验证。所有标题、正文、标注、文件夹、标签与图片均为程序生成的占位数据，不含任何真实用户内容、截图、个人路径或外部下载素材。

## 目录结构

`shared-mock/` 本身就是合法的 Fullfold 图库根目录（可直接被 `Fullfold::open` / `open_read_only` 打开并重建索引；`tools/harness/run.py` 默认优先复制它到临时隔离目录）：

```text
shared-mock/
  README.md
  .fullfold/
    library.json                  # 手写元数据：schema_version=1、revision=0、文件夹/标签
  2026/2026-12/
    cap_...0201/                  # 中文图库图片（PNG 渐变、标签、评分 4、图片标注）
    cap_...0202/                  # 英文图库图片（JPEG 渐变、标签、评分 5、图片标注）
    cap_...0203/                  # 中文文章（content.md + snapshot.html + files/inline 配图 + 高亮批注）
    cap_...0204/                  # 英文文章（content.md + snapshot.html + files/cover.jpg 封面）
    cap_...0205/                  # 英文视频元数据条目（schema_version=2、封面与时间线笔记，无 mp4）
```

- 以上 5 条覆盖 gallery / clips 两个空间、父子无嵌套的 4 个文件夹、中英文标题/正文/标签，以及图片标注、文章高亮、视频时间线笔记与离线快照。
- `.fullfold/library.json` 是唯一随仓库跟踪的元数据文件（`.gitignore` 与 `scripts/hygiene.py` 仅对该精确路径放行）；`.fullfold/index.db*`、`cache/`、`staging/`、`*.lock` 等派生或运行期文件仍全部忽略且禁止入库，删除后可自动重建。
- 全部纯色/渐变 PNG/JPEG 占位图合计体积远小于 300 KB 上限；所有路径相对图库或条目目录，不引用外部网址文件。

## 校验、重建与物化

```sh
python3 scripts/shared_mock.py --check                 # 校验结构/字段/哈希/尺寸/中英文覆盖/体积（仅标准库）
python3 scripts/shared_mock.py --materialize <空目录>   # 复制隔离副本给测试、巡检或试玩（拒绝覆盖非空目录）
python3 scripts/shared_mock.py --regenerate            # 按内置定义重新生成（需要 Pillow）
```

- 修改样本内容时优先改 `scripts/shared_mock.py` 里的定义再 `--regenerate`，保证可复现；手工改文件后必须跑 `--check`。
- `--check` 同时被 `scripts/check.py` 与 CI 卫生任务调用；任何真实数据、非合成图片或派生产物混入都会报红。
- 源目录只读使用：消费方应通过 `--materialize` 或复制到临时目录后再打开，绝不在 `shared-mock/` 原地生成索引或写入用户操作。

## 消费方

| 消费方 | 使用方式 |
|---|---|
| `tools/harness/run.py` | 未传 `--library` 且仓库存在 `shared-mock/` 时自动优先使用，复制到临时隔离工作区并排除 `index.db*` / `cache` / `staging` / 配对 token |
| 老库升级与格式回环测试 | 复制到临时目录作为“当前版本写入的合成库”基线；历史代际夹具仍由 `crates/core/tests/fixtures/legacy_libraries/` 提供 |
| 官网轻量试玩 / 演示脚本 | 物化到临时目录后作为演示库输入，不联网、不带任何真实用户数据 |
| 本地手工验收 | `python3 scripts/shared_mock.py --materialize <临时目录>` 后把 Fullfold 指向该临时目录（不要指向源目录） |

数据来源声明：全部内容由 `scripts/shared_mock.py` 使用 Pillow 在本机确定性生成（固定尺寸渐变 PNG/JPEG + 手写中英文占位文本），无第三方版权素材。
