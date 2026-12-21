# Fullfold 本地磁盘格式真相源

> 与代码冲突时以 `crates/core/src/` 为准（`model.rs`、`util.rs`、`index.rs`、`library_txn.rs`、`staging.rs`、`external_tags.rs`、`video/`、`live_photo.rs`）。本文只记稳定契约与不变量，不抄易腐行号。

## 1. 数据真相源与派生层

- **真相源**：图库根目录下的条目目录 `YYYY/YYYY-MM/<cap_…>/item.json` 与 `files/` 原始文件；`library.json` 保存文件夹树与空间标签；`external-tags.json` 保存外部文件夹图片标签。
- **可删重建派生层**：`.fullfold/index.db`（SQLite + FTS5）、`.fullfold/cache/**`（缩略图、Apple 预览、视频封面/临时缓存、外部搜索索引）。删除后下次打开自动重建，不丢用户数据。
- **原子写盘**：所有 JSON/文本真相源经同目录临时文件 `.<name>.<ulid>.tmp` → `write_all` → `fsync` → 原子改名（Unix 追加父目录 fsync）；不允许原地覆盖。
- **未知字段保留**：`item.json`、`library.json` 与 `folders[]` 记录均用 `extra`（serde flatten）保留未知同级字段并在写回时原样写回；旧版本程序不会误删新版本字段。

## 2. 图库根目录结构

```text
<library-root>/
  YYYY/YYYY-MM/<cap_…>/                 # 条目目录（UTC added_at 决定年月；目录名必须等于 item.id）
    item.json                           # 条目元数据（真相源）
    files/                              # 原件与派生文件（仅通过 item.json 相对路径引用）
      original.<ext>                    # 图片/视频本地原件；ext 为小写扩展名
      render.png                        # SVG/TIFF/BMP/ICO 的派生显示图（原始件仍保留）
      live.<ext>                        # 实况照片伴生短视频（≤ 24 MiB，is_live_photo=true）
      content.md / snapshot.html        # 文章正文与清洗后的离线网页快照（无可信 HTML 时无快照）
      inline/<sha8>.<ext>               # 文章正文配图（按内容 SHA-256 前 8 位命名；普通 PNG 封面共用）
      cover.<ext> / cover.png           # 非 PNG 或派生格式封面原件/预览（旧布局兼容）
      poster.<ext>                      # 视频秒存封面（历史单槽；新视频专属封面为 files/videos/<vid>.<ext>）
      videos/<vid>.jpg|png|webp、videos/<vid>.mp4   # 视频专属封面与下载后的播放文件
      site-icon.png / avatar.png        # 可选站点图标与作者头像
    versions/<13位毫秒时间戳>-<rev>.md    # 文章 Quiet 版本快照（可选）
  .fullfold/                            # 元数据目录（旧库存在 .tuxia/ 且无 .fullfold/ 时沿用 .tuxia/）
    library.json                        # 库身份、revision、文件夹树、空间标签
    library.lock                        # library.json 独占文件锁（首次写入/并发打开时创建并长期保留）
    index.db (+ -wal / -shm)            # 派生 SQLite/FTS5 索引，可删
    external-tags.json                  # 外部文件夹图片标签（可选，无则视为空表）
    cache/                              # 全部可删：thumbs/、apple-photos/、video-thumbs/、external-search.db
    trash/<cap_…>/                      # 回收站条目（保留 item.json 与 files/，item.deleted_at 非空）
    staging/                            # 新条目暂存：<id>/item/（载荷）+ <id>/owner.lock（租约）
    staging.lock                        # 暂存创建/发布/回收互斥锁
    dev-samples.json                    # 仅开发版样例清单，非必需
```

- 旧版暂存目录 `<meta>/tmp/` 仅按第 6 节保守回收；新代码只写 `staging/`（`tmp` 在 iCloud Drive 会被排除同步）。
- 回收站条目在 `<meta>/trash/<id>/`：移入回收站时从规范目录移动过去并写 `deleted_at`；恢复移动回规范目录并清空 `deleted_at`；永久清空只删除 `trash/` 下对应目录与索引行。

