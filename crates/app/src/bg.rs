//! 后台线程：所有 backend 调用（含库打开、原图导出、Finder 定位、系统打开）都走这里，UI 只收发消息。

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::api::*;
use crate::fake::FakeBackend;
use crate::quiet_cli::{self, QuietFolder, QuietLibrary};

pub type SharedBackend = Arc<dyn Backend + Send + Sync>;

pub enum Job {
    Open {
        path: PathBuf,
    },
    SetFake,
    Query {
        generation: u64,
        filter: Filter,
        sort: Sort,
    },
    Counts(Option<ScopeFilter>),
    Tags(Option<ScopeFilter>),
    Folders(Option<ScopeFilter>),
    Item {
        id: ItemId,
        want_exif: bool,
    },
    Items(Vec<ItemId>),
    Patch {
        id: ItemId,
        patch: Patch,
    },
    PatchMany {
        ids: Vec<ItemId>,
        patch: Patch,
    },
    Trash(Vec<ItemId>),
    Restore(Vec<ItemId>),
    Purge(Vec<ItemId>),
    EmptyTrash,
    CreateFolder {
        name: String,
        parent: Option<FolderId>,
        scope: ScopeFilter,
    },
    CreateTag {
        name: String,
        scope: ScopeFilter,
    },
    DeleteTag {
        name: String,
        scope: ScopeFilter,
    },
    RenameFolder {
        id: FolderId,
        name: String,
    },
    DeleteFolder(FolderId),
    MoveFolder {
        id: FolderId,
        new_parent: Option<FolderId>,
    },
    ImportInto {
        sources: Vec<ImportSource>,
        folder: Option<FolderId>,
    },
    Thumb {
        id: ItemId,
        px: u32,
    },
    OriginalForPreview(ItemId),
    CopyItems(Vec<ItemId>),
    RevealInFinder(ItemId),
    OpenExternal(ItemId),
    Export {
        ids: Vec<ItemId>,
        dest_dir: PathBuf,
    },
    /// 文章卡临时元数据：读 item.json 并定位条目目录（封面绝对路径随结果返回）。
    ArticleMeta(ItemId),
    /// 阅读页正文：`files/content.md` 的 Markdown 原文。
    ArticleDoc(ItemId),
    /// 三栏剪藏阅读器一次性加载完整条目、目录、正文与本地快照路径。
    ArticleFull(ItemId),
    /// 用系统默认浏览器打开指定 URL（跳回原网页）。
    OpenUrl(String),
    /// 用系统默认应用/浏览器打开指定本地文件（如离线 snapshot.html）。
    OpenPath(PathBuf),
    /// Quiet 导出（无 CLI 时的兜底）：生成 DocxXML，写入 `dest`，资源复制到同目录 `.assets/`。
    QuietExport {
        id: ItemId,
        dest: PathBuf,
    },
    /// Quiet CLI：探测 CLI 并列出所有 Quiet 库。
    QuietLoadLibraries,
    /// Quiet CLI：列出指定库下所有多级子文件夹。
    QuietLoadFolders {
        bin: PathBuf,
        library: String,
    },
    /// Quiet CLI：在指定父目录下新建子文件夹。
    QuietCreateFolder {
        bin: PathBuf,
        library: String,
        parent_in: String,
        name: String,
    },
    /// Quiet CLI：批量导出条目为 Quiet 富文本文档（`.xml`）。
    QuietCliImport {
        bin: PathBuf,
        ids: Vec<ItemId>,
        target_in: String,
        title_override: Option<String>,
        include_highlights: bool,
        open_after: bool,
        library_root: Option<PathBuf>,
    },
    /// 本地桥捕获：落库（去重 + status=inbox），结果回填桥的 reply 通道。
    SaveCapture {
        payload: CapturePayload,
        reply: std::sync::mpsc::SyncSender<std::result::Result<CaptureReport, String>>,
    },
    /// 本地桥视频上传：新建视频条目，结果回填桥的 reply 通道。
    SaveVideo {
        meta: CaptureVideoMeta,
        temp_path: PathBuf,
        reply: std::sync::mpsc::SyncSender<
            std::result::Result<CaptureReport, fullfold_bridge::VideoCaptureError>,
        >,
    },
    /// 本地桥视频上传：附加进已有文章（文件 → `files/video/`，正文占位替换）。
    AttachVideo {
        article_id: ItemId,
        slot: Option<u32>,
        name: String,
        temp_path: PathBuf,
        reply: std::sync::mpsc::SyncSender<
            std::result::Result<CaptureReport, fullfold_bridge::VideoCaptureError>,
        >,
    },
    Rescan,
}

pub enum Msg {
    Opened(std::result::Result<LibraryInfo, String>),
    Query {
        generation: u64,
        page: std::result::Result<Page, String>,
    },
    Counts(std::result::Result<Counts, String>),
    Tags(std::result::Result<Vec<TagCount>, String>),
    Folders(std::result::Result<Vec<Folder>, String>),
    Item {
        id: ItemId,
        item: std::result::Result<Item, String>,
        exif: Option<std::result::Result<Exif, String>>,
    },
    Items(Vec<Item>),
    Patched {
        id: ItemId,
        result: std::result::Result<Item, String>,
    },
    OpDone {
        what: &'static str,
        result: std::result::Result<(), String>,
    },
    ImportProgress(ImportProgress),
    ImportDone(std::result::Result<ImportReport, String>),
    Thumb {
        id: ItemId,
        px: u32,
        path: std::result::Result<PathBuf, String>,
    },
    OriginalPath {
        id: ItemId,
        path: std::result::Result<PathBuf, String>,
    },
    CopyReady {
        paths: Vec<PathBuf>,
        image_bytes: Option<(Vec<u8>, String)>,
        error: Option<String>,
    },
    /// (完整条目, 条目目录)
    ArticleMeta {
        id: ItemId,
        result: std::result::Result<(Item, Option<PathBuf>), String>,
    },
    ArticleDoc {
        id: ItemId,
        markdown: std::result::Result<String, String>,
    },
    ArticleFull {
        id: ItemId,
        item: std::result::Result<Item, String>,
        dir: Option<PathBuf>,
        markdown: Option<std::result::Result<String, String>>,
        snapshot: Option<PathBuf>,
    },
    /// 写出的 xml 路径。
    QuietDone(std::result::Result<PathBuf, String>),
    QuietLibraries(std::result::Result<(PathBuf, Vec<QuietLibrary>), String>),
    QuietFolders {
        library: String,
        result: std::result::Result<Vec<QuietFolder>, String>,
    },
    QuietFolderCreated {
        library: String,
        result: std::result::Result<String, String>,
    },
    QuietCliDone(std::result::Result<String, String>),
    /// 本地桥捕获落库完成（新增/重复数，成功后刷新列表）。
    CaptureSaved {
        accepted: usize,
        duplicates: usize,
    },
    Notice(String),
    Rescanned(std::result::Result<(), String>),
}

