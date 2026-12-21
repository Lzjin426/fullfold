# 历史图库升级防炸库夹具

本目录是 `crates/core/tests/legacy_upgrade_baseline.rs` 使用的**确定性、100% 合成脱敏**历史图库样本。
所有图片均为脚本生成的 1×1 纯色 PNG，文本/链接使用 `example.com` 与示例内容，不含任何真实用户数据、真实路径或私密图片。

## 结构约定

每个子目录是一个独立夹具：

- `meta/library.json`、`meta/index.db`、`meta/trash/`：测试复制到临时库时分别映射为 `<库>/.fullfold/...`（仓库卫生门禁禁止跟踪 `.fullfold` 目录，所以源夹具使用中性的 `meta/` 目录名）。
- `<年>/<年-月>/<cap_id>/item.json` 与 `files/`：对应临时库根下的真实条目目录。
- `index.db` 中仅包含该代际的历史 schema、历史列与合成行；版本不符时由真实后端重建派生索引。

## 代际与异常样本

| 夹具 | 历史形态 | 重点覆盖 |
|---|---|---|
| `generation_a_v6` | v6（覆盖早期 v4/v6 形态） | `item.json` 缺 `status`/`kind`/现代字段、旧三列 `item_colors`、无正文副表、旧版 `library.json`、回收站条目 |
| `generation_b_v9` | v9（覆盖 v8/v9 形态） | 正文 FTS 副表、旧三列 `item_colors`、`status=inbox`、旧 `library.json` 空间标签 |
| `generation_c_v12` | v12（v0.1.5 时代） | 全局搜索/正文副表、旧主色版本（`palette_version=0` 错色板）、划词高亮与批注、图片自由标注、外链、父子文件夹 |
| `generation_d_v13` | v13（实况照片分支） | `is_live_photo`/`live_photo_video` 配对、旧三列 `item_colors`、旧视频剪藏条目 |
| `generation_d_v14` | v14（当前 schema） | 实况照片配对 + 新 `item_colors(kind,family,l)`、`palette_version=2`、当前格式热启动不重建 |
| `anomaly_meta_missing_version` | 异常 | `meta` 表缺少 `schema_version` 行时自愈重建 |
| `anomaly_meta_corrupt` | 异常 | `meta` 表结构损坏时返回 `Corrupt` 且不改写真相源 |
| `anomaly_index_zero` | 异常 | `index.db` 为 0 字节时按磁盘真相源重建 |
| `anomaly_index_garbage` | 异常 | `index.db` 非 SQLite 损坏字节时返回 `Corrupt` 且不改写真相源 |
| `anomaly_future_library_schema` | 异常 | `library.json` 未来版本 `schema_version=99` 返回 `Unsupported`，不创建/覆盖索引 |
| `anomaly_future_item_schema` | 异常 | `item.json` 未来版本 `schema_version=99` 返回 `Unsupported`，不误读、不破坏磁盘文件 |

## 生成与扩展

夹具由同目录 `generate.py` 生成（仅标准库，`python crates/core/tests/fixtures/legacy_libraries/generate.py`），历史 DDL 逐段核对自仓库历史中的 `crates/core/src/index.rs`。后续升 `SCHEMA_VERSION` 或新增持久化字段时：

1. 用发布版/当前版代码另存一份同结构的小体量夹具；
2. 在 `legacy_upgrade_baseline.rs` 顶部唯一测试常量 `CURRENT_SCHEMA_VERSION` 同步升号，并追加该代际断言；
3. 确保总新增体积保持在小体积范围内，且 `python scripts/hygiene.py` 与 `python scripts/payload_limits.py` 仍为 0 违规。
