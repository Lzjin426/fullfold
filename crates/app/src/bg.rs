//! 后台线程：所有 backend 调用（含库打开、原图导出、Finder 定位、系统打开）都走这里，UI 只收发消息。

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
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
    },
    /// 本地桥捕获：落库（去重 + status=inbox），结果回填桥的 reply 通道。
    SaveCapture {
        payload: CapturePayload,
        reply: std::sync::mpsc::SyncSender<std::result::Result<CaptureReport, String>>,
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

struct Worker {
    backend: Option<SharedBackend>,
    shared: Arc<Mutex<Option<SharedBackend>>>,
    tx: Sender<Msg>,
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
                    Some(b) => b.thumbnail(&id, px).map_err(err),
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
                                        let snap = doc.html_path.is_file().then_some(doc.html_path);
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
            } => {
                let result = match &self.backend {
                    Some(b) => {
                        let mut last_path = String::new();
                        let mut count = 0usize;
                        let mut first_err: Option<String> = None;
                        let multi = ids.len() > 1;
                        for (idx, id) in ids.iter().enumerate() {
                            match b.export_quiet_markdown(id, include_highlights) {
                                Ok(exp) => {
                                    let title = if !multi {
                                        title_override
                                            .as_deref()
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                            .unwrap_or(&exp.title)
                                            .to_string()
                                    } else {
                                        exp.title.clone()
                                    };
                                    let should_open = open_after && idx + 1 == ids.len();
                                    match quiet_cli::export_rich_doc(
                                        &bin,
                                        &title,
                                        &exp.markdown,
                                        &target_in,
                                        should_open,
                                    ) {
                                        Ok(p) => {
                                            last_path = p;
                                            count += 1;
                                        }
                                        Err(e) => {
                                            if first_err.is_none() {
                                                first_err = Some(e);
                                            }
                                        }
                                    }
                                }
                                Err(e) => {
                                    if first_err.is_none() {
                                        first_err = Some(err(e));
                                    }
                                }
                            }
                        }
                        if count == 0 {
                            Err(first_err.unwrap_or_else(|| "导出失败".into()))
                        } else if multi {
                            Ok(format!("已导出 {count} 篇富文本文档到 Quiet：{target_in}"))
                        } else {
                            Ok(format!("已导出到 Quiet：{last_path}"))
                        }
                    }
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::QuietCliDone(result));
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

pub struct Bg {
    tx: Sender<Job>,
    pub rx: Receiver<Msg>,
    pub pending: Arc<AtomicUsize>,
    pub shared_backend: Arc<Mutex<Option<SharedBackend>>>,
    pub root: Option<PathBuf>,
}

impl Bg {
    pub fn start() -> Self {
        let (job_tx, job_rx) = std::sync::mpsc::channel::<Job>();
        let (msg_tx, msg_rx) = std::sync::mpsc::channel::<Msg>();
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