/// 需要竖裁时返回 (top, height)；横向封面返回 None。
fn cover_band(width: u32, height: u32, aspect: f32) -> Option<(u32, u32)> {
    let band = ((width as f32 / aspect).round() as u32).clamp(1, height);
    (height > band + 1).then_some(((height - band) / 2, band))
}

fn err(e: CoreError) -> String {
    e.to_string()
}

fn unique_dest(dir: &std::path::Path, filename: &str) -> PathBuf {
    let base = std::path::Path::new(filename);
    let stem = base
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("image");
    let ext = base.extension().and_then(|s| s.to_str()).unwrap_or("");
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    for i in 1..10_000 {
        let name = if ext.is_empty() {
            format!("{stem}_{i}")
        } else {
            format!("{stem}_{i}.{ext}")
        };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem}_copy"))
}

/// 后台消息出口：每发一条 UI 消息就顺带打一次「有消息」唤醒信号。
/// 信号通道容量 1，忙碌时多次发送会合并成一次跨线程唤醒；UI 侧消费完消息后
/// 空闲即零轮询，不再靠帧回路轮询接收端。
#[derive(Clone)]
struct MsgSink {
    msgs: async_channel::Sender<Msg>,
    wake: async_channel::Sender<()>,
}

impl MsgSink {
    fn send(&self, msg: Msg) -> std::result::Result<(), async_channel::SendError<Msg>> {
        let out = self.msgs.send_blocking(msg);
        let _ = self.wake.try_send(());
        out
    }
}

struct Worker {
    backend: Option<SharedBackend>,
    shared: Arc<Mutex<Option<SharedBackend>>>,
    tx: MsgSink,
}

impl Worker {
    fn set_backend(&mut self, next: SharedBackend) {
        self.backend = Some(next.clone());
        if let Ok(mut guard) = self.shared.lock() {
            *guard = Some(next);
        }
    }