## 3. `item.json`

- 当前版本常量：`ITEM_SCHEMA_VERSION = 1`（图片/文章写入）、`VIDEO_ITEM_SCHEMA_VERSION = 2`（视频剪藏写入）、`MAX_ITEM_SCHEMA_VERSION = 2`。缺失 `schema_version` 按 1 读取；`> 2` 返回 `CoreError::Unsupported` 并拒绝打开/重建索引，绝不降级误读。
- **必填字段**：`id`（`cap_` + 26 位 ULID 风格小写串）、`title`、`added_at`（RFC3339，目录路径由它推导）、`original_filename`、`ext`、`bytes`、`width`、`height`、`sha256`。
- **常用字段与默认值**（缺省均兼容旧库零迁移）：
  - 组织：`kind`（`image`｜`article`｜`video`，非法/缺失按 `image`）、`status`（`inbox`｜`filed`｜`archived`，缺失按 `filed`）、`note`、`tags`（小写去重排序）、`folders`（`FolderId` 数组，自动去重）、`favorite`、`read`、`read_progress`（0.0–1.0）、`deleted_at`（RFC3339 或 null）。
  - 媒体：`palette`（最多 8 个 `#RRGGBB`）、`palette_version`（0=旧算法，后台回填当前版本）、`source_path`、`source_url`、`author`、`published_at`、`excerpt`、`reading_min`、`duration_ms`、`expected_bytes`、`platform`、`media_url`、`video_file`、`videos[]`、`cover`、`inline_images[]`（`path`/`width`/`height`，宽高必须为真实像素）、`image_widths`（正文图片宽度百分比）、`render`、`site_icon`、`author_avatar`、`exif`（相机参数兜底）。
  - 标注与质量：`highlights[]`（字节偏移 `start`/`end`、`quote`、8 色 `color`、`style`、`note`、`created_at`、`prefix`/`suffix`）、`image_notes[]`（`x`/`y` 归一化 0.01–0.99、`text` ≤ 800 字）、`video_notes[]`（`video_id` 缺省归 `v0`、`at_ms`、`text`）、`rating`（0 不落盘，1–5；写入 >5 拒绝，读取钳制到 5）、`sources[]`（`ItemSourceRef{library_id,article_id,dest}`）、`failed_images[]`、`failed_images_dismissed`。
  - 视频（schema 2）：`videos[]` 是真相源，每条含 `id`（`v1`…，旧条目合成 `v0`）、`page_url`、`media_url`、`platform`、`poster`、`file`、`duration_ms`、`width`、`height`、`bytes`、`expected_bytes`、`is_gif`；无 `videos` 的旧视频条目由 `Item::effective_videos` 按单槽字段合成 `v0`（沿用 `files/original.mp4` 兼容槽）。秒存只写封面与元数据，不自动下载。
  - 实况照片：可选 `is_live_photo`（缺省 false）与 `live_photo_video`（如 `files/live.mov`）；维护打开库时会把旧版拆分的「静态图 + `#live-video` 伴生条目」合并为一条并备份索引（只读打开跳过迁移）。
  - Quiet 关联（仅文章）：可选 `quiet_doc{library,library_path,path,last_rev,last_synced_at,synced_note_ids[],pending[],pending_remote_rev,comment_ids{},excluded_note_ids[]}`，不提升 schema；`pending[]` 最多 500 条。
  - 模板：可选 `template`（购物/选型/表格剪藏模板，缺省按普通正文）。
  - 未知字段：保留在 `extra` 中写回。
