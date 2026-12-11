# Fullfold 核心库接口契约

界面层只依赖 `fullfold_core::Backend` trait 与 `crates/core/src/api.rs` 的公开类型；
`crates/core` 不得依赖 GPUI 或任何界面代码。**类型与方法的唯一真相源是源码**，完整签名用
`cargo doc -p fullfold-core --no-deps --open` 查看；本文件只约定跨层契约与不变量。

## 接口边界

- 界面层 → 核心库：只经 `Backend` trait（`crates/core/src/api.rs`）；临时假后端在 `crates/app/src/fake.rs`。
- 核心库 → 磁盘：图库目录即真相源（`item.json` + 原始文件）；`.fullfold/index.db`、`cache/thumbs/` 可删重建。
- 浏览器扩展 → 桌面端：只经本地桥；协议常量在 `crates/bridge/src/lib.rs`，载荷限额由 `scripts/payload_limits.py` 统一校验。

## 硬性不变量

- 所有方法阻塞；界面层负责放到后台线程，渲染线程不得直接 `import` 或 `thumbnail`。
- 写盘一律「临时文件 → fsync → 原子改名」；同一图库的写操作经单写锁串行化。
- 缩略图 `px` 只接受 256 / 512 / 1024，其它值就近取整；同一张图并发请求需串行化。
- 图片按 SHA-256 去重，重复导入只计入 duplicates；导入/捕获失败不中断整批。
- SVG/TIFF/BMP/ICO 入库保留原文件（数据真相源），另生成 `files/render.png` 派生图；缩略图与灯箱优先用派生图（`preview_path`），复制/导出/外部打开始终用 `original_path`。AVIF/HEIC 本地导入返回 `Unsupported`（“AVIF/HEIC 暂不支持，请转为 PNG/JPG 导入”）。
- 错误统一 `CoreError`：`NotFound` / `Io` / `Unsupported` / `Corrupt` / `Locked`，界面只按这五类提示。
- 条目 schema：图片/文章写 `schema_version = 1`，更高版本必须拒读而不是误当图片。
- 视频功能已彻底移除：新条目不再产生视频；历史视频条目（`kind = "video"`、`schema_version = 2`）保持只读兼容——可解析、不出现在任何列表/计数中，原始文件与 `files/poster.jpg` 不删除。

## 源码导航

| 需求 | 位置 |
|---|---|
| 类型与 `Backend` 签名 | `crates/core/src/api.rs` |
| 导入、检索、回收站与缩略图实现 | `crates/core/src/backend.rs` |
| 浏览器捕获载荷与入库 | `crates/core/src/capture.rs`、`crates/bridge/src/lib.rs` |
| 离线快照清洗 | `crates/core/src/snapshot.rs` |
| 索引与 FTS | `crates/core/src/index.rs` |
| CLI 与 AI 指南 | `crates/cli/src/`、`skills/fullfold/references/guide.md` |
| 载荷限额与文档同步 | `scripts/payload_limits.py` |

改动跨层类型时同步 `crates/app/src/fake.rs` 与 `crates/core/tests/`；行为变更需补集成测试。