    fn run(&mut self, job: Job) {
        match job {
            Job::Open { path } => match Fullfold::open(&path) {
                Ok(core) => {
                    let shared: SharedBackend = Arc::new(core);
                    self.set_backend(shared.clone());
                    let _ = self.tx.send(Msg::Opened(Ok(shared.info())));
                }
                Err(e) => {
                    let _ = self.tx.send(Msg::Opened(Err(err(e))));
                }
            },
            Job::SetFake => {
                let fake: SharedBackend = Arc::new(FakeBackend::new_seeded(10_000));
                self.set_backend(fake.clone());
                let _ = self.tx.send(Msg::Opened(Ok(fake.info())));
            }
            Job::Query {
                generation,
                filter,
                sort,
            } => {
                let page = match &self.backend {
                    Some(b) => b.query(&filter, sort, 0, 50_000).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Query { generation, page });
            }
            Job::Counts(scope) => {
                let r = match &self.backend {
                    Some(b) => b.counts_for(scope).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Counts(r));
            }
            Job::Tags(scope) => {
                let r = match &self.backend {
                    Some(b) => b.tags_for(scope).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Tags(r));
            }
            Job::Folders(scope) => {
                let r = match &self.backend {
                    Some(b) => b.folders_for(scope).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Folders(r));
            }
            Job::Item { id, want_exif } => match &self.backend {
                Some(b) => {
                    let item = b.item(&id).map_err(err);
                    let exif = if want_exif {
                        Some(b.exif(&id).map_err(err))
                    } else {
                        None
                    };
                    let _ = self.tx.send(Msg::Item { id, item, exif });
                }
                None => {
                    let _ = self.tx.send(Msg::Item {
                        id,
                        item: Err("尚未打开图库".into()),
                        exif: None,
                    });
                }
            },
            Job::Items(ids) => {
                let mut out = Vec::new();
                if let Some(b) = &self.backend {
                    for id in ids {
                        if let Ok(item) = b.item(&id) {
                            out.push(item);
                        }
                    }
                }
                let _ = self.tx.send(Msg::Items(out));
            }
            Job::Patch { id, patch } => {
                let result = match &self.backend {
                    Some(b) => b.patch(&id, &patch).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Patched { id, result });
            }
            Job::PatchMany { ids, patch } => {
                let result = match &self.backend {
                    Some(b) => b.patch_many(&ids, &patch).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "patch_many",
                    result,
                });
            }
            Job::Trash(ids) => {
                let result = match &self.backend {
                    Some(b) => b.trash(&ids).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "trash",
                    result,
                });
            }
            Job::Restore(ids) => {
                let result = match &self.backend {
                    Some(b) => b.restore(&ids).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "restore",
                    result,
                });
            }
            Job::Purge(ids) => {
                let result = match &self.backend {
                    Some(b) => b.purge(&ids).map(|_| ()).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "purge",
                    result,
                });
            }
            Job::EmptyTrash => {
                let result = match &self.backend {
                    Some(b) => b.empty_trash().map(|_| ()).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "empty_trash",
                    result,
                });
            }
            Job::CreateFolder {
                name,
                parent,
                scope,
            } => {
                let result = match &self.backend {
                    Some(b) => b
                        .create_folder_in(&name, parent.as_ref(), scope)
                        .map(|_| ())
                        .map_err(err),
                    None => Err("尚未打开库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "create_folder",
                    result,
                });
            }
            Job::CreateTag { name, scope } => {
                let result = match &self.backend {
                    Some(b) => b.create_tag(&name, scope).map(|_| ()).map_err(err),
                    None => Err("尚未打开库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "create_tag",
                    result,
                });
            }
            Job::DeleteTag { name, scope } => {
                let result = match &self.backend {
                    Some(b) => b.delete_tag(&name, scope).map_err(err),
                    None => Err("尚未打开库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "delete_tag",
                    result,
                });
            }
            Job::RenameFolder { id, name } => {
                let result = match &self.backend {
                    Some(b) => b.rename_folder(&id, &name).map(|_| ()).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "rename_folder",
                    result,
                });
            }
            Job::DeleteFolder(id) => {
                let result = match &self.backend {
                    Some(b) => b.delete_folder(&id).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "delete_folder",
                    result,
                });
            }
            Job::MoveFolder { id, new_parent } => {
                let result = match &self.backend {
                    Some(b) => b
                        .move_folder(&id, new_parent.as_ref())
                        .map(|_| ())
                        .map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OpDone {
                    what: "move_folder",
                    result,
                });
            }
            Job::ImportInto { sources, folder } => match &self.backend {
                Some(b) => {
                    let tx = self.tx.clone();
                    let mut progress = |p: ImportProgress| {
                        let _ = tx.send(Msg::ImportProgress(p));
                    };
                    let result = b.import(sources, &mut progress).map_err(err);
                    if let (Ok(report), Some(fid)) = (&result, folder) {
                        if !report.imported_ids.is_empty() {
                            let patch = Patch {
                                add_folders: vec![fid],
                                ..Default::default()
                            };
                            let _ = b.patch_many(&report.imported_ids, &patch);
                        }
                    }
                    let _ = self.tx.send(Msg::ImportDone(result));
                }
                None => {
                    let _ = self.tx.send(Msg::ImportDone(Err("尚未打开图库".into())));
                }
            },
            Job::Thumb { id, px } => {
                let result = match &self.backend {
                    Some(b) => b
                        .thumbnail(&id, px)
                        .map(|path| article_card_cover(b, &id, px, &path))
                        .map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Thumb {
                    id,
                    px,
                    path: result,
                });
            }
            Job::OriginalForPreview(id) => {
                let result = match &self.backend {
                    Some(b) => b.original_path(&id).map_err(err),
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::OriginalPath { id, path: result });
            }
            Job::CopyItems(ids) => match &self.backend {
                Some(b) => {
                    let mut paths = Vec::new();
                    for id in &ids {
                        if let Ok(p) = b.original_path(id) {
                            paths.push(p);
                        }
                    }
                    if paths.is_empty() {
                        let _ = self.tx.send(Msg::CopyReady {
                            paths,
                            image_bytes: None,
                            error: Some("找不到可复制的原图文件".into()),
                        });
                    } else {
                        let image_bytes = if paths.len() == 1 {
                            let is_img = b
                                .item(&ids[0])
                                .map(|it| it.kind == ItemKind::Image)
                                .unwrap_or(false);
                            if is_img {
                                let p = &paths[0];
                                let ext = p
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .unwrap_or("png")
                                    .to_lowercase();
                                std::fs::read(p).ok().map(|bytes| (bytes, ext))
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        let _ = self.tx.send(Msg::CopyReady {
                            paths,
                            image_bytes,
                            error: None,
                        });
                    }
                }
                None => {
                    let _ = self.tx.send(Msg::CopyReady {
                        paths: Vec::new(),
                        image_bytes: None,
                        error: Some("尚未打开图库".into()),
                    });
                }
            },
            Job::RevealInFinder(id) => match &self.backend {
                Some(b) => match b.original_path(&id) {
                    Ok(path) => {
                        #[cfg(target_os = "macos")]
                        let status = Command::new("open").arg("-R").arg(&path).status();
                        #[cfg(target_os = "windows")]
                        let status = Command::new("explorer")
                            .arg(format!("/select,{}", path.display()))
                            .status();
                        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                        let status = Command::new("xdg-open")
                            .arg(path.parent().unwrap_or(&path))
                            .status();
                        if let Err(e) = status {
                            let _ = self.tx.send(Msg::Notice(format!("无法定位文件：{e}")));
                        }
                    }
                    Err(e) => {
                        let _ = self.tx.send(Msg::Notice(err(e)));
                    }
                },
                None => {}
            },
            Job::OpenExternal(id) => match &self.backend {
                Some(b) => match b.original_path(&id) {
                    Ok(path) => {
                        #[cfg(target_os = "macos")]
                        let status = Command::new("open").arg(&path).status();
                        #[cfg(target_os = "windows")]
                        let status = Command::new("cmd")
                            .args(["/C", "start", ""])
                            .arg(&path)
                            .status();
                        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                        let status = Command::new("xdg-open").arg(&path).status();
                        if let Err(e) = status {
                            let _ = self.tx.send(Msg::Notice(format!("无法外部打开：{e}")));
                        }
                    }
                    Err(e) => {
                        let _ = self.tx.send(Msg::Notice(err(e)));
                    }
                },
                None => {}
            },
            Job::Export { ids, dest_dir } => match &self.backend {
                Some(b) => {
                    let mut ok = 0usize;
                    let mut fail = 0usize;
                    for id in &ids {
                        let item_res = b.item(id);
                        let path_res = b.original_path(id);
                        match (item_res, path_res) {
                            (Ok(item), Ok(src)) => {
                                let name = if item.original_filename.trim().is_empty() {
                                    format!("{}.{}", item.title, item.ext)
                                } else {
                                    item.original_filename.clone()
                                };
                                let dst = unique_dest(&dest_dir, &name);
                                if std::fs::copy(&src, &dst).is_ok() {
                                    ok += 1;
                                } else {
                                    fail += 1;
                                }
                            }
                            _ => fail += 1,
                        }
                    }
                    let msg = if fail == 0 {
                        format!("已导出 {ok} 张原图到 {}", dest_dir.display())
                    } else {
                        format!("导出完成：成功 {ok}，失败 {fail}")
                    };
                    let _ = self.tx.send(Msg::Notice(msg));
                }
                None => {
                    let _ = self.tx.send(Msg::Notice("尚未打开图库".into()));
                }
            },
            Job::ArticleMeta(id) => {
                let result = match &self.backend {
                    Some(b) => match b.item(&id) {
                        Ok(item) => {
                            // original_path 对文章返回封面或正文，向上找 item.json 得条目目录。
                            let dir = b.original_path(&id).ok().and_then(|p| {
                                let mut cur = p.parent();
                                while let Some(d) = cur {
                                    if d.join("item.json").is_file() {
                                        return Some(d.to_path_buf());
                                    }
                                    cur = d.parent();
                                }
                                None
                            });
                            Ok((item, dir))
                        }
                        Err(e) => Err(err(e)),
                    },
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::ArticleMeta { id, result });
            }
            Job::ArticleDoc(id) => {
                let markdown = match &self.backend {
                    Some(b) => match b.article(&id) {
                        Ok(doc) => std::fs::read_to_string(&doc.markdown_path).map_err(|e| {
                            format!("读取正文失败：{e}")
                        }),
                        Err(e) => Err(err(e)),
                    },
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::ArticleDoc { id, markdown });
            }
            Job::ArticleFull(id) => {
                match &self.backend {
                    Some(b) => match b.item(&id) {
                        Ok(item) => {
                            let dir = b.original_path(&id).ok().and_then(|p| {
                                let mut cur = p.parent();
                                while let Some(d) = cur {
                                    if d.join("item.json").is_file() {
                                        return Some(d.to_path_buf());
                                    }
                                    cur = d.parent();
                                }
                                None
                            });
                            let (markdown, snapshot) = if item.kind == ItemKind::Article {
                                match b.article(&id) {
                                    Ok(doc) => {
                                        let md = std::fs::read_to_string(&doc.markdown_path)
                                            .map_err(|e| format!("读取正文失败：{e}"));
                                        let snap = doc.html_path.filter(|path| path.is_file());
                                        (Some(md), snap)
                                    }
                                    Err(e) => (Some(Err(err(e))), None),
                                }
                            } else {
                                (None, None)
                            };
                            let _ = self.tx.send(Msg::ArticleFull {
                                id,
                                item: Ok(item),
                                dir,
                                markdown,
                                snapshot,
                            });
                        }
                        Err(e) => {
                            let _ = self.tx.send(Msg::ArticleFull {
                                id,
                                item: Err(err(e)),
                                dir: None,
                                markdown: None,
                                snapshot: None,
                            });
                        }
                    },
                    None => {
                        let _ = self.tx.send(Msg::ArticleFull {
                            id,
                            item: Err("尚未打开图库".into()),
                            dir: None,
                            markdown: None,
                            snapshot: None,
                        });
                    }
                }
            }
            Job::OpenUrl(url) => {
                if let Err(e) = open_url_external(&url) {
                    let _ = self.tx.send(Msg::Notice(format!("无法打开链接：{e}")));
                }
            }
            Job::OpenPath(path) => {
                if let Err(e) = open_path_external(&path) {
                    let _ = self.tx.send(Msg::Notice(format!("无法打开文件：{e}")));
                }
            }
            Job::QuietLoadLibraries => {
                let result = match quiet_cli::find_quiet_bin() {
                    Some(bin) => quiet_cli::list_libraries(&bin).map(|libs| (bin, libs)),
                    None => Err("未检测到 quiet CLI（可在 Quiet 设置 → 连接 Agent 中安装命令行工具）".into()),
                };
                let _ = self.tx.send(Msg::QuietLibraries(result));
            }
            Job::QuietLoadFolders { bin, library } => {
                let result = quiet_cli::list_folders(&bin, &library);
                let _ = self.tx.send(Msg::QuietFolders { library, result });
            }
            Job::QuietCreateFolder {
                bin,
                library,
                parent_in,
                name,
            } => {
                let result = quiet_cli::create_folder(&bin, &parent_in, &name);
                let _ = self.tx.send(Msg::QuietFolderCreated { library, result });
            }
            Job::QuietCliImport {
                bin,
                ids,
                target_in,
                title_override,
                include_highlights,
                open_after,
                library_root,
            } => {
                match &self.backend {
                    Some(b) => {
                        let backend = b.clone();
                        let tx = self.tx.clone();
                        // 批量导出要与列表/搜索/切目录并行，不能占着后台查询队列。
                        let _ = thread::Builder::new()
                            .name("fullfold-quiet-import".into())
                            .spawn(move || {
                                let result = quiet_import(
                                    &backend,
                                    &bin,
                                    &ids,
                                    &target_in,
                                    title_override.as_deref(),
                                    include_highlights,
                                    open_after,
                                    library_root.as_deref(),
                                );
                                let _ = tx.send(Msg::QuietCliDone(result));
                            });
                    }
                    None => {
                        let _ = self.tx.send(Msg::QuietCliDone(Err("尚未打开图库".into())));
                    }
                }
            }
            Job::QuietExport { id, dest } => {
                let result = match &self.backend {
                    Some(b) => match b.export_quiet(&id) {
                        Ok(quiet) => {
                            let dst = unique_dest(
                                dest.parent().unwrap_or(std::path::Path::new(".")),
                                &dest
                                    .file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_else(|| "article.xml".into()),
                            );
                            let mut out = Ok(());
                            if let Some(parent) = dst.parent() {
                                out = std::fs::create_dir_all(parent).map_err(|e| e.to_string());
                                if out.is_ok() {
                                    out = std::fs::write(&dst, quiet.xml.as_bytes())
                                        .map_err(|e| e.to_string());
                                }
                            }
                            match out {
                                Ok(()) => {
                                    if let Some(parent) = dst.parent() {
                                        let assets_dir = parent.join(".assets");
                                        for asset in &quiet.assets {
                                            let _ = std::fs::create_dir_all(&assets_dir);
                                            if let Some(name) = asset.file_name() {
                                                let _ = std::fs::copy(
                                                    asset,
                                                    assets_dir.join(name),
                                                );
                                            }
                                        }
                                    }
                                    Ok(dst)
                                }
                                Err(e) => Err(format!("写入 XML 失败：{e}")),
                            }
                        }
                        Err(e) => Err(err(e)),
                    },
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::QuietDone(result));
            }
            Job::SaveVideo {
                meta,
                temp_path,
                reply,
            } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video".into())
                        .spawn(move || {
                            let result =
                                backend.save_captured_video(&meta, &temp_path).map_err(|error| {
                                    video_capture_error(error)
                                });
                            // 扩展上传与图库导入一样实时刷新列表/收件箱，不必等下次启动。
                            if let Ok(report) = &result {
                                if report.accepted > 0 {
                                    let _ = tx.send(Msg::CaptureSaved {
                                        accepted: report.accepted,
                                        duplicates: report.duplicates,
                                    });
                                }
                            }
                            let _ = reply.send(result);
                        });
                }
                None => {
                    let _ = std::fs::remove_file(&temp_path);
                    let _ = reply.send(Err(fullfold_bridge::VideoCaptureError::Internal(
                        "尚未打开图库".into(),
                    )));
                }
            },
            Job::AttachVideo {
                article_id,
                slot,
                name,
                temp_path,
                reply,
            } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-attach".into())
                        .spawn(move || {
                            let result = backend
                                .attach_video_to_article(&article_id, slot, &name, &temp_path)
                                .map_err(video_capture_error);
                            let _ = reply.send(result);
                        });
                }
                None => {
                    let _ = std::fs::remove_file(&temp_path);
                    let _ = reply.send(Err(fullfold_bridge::VideoCaptureError::Internal(
                        "尚未打开图库".into(),
                    )));
                }
            },
            Job::SaveCapture { payload, reply } => {
                // 在独立线程执行捕获（避免偶发外链下载阻塞主后台查询队列）
                match &self.backend {
                    Some(b) => {
                        let backend = b.clone();
                        let tx = self.tx.clone();
                        let _ = thread::Builder::new()
                            .name("fullfold-capture".into())
                            .spawn(move || {
                                let mut noop = |_: ImportProgress| {};
                                let result = backend.save_capture(&payload, &mut noop).map_err(err);
                                if let Ok(report) = &result {
                                    let _ = tx.send(Msg::CaptureSaved {
                                        accepted: report.accepted,
                                        duplicates: report.duplicates,
                                    });
                                }
                                let _ = reply.send(result);
                            });
                    }
                    None => {
                        let _ = reply.send(Err("尚未打开图库".into()));
                    }
                }
            }
            Job::Rescan => {
                let result = match &self.backend {
                    Some(b) => {
                        let mut noop = |_: ImportProgress| {};
                        b.rescan(&mut noop).map_err(err)
                    }
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Rescanned(result));
            }
        }
    }
}