- **媒体标注输入边界**：历史 `item.json` 中超过 200 条或 800 字的记录读取时原样返回、不截断不丢弃；只有新增/修改输入才校验上限，纯删除允许清理历史超限项。
- **文章正文**：`files/content.md` 必填（缺失打开文章返回 `Corrupt`）；`files/snapshot.html` 可选（缺失回退纯净阅读，清洗保留 `<head>`/`<style>`、去脚本）；正文图片引用相对条目目录的 `files/inline/<sha8>.<ext>` 或 `files/cover.<ext>`，尺寸记录在 `inline_images`，封面宽高同时写入条目 `width`/`height`。

## 4. `library.json` 与写事务

- 当前版本 `LIBRARY_SCHEMA_VERSION = 1`；`schema_version > 1` 返回 `Unsupported`。
- 字段：`schema_version`、`revision`（`u64`，缺省 0，每次实际写入提交 `+1`）、`id`（`lib_…`）、`name`、`folders[]`（`id`、`name`、`parent`、`scope`=`gallery`|`clips`、`color`=`#RRGGBB` 或 null，外加未知字段 `extra`）、`clip_tags[]`、`gallery_tags[]`，未知顶层字段保留在 `extra`。读取时自动修复缺失/自指的 `parent`，写回时保留其它字段。
- **跨进程写事务（`library_txn.rs`）**：所有入口（桌面端/CLI/核心库）写 `library.json` 前获取 `<meta>/library.lock` 独占 OS 文件锁（锁文件长期保留，进程退出自动释放）；修改从磁盘最新版本重放并在 `library.id` 变化或磁盘 `revision` 回退/字段冲突时返回 `CoreError::Locked`，不覆盖并发写入。`open` 遇到已有 `library.json` 且锁文件不存在时保持热打开不主动建锁，首次写事务才创建锁文件。
- `item.json` 的写回同样受单进程写锁与原子写保护；条目目录用 `<meta>/staging/<id>/item` 组装后整体发布，避免半成品可见（见第 6 节）。

## 5. 打开模式（只读 / 维护）

- `Fullfold::open` / `open_named`（维护打开）：创建缺失元数据/缓存/回收站目录，处理 `library.json` 初始化与 `revision` 写事务，执行暂存回收、索引按需重建、旧版实况拆分迁移；`open_named` 的 `name` 仅用于新建库。写方法可用。
- `Fullfold::open_read_only`（只读打开）：要求已有 `library.json`；**跳过迁移与暂存回收，不创建/清理任何目录或锁文件**；若磁盘 `index.db` schema 不是当前版本、缺失或 dirty，则在内存中重建索引供查询，不写回磁盘。任何写入/缓存清理入口在只读实例上返回 `CoreError::Unsupported`。
- 更高版本 `item.json` / `library.json` 必须报 `Unsupported` 拒开，不能把图库伪装成空库并覆盖索引。

## 6. 暂存、锁与保守回收

- 所有新条目在 `<meta>/staging/<id>/` 下创建：先取 `<meta>/staging.lock`，创建目录与 `item/` 载荷，再创建 `owner.lock` 并写入 `{pid, created_at_ms, task}`，随后对 `owner.lock` 持有 OS 独占锁作为进程存活租约（`<id>/item` 发布为最终条目目录）。发布时同样持有 `staging.lock`，先释放租约再原子移动；`Drop` 清理残留载荷与目录。
- **维护回收（`staging::recover`）**：在 `staging` 与旧版 `tmp` 目录上获取 `staging.lock` 后清理：有 `owner.lock` 且能取得其非阻塞独占锁的目录 = owner 进程已退出 → 删除整目录；有 `owner.lock` 但锁仍被占用 = 活跃任务（无论 mtime 多老）→ 保留；无 `owner.lock` 的目录/文件或旧 `tmp` 条目只在全部内容 mtime 均 ≥ 7 天时视为遗留垃圾删除，不按 PID 判活。
- 只读打开不触发上述回收，避免误删其它进程正在使用的暂存。

## 7. 派生索引与缓存