/// 批量导出到 Quiet：文章走 DocxXML（原位 4 色高亮 + 原生批注），图片仍走 Markdown。
#[allow(clippy::too_many_arguments)]
fn quiet_import(
    backend: &SharedBackend,
    bin: &std::path::Path,
    ids: &[ItemId],
    target_in: &str,
    title_override: Option<&str>,
    include_highlights: bool,
    open_after: bool,
    library_root: Option<&std::path::Path>,
) -> std::result::Result<String, String> {
    let multi = ids.len() > 1;
    let mut failed: Vec<(String, String)> = Vec::new();
    let mut ok = 0usize;
    let mut last_ok: Option<String> = None;
    let mut opened = false;
    let total = ids.len();
    for (idx, id) in ids.iter().enumerate() {
        let item = match backend.item(id) {
            Ok(item) => item,
            Err(e) => {
                failed.push((id.clone(), err(e)));
                continue;
            }
        };
        let title = if !multi {
            title_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| item.title.clone())
        } else {
            item.title.clone()
        };
        let should_open = open_after && idx + 1 == total;
        if item.kind != ItemKind::Article {
            // 图片条目没有正文 XML：沿用 Markdown 导入。
            let result = backend
                .export_quiet_markdown(id, include_highlights)
                .map_err(err)
                .and_then(|exp| {
                    quiet_cli::export_rich_doc(bin, &title, &exp.markdown, target_in, should_open)
                });
            match result {
                Ok(path) => {
                    ok += 1;
                    opened |= should_open;
                    last_ok = Some(path);
                }
                Err(e) => failed.push((title, e)),
            }
            continue;
        }

        let export = match backend.export_quiet_docxml(id, include_highlights) {
            Ok(export) => export,
            Err(e) => {
                failed.push((title, err(e)));
                continue;
            }
        };
        let xml = replace_xml_title(&export.xml, &quiet_cli::sanitize_quiet_title(&title));
        let (xml, _assets) = stage_xml_assets(&xml, &export.assets, id, library_root);
        let xml_path = temp_xml_path(id);
        if let Some(parent) = xml_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::write(&xml_path, xml.as_bytes()) {
            failed.push((title, format!("写入临时 XML 失败：{e}")));
            continue;
        }
        let import = quiet_cli::import_docxml(bin, library_root, &xml_path, target_in, should_open);
        let _ = std::fs::remove_file(&xml_path);
        let doc = match import {
            Ok(doc) => doc,
            Err(e) => {
                failed.push((title, e));
                continue;
            }
        };
        opened |= should_open;
        ok += 1;
        last_ok = Some(doc.clone());

        if include_highlights && !item.highlights.is_empty() {
            let outcome = attach_quiet_comments(
                bin,
                library_root,
                &doc,
                &item.highlights,
                &export.unplaced,
            );
            let mut fallback: Vec<usize> = outcome.failed;
            for ix in export.unplaced {
                if !fallback.contains(&ix) {
                    fallback.push(ix);
                }
            }
            if !fallback.is_empty() {
                let summary = annotation_summary(&item.highlights, &fallback);
                if !summary.trim().is_empty() {
                    if let Err(e) = quiet_cli::insert_summary(bin, library_root, &doc, &summary) {
                        failed.push((title, format!("批注兜底写入失败：{e}")));
                        ok = ok.saturating_sub(1);
                        continue;
                    }
                }
            }
        }
    }
    if open_after && !opened {
        if let Some(path) = last_ok.as_deref() {
            let _ = quiet_cli::open_doc(bin, path, library_root);
        }
    }
    summarize_quiet_import(ok, &failed, target_in, multi, last_ok.as_deref())
}

/// 把 `<title>` 换成用户在导出弹窗里确认的标题。
fn replace_xml_title(xml: &str, title: &str) -> String {
    if let (Some(start), Some(end)) = (xml.find("<title>"), xml.find("</title>")) {
        if start < end {
            let mut out = String::new();
            out.push_str(&xml[..start]);
            out.push_str("<title>");
            out.push_str(&title.replace('&', "&amp;").replace('<', "&lt;"));
            out.push_str("</title>");
            out.push_str(&xml[end + "</title>".len()..]);
            return out;
        }
    }
    xml.to_string()
}

/// 把本地图片复制进 Quiet 库的 `.assets/`，并把 XML 里的 `.assets/<name>` 换成唯一名。
fn stage_xml_assets(
    xml: &str,
    assets: &[std::path::PathBuf],
    id: &str,
    library_root: Option<&std::path::Path>,
) -> (String, Vec<std::path::PathBuf>) {
    let Some(root) = library_root else {
        return (xml.to_string(), Vec::new());
    };
    let assets_dir = root.join(".assets");
    if std::fs::create_dir_all(&assets_dir).is_err() {
        return (xml.to_string(), Vec::new());
    }
    let mut out = xml.to_string();
    let mut copied = Vec::new();
    for path in assets {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(id, &mut hasher);
        std::hash::Hash::hash(name, &mut hasher);
        let unique = format!("ff-{:016x}-{}", std::hash::Hasher::finish(&hasher), name);
        if std::fs::copy(path, assets_dir.join(&unique)).is_ok() {
            out = out.replace(
                &format!("src=\".assets/{name}\""),
                &format!("src=\".assets/{unique}\""),
            );
            copied.push(path.clone());
        }
    }
    (out, copied)
}

fn temp_xml_path(id: &str) -> std::path::PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(id, &mut hasher);
    std::env::temp_dir().join(format!(
        "fullfold-quiet-{}-{:016x}.xml",
        std::process::id(),
        std::hash::Hasher::finish(&hasher)
    ))
}

/// 把带文字的批注挂到 Quiet 原生评论；返回挂不上的 highlights 下标。
struct CommentOutcome {
    failed: Vec<usize>,
}