- `.fullfold/index.db`：SQLite WAL + FTS5；`meta.schema_version` 当前为 `14`。打开时版本不符、标记 dirty、缺表或旧 schema 自动从磁盘 `item.json` 全量重建；索引损坏按实现返回 `Corrupt` 或重建，但绝不改写 `item.json`。索引表（`items`、`item_colors(kind,family,l)`、`item_sources`、`clip_image_rows`、`clip_article_cache`、`items_fts`、`items_fts_body`、`body_rows` 等）全部由磁盘真相源推导。
- 缩略图缓存：`<meta>/cache/thumbs/<sha256>-<mtime>-<px>.jpg`，`px` 只接受 256/512/1024（就近取整），JPEG 质量 80；同名并发请求串行化。
- 其它可删缓存：`<meta>/cache/apple-photos/{thumbs,previews}`、`<meta>/cache/video-thumbs`、`<meta>/cache/videos`、`<meta>/cache/external-search.db`（`meta.schema_version = "1"`，外部搜索派生索引）。缓存有容量上限（Apple/视频缩略图合计 128 MiB；预览/视频临时合计 512 MiB）并按 mtime 确定性裁剪；`clear_cache` 只清上述可重建目录。
- `dev-samples.json`（`schema=1`）：仅开发版样例清单，记录 `version`、`items[]` 与 `video/skipped` 状态，作为重置样例的唯一依据。

## 8. `external-tags.json`（外部文件夹标签）

- 路径 `<meta>/external-tags.json`（`TAG_STORE_FILE`），`TAG_STORE_VERSION = 1`。损坏或版本未知返回错误且不自动清空重写。
- 结构：`{ "schema_version": 1, "sources": { "fes_<32hex>": { "images": { "<相对路径>": { "tags": ["…"], "sha256": "…", "bytes": 0, "mtime_ms": 0 } } } } }`。
- 来源标识 `fes_<32hex>` 由规范化挂载根路径的 SHA-256 前 128 位生成，**不保存外部绝对路径**；匹配时同时核对内容 SHA-256（内容变化/缺失/云占位时隐藏旧标签但不删除记录）。只读外部目录，绝不写入或修改外部文件；Apple 照片不进入该索引。

## 9. Quiet 版本、导出与跨端约定

- 文章版本快照位于条目目录 `versions/<13位毫秒时间戳>-<rev>.md`（rev 清洗后取前 12 位字母数字，空则 `version`），首行固定为 `<!-- fullfold-quiet-version {"rev":…,"synced_at":…,"doc":…,"backup":…} -->`，随后空行与 Markdown 正文；每条目最多保留 30 份且总量 ≤ 64 MiB。
- Quiet 导出含 DocxXML（四色高亮映射与批注清单）与 Markdown 两种形态；资源从 `inline_images`/`cover`/正文引用收集并重命名为 `.assets/…`，不修改条目内原文件。Obsidian 导出为可选目录导入，不改动原图库布局。
- 实况照片、视频与标注均复用条目目录内相对路径，不新增顶层目录；跨端（桌面 / CLI / Wasm 演示 / 扩展）共享同一 `item.json` 字段语义，Wasm 演示使用内存 `Backend` 不落盘。

## 10. 兼容与演进规则

1. 新增可选字段必须 `#[serde(default)]` 且旧库缺省可读；删除/改义字段才提升 `schema_version`。
2. 更高版本 `item.json` / `library.json` 必须拒读（`Unsupported`），不得静默跳过或覆盖。
3. 派生索引 schema 变化由打开时自动重建兜底；历史代际夹具见 `crates/core/tests/fixtures/legacy_libraries/` 与 `legacy_upgrade_baseline.rs`。
4. 仓库内置 100% 合成轻样本库 `shared-mock/` 是格式活样例（含中英文图片/文章/视频/标注/文件夹/标签），修改格式后同步刷新并以 `python3 scripts/shared_mock.py --check` 校验。