fn attach_quiet_comments(
    bin: &std::path::Path,
    library: Option<&std::path::Path>,
    doc: &str,
    highlights: &[crate::api::Highlight],
    unplaced: &[usize],
) -> CommentOutcome {
    let mut failed: Vec<usize> = Vec::new();
    let blocks = match quiet_cli::list_blocks(bin, doc, library) {
        Ok(blocks) => blocks,
        Err(_) => {
            return CommentOutcome {
                failed: (0..highlights.len())
                    .filter(|i| {
                        !highlights[*i].note.trim().is_empty() && !unplaced.contains(i)
                    })
                    .collect(),
            };
        }
    };
    let mut used: std::collections::HashMap<(String, String), usize> = std::collections::HashMap::new();
    let mut unsupported = false;
    for (ix, hl) in highlights.iter().enumerate() {
        let note = hl.note.trim();
        if note.is_empty() || unplaced.contains(&ix) {
            continue;
        }
        let quote = hl.quote.trim();
        if quote.is_empty() {
            failed.push(ix);
            continue;
        }
        if unsupported {
            failed.push(ix);
            continue;
        }
        let mut target: Option<(String, usize)> = None;
        for block in &blocks {
            if !block.text.contains(quote) {
                continue;
            }
            let key = (block.reference.clone(), quote.to_string());
            let occurrence = used.get(&key).copied().unwrap_or(0) + 1;
            target = Some((block.reference.clone(), occurrence));
            break;
        }
        let Some((reference, occurrence)) = target else {
            failed.push(ix);
            continue;
        };
        match quiet_cli::add_comment(
            bin,
            library,
            doc,
            &reference,
            note,
            quote,
            occurrence,
            "Fullfold",
        ) {
            Ok(()) => {
                let key = (reference, quote.to_string());
                used.insert(key, occurrence);
            }
            Err(e) => {
                failed.push(ix);
                if quiet_cli::comment_unsupported(&e) {
                    unsupported = true;
                }
            }
        }
    }
    CommentOutcome { failed }
}

/// 兜底汇总（仅未原位落上/挂上的条目）：默认不写，只有需要时才放文首。
fn annotation_summary(highlights: &[crate::api::Highlight], failed: &[usize]) -> String {
    let mut body = String::new();
    let mut indexes = failed.to_vec();
    indexes.sort_unstable();
    indexes.dedup();
    for ix in indexes {
        let Some(hl) = highlights.get(ix) else {
            continue;
        };
        let quote = hl.quote.replace('\r', " ").replace('\n', " ").trim().to_string();
        let note = hl.note.replace('\r', " ").replace('\n', " ").trim().to_string();
        if quote.is_empty() && note.is_empty() {
            continue;
        }
        if !quote.is_empty() {
            body.push_str(&format!("> {quote}\n\n"));
        }
        if !note.is_empty() {
            body.push_str(&format!("批注：{note}\n\n"));
        }
    }
    if body.is_empty() {
        return String::new();
    }
    format!("## 划词高亮与批注（未能原位标注）\n\n{body}---\n")
}

/// 批量导出结果：部分失败绝不静默当成功，必须给出成功数与首条失败明细。
fn summarize_quiet_import(
    ok: usize,
    failed: &[(String, String)],
    target_in: &str,
    multi: bool,
    last_ok: Option<&str>,
) -> std::result::Result<String, String> {
    let failed_count = failed.len();
    if ok == 0 {
        let detail = failed
            .first()
            .map(|(title, e)| format!("「{title}」：{e}"))
            .unwrap_or_else(|| "导出失败".into());
        return Err(detail);
    }
    if failed_count > 0 {
        let (first_title, first_err) = &failed[0];
        return Err(format!(
            "已导出 {ok} 篇，{failed_count} 篇失败（首条「{first_title}」：{first_err}）"
        ));
    }
    if multi {
        Ok(format!("已导出 {ok} 篇富文本文档到 Quiet：{target_in}"))
    } else {
        Ok(format!("已导出到 Quiet：{}", last_ok.unwrap_or_default()))
    }
}

/// 剪藏卡封面是宽横幅，但列表只拿到原比例缩略图；GPUI 的 Cover 在小尺寸下
/// 只画到图片顶部，竖版封面（顶部常是大段白底）就会看起来整块空白。
/// 这里给文章卡 512 缩略图预裁一条居中横幅，原图与其它尺寸保持不动。
fn article_card_cover(backend: &SharedBackend, id: &ItemId, px: u32, path: &PathBuf) -> PathBuf {
    if px != 512 {
        return path.clone();
    }
    let is_article_cover = backend
        .item(id)
        .map(|item| item.kind == ItemKind::Article && item.cover.is_some())
        .unwrap_or(false);
    if !is_article_cover {
        return path.clone();
    }
    const CARD_ASPECT: f32 = 2.5;
    let out = path.with_file_name(format!(
        "{}-card512.jpg",
        path.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "cover".into())
    ));
    if out.is_file() {
        return out;
    }
    let Ok(image) = image::open(path) else {
        return path.clone();
    };
    let (w, h) = (image.width(), image.height());
    let Some((top, band_h)) = cover_band(w, h, CARD_ASPECT) else {
        return path.clone();
    };
    let cropped = image.crop_imm(0, top, w, band_h);
    match cropped.save(&out) {
        Ok(()) => out,
        Err(err) => {
            eprintln!("裁剪封面缩略图失败：{err}");
            path.clone()
        }
    }
}

pub struct Bg {
    tx: Sender<Job>,
    pub rx: async_channel::Receiver<Msg>,
    /// 有新 `Msg` 时收到一次轻量唤醒（容量 1，自动合并）；UI 常驻监听它来重绘。
    pub wake_rx: async_channel::Receiver<()>,
    pub pending: Arc<AtomicUsize>,
    pub shared_backend: Arc<Mutex<Option<SharedBackend>>>,
    pub root: Option<PathBuf>,
}

impl Bg {
    pub fn start() -> Self {
        let (job_tx, job_rx) = std::sync::mpsc::channel::<Job>();
        let (msg_tx, msg_rx) = async_channel::unbounded::<Msg>();
        let (wake_tx, wake_rx) = async_channel::bounded::<()>(1);
        let msg_tx = MsgSink {
            msgs: msg_tx,
            wake: wake_tx,
        };
        let pending = Arc::new(AtomicUsize::new(0));
        let pending2 = pending.clone();
        let shared_backend: Arc<Mutex<Option<SharedBackend>>> = Arc::new(Mutex::new(None));
        let shared2 = shared_backend.clone();
        thread::Builder::new()
            .name("fullfold-bg".into())
            .spawn(move || {
                let mut worker = Worker {
                    backend: None,
                    shared: shared2,
                    tx: msg_tx,
                };
                while let Ok(job) = job_rx.recv() {
                    worker.run(job);
                    pending2.fetch_sub(1, Ordering::Relaxed);
                }
            })
            .expect("启动后台线程失败");
        Self {
            tx: job_tx,
            rx: msg_rx,
            wake_rx,
            pending,
            shared_backend,
            root: None,
        }
    }

    pub fn send(&self, job: Job) {
        self.pending.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(job);
    }

    /// 后台线程（如本地桥转发线程）用的任务发送端；保持 pending 计数一致。
    pub fn forwarder(&self) -> (Sender<Job>, Arc<AtomicUsize>) {
        (self.tx.clone(), self.pending.clone())
    }

    pub fn busy(&self) -> bool {
        self.pending.load(Ordering::Relaxed) > 0
    }

    /// 接收端还有没被 UI 消费的消息：帧回路据此继续出帧，避免「后台已发完、
    /// busy 归零、消息却仍躺在通道里」的 TOCTOU 停帧窗口。
    pub fn has_pending_msgs(&self) -> bool {
        !self.rx.is_empty()
    }
}

/// 核心库错误 → 桥可映射的失败类别（422 非视频 / 500 其他）。
fn video_capture_error(error: CoreError) -> fullfold_bridge::VideoCaptureError {
    match error {
        // 目标文章不在了：协议 v3 要求 404 article_not_found，扩展据此提示并丢弃该次上传。
        CoreError::NotFound(detail) => {
            fullfold_bridge::VideoCaptureError::ArticleNotFound(detail)
        }
        CoreError::Unsupported(detail) => {
            fullfold_bridge::VideoCaptureError::NotVideo(detail)
        }
        other => fullfold_bridge::VideoCaptureError::Internal(err(other)),
    }
}

fn open_url_external(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).status().map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .status()
            .map(|_| ())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Command::new("xdg-open").arg(url).status().map(|_| ())
    }
}

fn open_path_external(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).status().map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .status()
            .map(|_| ())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Command::new("xdg-open").arg(path).status().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::Fullfold;
    use std::sync::Arc;

    #[test]
    fn summary_never_hides_partial_failures() {
        // 全部成功
        let ok = summarize_quiet_import(3, &[], "inbox", true, Some("inbox/a.xml")).unwrap();
        assert_eq!(ok, "已导出 3 篇富文本文档到 Quiet：inbox");

        // 部分失败：不能静默当成功
        let err = summarize_quiet_import(
            2,
            &[("失败的篇".to_string(), "not_found: [[x]]".to_string())],
            "inbox",
            true,
            Some("inbox/b.xml"),
        )
        .unwrap_err();
        assert!(err.contains("已导出 2 篇，1 篇失败"), "{err}");
        assert!(err.contains("首条「失败的篇」：not_found"), "{err}");

        // 全失败：直接给出原因
        let err = summarize_quiet_import(
            0,
            &[("甲".to_string(), "坏了".to_string())],
            "inbox",
            true,
            None,
        )
        .unwrap_err();
        assert_eq!(err, "「甲」：坏了");

        // 单篇成功回显真实路径
        let ok = summarize_quiet_import(1, &[], "inbox", false, Some("inbox/标题.xml")).unwrap();
        assert_eq!(ok, "已导出到 Quiet：inbox/标题.xml");
    }

    #[test]
    fn tall_covers_crop_to_a_center_band() {
        // 1080×1440 竖版封面裁成 2.5:1 横幅：保留中间内容，不取顶部白边。
        assert_eq!(cover_band(1080, 1440, 2.5), Some((504, 432)));
        // 比卡片更宽的封面不需要裁；16:9 在 2.5:1 卡里仍要上下各裁一点。
        assert_eq!(cover_band(1920, 700, 2.5), None);
        assert_eq!(cover_band(1920, 1080, 2.5), Some((156, 768)));
        // 极小图不能裁出 0 高度。
        assert_eq!(cover_band(10, 4, 2.5), None);
    }

    #[test]
    fn wake_signal_tracks_unread_messages() {
        let bg = Bg::start();
        // 未打开库时查询会立刻回一条错误消息，不需要任何磁盘图库。
        bg.send(Job::Counts(None));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if bg.has_pending_msgs() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "两秒内应收到后台消息"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // 每条消息都必须伴随唤醒信号；有界(1) 通道会合并重复信号。
        let wake = bg.wake_rx.try_recv();
        assert!(wake.is_ok(), "收到 Msg 后必须唤醒 UI");
        while bg.rx.try_recv().is_ok() {}
        assert!(!bg.has_pending_msgs(), "消费完消息后应回到空闲");
    }

    #[test]
    fn quiet_import_reports_missing_items_without_touching_quiet() {
        // 只喂读不到的条目：不会调用 quiet CLI，也不会碰任何真实 Quiet 库。
        let base = std::env::temp_dir().join(format!(
            "fullfold_bg_quiet_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let backend: SharedBackend = Arc::new(Fullfold::open(&base).unwrap());
        let err = quiet_import(
            &backend,
            std::path::Path::new("quiet-not-a-real-binary"),
            &["item-does-not-exist".to_string()],
            "inbox",
            None,
            true,
            false,
            None,
        )
        .unwrap_err();
        assert!(err.contains("item-does-not-exist"), "{err}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
        assert!(!base.exists(), "临时图库应被清掉：{}", base.display());
    }
    fn write_mock_quiet(base: &std::path::Path, old: bool) -> (std::path::PathBuf, std::path::PathBuf) {
        let calls = base.join("calls.log");
        let py = base.join("mock_quiet.py");
        let blocks = r##"[{"ref":"#2~aa11","text":"第一段有 黄色 与 绿色 高亮。"},{"ref":"#3~bb22","text":"第二段有 蓝色 和 粉色，以及 黄色 重复。"}]"##;
        let script = format!(
            r#"import sys, os, json, re, pathlib
state = pathlib.Path(r'{base}')
args = sys.argv[1:]
if '--library' in args:
    i = args.index('--library'); args = args[:i] + args[i+2:]
cmd = args[0]
if cmd == 'import':
    src = pathlib.Path(args[1]); target = args[args.index('--in') + 1]
    xml = src.read_text(encoding='utf-8')
    title = re.search(r'<title>(.*?)</title>', xml).group(1)
    dest = state / 'docs' / target
    dest.mkdir(parents=True, exist_ok=True)
    (dest / (title + '.xml')).write_text(xml, encoding='utf-8')
    print(json.dumps({{'changes': [{{'path': f'{{target}}/{{title}}.xml'}}]}}))
elif cmd == 'blocks':
    print(json.dumps({{'blocks': {blocks}}}))
elif cmd == 'comment':
    with open(state / 'calls.log', 'a', encoding='utf-8') as f:
        f.write('\t'.join(args) + '\n')
    {comment_fail}
elif cmd == 'insert':
    (state / 'summary.md').write_text(sys.stdin.read(), encoding='utf-8')
else:
    print('unexpected ' + cmd, file=sys.stderr); sys.exit(2)
"#,
            base = base.display().to_string().replace('\\', "\\\\"),
            blocks = blocks,
            comment_fail = if old { "print('error[usage]: unknown command \"comment\"', file=sys.stderr); sys.exit(1)" } else { "pass" },
        );
        std::fs::write(&py, script).unwrap();
        let cmd_path = base.join("quiet.cmd");
        std::fs::write(&cmd_path, format!("@echo off\r\npython \"{}\" %*\r\n", py.display())).unwrap();
        (cmd_path, calls)
    }

    fn mock_article(backend: &SharedBackend, markdown: &str) -> ItemId {
        use fullfold_core::{CaptureArticle, CaptureKind, CapturePayload, CaptureSource};
        let payload = CapturePayload {
            kind: CaptureKind::Article,
            source: CaptureSource { url: "https://example.com/hl".into(), title: "高亮集成".into(), ..Default::default() },
            article: Some(CaptureArticle { markdown: markdown.into(), html: "<p>x</p>".into(), ..Default::default() }),
            ..Default::default()
        };
        backend.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone()
    }

    #[test]
    fn mock_new_quiet_gets_inline_highlights_and_native_comments() {
        let base = std::env::temp_dir().join(format!("ff-mock-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "第一段有 **黄色** 与 绿色 高亮。\n\n第二段有 蓝色 和 粉色，以及 黄色 重复。\n";
        let id = mock_article(&backend, md);
        let mut hls = Vec::new();
        for (n, (quote, color, note)) in [
            ("黄色", "yellow", "黄批注"),
            ("绿色", "green", ""),
            ("蓝色", "blue", "蓝批注"),
            ("粉色", "pink", "粉批注"),
        ].iter().enumerate() {
            let start = md.find(quote).unwrap();
            hls.push(crate::api::Highlight {
                id: format!("hl{n}"), start, end: start + quote.len(),
                quote: quote.to_string(), color: color.to_string(), note: note.to_string(), created_at: 1,
            });
        }
        let start = md.rfind("黄色").unwrap();
        hls.push(crate::api::Highlight { id: "hl5".into(), start, end: start + 6, quote: "黄色".into(), color: "yellow".into(), note: "黄二".into(), created_at: 2 });
        backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();

        let (bin, calls) = write_mock_quiet(&base, false);
        let msg = quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base)).unwrap();
        assert!(msg.contains("已导出"), "{msg}");
        let xml = std::fs::read_to_string(base.join("docs/inbox/高亮集成.xml")).unwrap();
        assert!(xml.contains("background-color=\"light-yellow\""), "{xml}");
        assert!(xml.contains("background-color=\"light-green\""), "{xml}");
        assert!(xml.contains("background-color=\"light-blue\""), "{xml}");
        assert!(xml.contains("background-color=\"light-red\""), "{xml}");
        assert!(!xml.contains("划词高亮与批注"), "{xml}");
        let log = std::fs::read_to_string(&calls).unwrap();
        assert_eq!(log.lines().count(), 4, "纯高亮不应调用 comment：{log}");
        assert!(log.contains("黄批注"), "{log}");
        assert!(log.contains("--occurrence\t2"), "同词第二次要带 occurrence=2：{log}");
        assert!(!base.join("summary.md").exists(), "全部挂上时不应写文首汇总");

        // 关闭「包含高亮批注」：正文零 span、零 comment、零汇总。
        let _ = std::fs::remove_file(&calls);
        let _ = std::fs::remove_file(base.join("summary.md"));
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, false, false, Some(&base)).unwrap();
        let xml = std::fs::read_to_string(base.join("docs/inbox/高亮集成.xml")).unwrap();
        assert!(!xml.contains("background-color="), "关开关后不应有高亮：{xml}");
        assert!(!calls.exists(), "关开关后不应调用 comment");
        assert!(!base.join("summary.md").exists(), "关开关后不应写汇总");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mock_old_quiet_keeps_highlights_and_falls_back_summary() {
        let base = std::env::temp_dir().join(format!("ff-mock-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "第一段有 黄色 高亮。\n\n第二段有 粉色 高亮。\n";
        let id = mock_article(&backend, md);
        let mut hls = Vec::new();
        for (n, (quote, color, note)) in [("黄色", "yellow", "旧版批注"), ("粉色", "pink", "")].iter().enumerate() {
            let start = md.find(quote).unwrap();
            hls.push(crate::api::Highlight { id: format!("hl{n}"), start, end: start + quote.len(), quote: (*quote).into(), color: (*color).into(), note: (*note).into(), created_at: 1 });
        }
        backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();

        let (bin, calls) = write_mock_quiet(&base, true);
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base)).unwrap();
        let xml = std::fs::read_to_string(base.join("docs/inbox/高亮集成.xml")).unwrap();
        assert!(xml.contains("background-color=\"light-yellow\""), "{xml}");
        assert!(xml.contains("background-color=\"light-red\""), "{xml}");
        assert!(std::fs::read_to_string(&calls).unwrap().contains("旧版批注"));
        let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
        assert!(summary.contains("黄色"), "{summary}");
        assert!(summary.contains("旧版批注"), "{summary}");
        assert!(!summary.contains("粉色"), "纯高亮已原位落色，不应再进汇总：{summary}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mock_unplaceable_quote_only_falls_back_itself() {
        let base = std::env::temp_dir().join(format!("ff-mock-cross-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let backend: SharedBackend = Arc::new(Fullfold::open(&base.join("clip")).unwrap());
        let md = "第一段有 黄色 高亮。\n\n跨段落引文 在这里。\n";
        let id = mock_article(&backend, md);
        let mut hls = Vec::new();
        for (n, (quote, color, note)) in [("黄色", "yellow", "能挂上"), ("跨段落引文", "blue", "挂不上")].iter().enumerate() {
            let start = md.find(quote).unwrap();
            hls.push(crate::api::Highlight { id: format!("hl{n}"), start, end: start + quote.len(), quote: (*quote).into(), color: (*color).into(), note: (*note).into(), created_at: 1 });
        }
        backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();
        let (bin, calls) = write_mock_quiet(&base, false);
        quiet_import(&backend, &bin, std::slice::from_ref(&id), "inbox", None, true, false, Some(&base)).unwrap();
        let log = std::fs::read_to_string(&calls).unwrap();
        assert!(log.contains("能挂上"), "{log}");
        assert!(!log.contains("挂不上"), "定位不到的词不应硬挂：{log}");
        let summary = std::fs::read_to_string(base.join("summary.md")).unwrap();
        assert!(summary.contains("跨段落引文"), "{summary}");
        assert!(summary.contains("挂不上"), "{summary}");
        assert!(!summary.contains("能挂上"), "已挂上的不应重复进汇总：{summary}");
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }

}

