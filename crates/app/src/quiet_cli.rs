//! Quiet.md CLI 集成：自动发现本机 `quiet` 可执行文件、列举库与多级文件夹树、
//! 新建子文件夹，并通过 `quiet new --kind doc --md -` 直接导入为 Quiet 富文本文档（`.xml` + `.assets/`）。

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 暂存目录序号：同一时钟刻度内多次导出也不会撞目录。
static STAGE_SEQ: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietLibrary {
    pub name: String,
    pub path: String,
    pub is_default: bool,
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietFolder {
    /// Quiet 路径，例如 `doc/00-inbox/子目录`。
    pub path: String,
    /// 显示名（末段目录名）。
    pub title: String,
    /// 相对库根的深度（0 = 顶层子文件夹）。
    pub depth: usize,
}

/// 探测本机 `quiet` CLI 路径。
pub fn find_quiet_bin() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path_var) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        let exe = if cfg!(windows) { "quiet.exe" } else { "quiet" };
        for dir in path_var.split(sep) {
            if !dir.is_empty() {
                candidates.push(PathBuf::from(dir).join(exe));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(PathBuf::from(home).join(".local/bin/quiet"));
        }
        candidates.push(PathBuf::from("/Applications/Quiet.app/Contents/MacOS/quiet"));
        candidates.push(PathBuf::from("/opt/homebrew/bin/quiet"));
        candidates.push(PathBuf::from("/usr/local/bin/quiet"));
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(PathBuf::from(home).join(".local/bin/quiet"));
        }
    }
    // Windows 安装包不会把 quiet.exe 加进 PATH，按安装位置兜底。
    #[cfg(target_os = "windows")]
    {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            roots.push(PathBuf::from(&local).join("Programs"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            roots.push(PathBuf::from(&pf));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles(x86)") {
            roots.push(PathBuf::from(&pf));
        }
        for root in roots {
            for sub in ["quiet.md", "Quiet", "quiet"] {
                candidates.push(root.join(sub).join("quiet.exe"));
            }
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// 列出 Quiet 当前打开的全部顶层库。
pub fn list_libraries(bin: &Path) -> Result<Vec<QuietLibrary>, String> {
    let out = run_quiet(bin, &["folders", "--json"], None)?;
    parse_libraries_json(&out)
}

/// 列出指定库下的全部多级文件夹（不含库根本身；调用方会把库根作为第一项展示）。
pub fn list_folders(bin: &Path, library_name: &str) -> Result<Vec<QuietFolder>, String> {
    let out = run_quiet(
        bin,
        &["ls", library_name, "-r", "--kind", "folder", "--json"],
        None,
    )?;
    parse_folders_json(&out, library_name)
}

/// 在指定库/父目录下新建子文件夹，返回新建后的 Quiet 路径。
pub fn create_folder(bin: &Path, parent_in: &str, name: &str) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err("文件夹名不能为空".to_string());
    }
    let out = run_quiet(bin, &["mkdir", clean, "--in", parent_in, "--json"], None)?;
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) {
        if let Some(p) = v.get("path").and_then(|x| x.as_str()) {
            return Ok(p.to_string());
        }
    }
    Ok(format!("{parent_in}/{clean}"))
}

/// 通过 `quiet new <title> --kind doc --in <target_in> --md - [--open] --json`
/// 直接把 Markdown（含本地绝对路径图片）导入为 Quiet 富文本文档（`.xml`）。
pub fn export_rich_doc(
    bin: &Path,
    title: &str,
    markdown: &str,
    target_in: &str,
    open_after: bool,
) -> Result<String, String> {
    export_rich_doc_impl(bin, None, title, markdown, target_in, open_after)
}

fn export_rich_doc_impl(
    bin: &Path,
    library_override: Option<&Path>,
    title: &str,
    markdown: &str,
    target_in: &str,
    open_after: bool,
) -> Result<String, String> {
    let clean_title = sanitize_quiet_title(title);
    let (staged_md, _stage_guard) = stage_images_for_quiet(markdown);
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library_override {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "new".to_string(),
        clean_title.clone(),
        "--kind".to_string(),
        "doc".to_string(),
        "--in".to_string(),
        target_in.to_string(),
        "--md".to_string(),
        "-".to_string(),
        "--json".to_string(),
    ]);
    if open_after {
        args.push("--open".to_string());
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &arg_refs, Some(staged_md.as_bytes()))?;
    if let Some(path) = extract_created_path(&out) {
        return Ok(path);
    }
    Ok(format!("{target_in}/{clean_title}.xml"))
}

/// 打开指定文档（`quiet open DOC`）：批量导出时最后一篇失败，用它回退打开上一篇成功的。
pub fn open_doc(bin: &Path, path: &str, library: Option<&Path>) -> Result<(), String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.push("open".to_string());
    args.push(path.to_string());
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet(bin, &arg_refs, None).map(|_| ())
}

/// Quiet 图库扫描根：优先设置里手动指定的库路径，其次 `quiet folders --json` 里
/// 设置选中的库，最后默认库。`Ok(None)` 表示没有可用库（入口隐藏）；
/// 手动路径明确但不可用时返回 `Err`，让界面给出可修复的提示。
pub fn locate_gallery_root(
    bin: Option<&Path>,
    saved: Option<&Path>,
    prefer_name: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    if let Some(path) = saved {
        if path.is_dir() {
            return Ok(Some(path.to_path_buf()));
        }
        return Err(format!(
            "设置的 Quiet 库路径不存在：{}（可在 设置 → 连接 → Quiet 图库 里修改或清空）",
            path.display()
        ));
    }
    let Some(bin) = bin else {
        return Ok(None);
    };
    let libs = match list_libraries(bin) {
        Ok(libs) => libs,
        // CLI 存在但列库失败（升级中/权限等）按「暂无可用库」处理，不打扰界面。
        Err(_) => return Ok(None),
    };
    let usable = |l: &QuietLibrary| l.available && Path::new(&l.path).is_dir();
    let chosen = prefer_name
        .and_then(|name| libs.iter().find(|l| l.name == name && usable(l)))
        .or_else(|| libs.iter().find(|l| l.is_default && usable(l)))
        .or_else(|| libs.iter().find(|l| usable(l)));
    Ok(chosen.map(|l| PathBuf::from(&l.path)))
}

/// 解析 Quiet 的 JSON 输出：兼容多行、前后夹日志/空行的情况。
fn parse_quiet_json(out: &str) -> Option<serde_json::Value> {
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return Some(value);
    }
    // 逐行找 JSON 起始行，再把剩余部分整体解析（pretty-print 跨行）。
    for (offset, _) in trimmed.match_indices('{') {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&trimmed[offset..]) {
            return Some(value);
        }
    }
    None
}

/// 导入 DocxXML 文档（`quiet import FILE.xml --in FOLDER`），返回 Quiet 路径。
pub fn import_docxml(
    bin: &Path,
    library: Option<&Path>,
    xml_path: &Path,
    target_in: &str,
    open_after: bool,
) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "import".to_string(),
        xml_path.to_string_lossy().into_owned(),
        "--in".to_string(),
        target_in.to_string(),
        "--json".to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    let mut made = None;
    if let Some(v) = parse_quiet_json(&out) {
        if let Some(changes) = v.get("changes").and_then(|c| c.as_array()) {
            made = changes
                .iter()
                .find_map(|c| c.get("path").and_then(|p| p.as_str()))
                .map(str::to_string);
        }
    }
    let path = made.unwrap_or_else(|| format!("{target_in}/{}", xml_path.file_stem().and_then(|s| s.to_str()).unwrap_or("未命名")));
    if open_after {
        let _ = open_doc(bin, &path, library);
    }
    Ok(path)
}

/// Quiet 块（`blocks --json` 的 ref 与纯文本），用于把批注锚到精确词句。
#[derive(Debug, Clone)]
pub struct QuietBlock {
    pub reference: String,
    pub text: String,
    /// 最外层块的 ref；嵌套在引用块里的元信息用它把汇总插到整块之后。
    pub root: String,
    /// 缩进深度，0 为顶层块。
    pub depth: usize,
    /// Quiet 块类型（`text` / `quote` / `h1` / …）；旧输出缺省为空。
    #[cfg_attr(not(test), allow(dead_code))]
    pub kind: String,
    /// 引用块根节点：只能整块批注，不能带 `--quote`。
    #[cfg_attr(not(test), allow(dead_code))]
    pub is_quote_root: bool,
}

pub fn list_blocks(bin: &Path, doc: &str, library: Option<&Path>) -> Result<Vec<QuietBlock>, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend(["blocks".to_string(), doc.to_string(), "--json".to_string()]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    let v = parse_quiet_json(&out).ok_or_else(|| format!("解析 Quiet blocks 失败：{out}"))?;
    let mut blocks = Vec::new();
    if let Some(list) = v.get("blocks").and_then(|b| b.as_array()) {
        let mut root = String::new();
        for b in list {
            let (Some(reference), Some(text)) = (
                b.get("ref").and_then(|r| r.as_str()),
                b.get("text").and_then(|t| t.as_str()),
            ) else {
                continue;
            };
            let depth = b.get("depth").and_then(|d| d.as_u64()).unwrap_or(0) as usize;
            let kind = b
                .get("kind")
                .and_then(|k| k.as_str())
                .unwrap_or("")
                .to_string();
            if depth == 0 || root.is_empty() {
                root = reference.to_string();
            }
            blocks.push(QuietBlock {
                reference: reference.to_string(),
                text: text.to_string(),
                root: root.clone(),
                depth,
                is_quote_root: depth == 0 && kind == "quote",
                kind,
            });
            if let Some(children) = b.get("children").and_then(|c| c.as_array()) {
                // 兼容带 children 的旧/新输出：子块沿用当前顶层 root。
                for child in children {
                    if let (Some(reference), Some(text)) = (
                        child.get("ref").and_then(|r| r.as_str()),
                        child.get("text").and_then(|t| t.as_str()),
                    ) {
                        blocks.push(QuietBlock {
                            reference: reference.to_string(),
                            text: text.to_string(),
                            root: root.clone(),
                            depth: 1,
                            kind: child
                                .get("kind")
                                .and_then(|k| k.as_str())
                                .unwrap_or("")
                                .to_string(),
                            is_quote_root: false,
                        });
                    }
                }
            }
        }
    }
    Ok(blocks)
}

/// 在原位词句上挂一条 Quiet 原生批注，返回提交后的新 rev（取不到时为空串）。
#[allow(clippy::too_many_arguments)]
pub fn add_comment(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
    block_ref: &str,
    note: &str,
    quote: &str,
    occurrence: usize,
    author: &str,
) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "comment".to_string(),
        format!("{doc}#{}", block_ref.trim_start_matches('#')),
        note.to_string(),
        "--quote".to_string(),
        quote.to_string(),
        "--occurrence".to_string(),
        occurrence.to_string(),
        "--author".to_string(),
        author.to_string(),
        // 不带 --json 时真 CLI 只打人类文本，rev 解析不到、指针不会推进。
        "--json".to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet(bin, &refs, None).map(|out| parse_new_rev(&out))
}

/// 在引用块根节点上挂整块批注（不带 `--quote` / `--occurrence`），返回新 rev。
///
/// Quiet 0.2.5 起，引用块根只能整块批注；带 `--quote` 会返回 `bad_args`。
pub fn add_block_comment(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
    block_ref: &str,
    note: &str,
    author: &str,
) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "comment".to_string(),
        format!("{doc}#{}", block_ref.trim_start_matches('#')),
        note.to_string(),
        "--author".to_string(),
        author.to_string(),
        "--json".to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet(bin, &refs, None).map(|out| parse_new_rev(&out))
}

/// 把兜底汇总插到元信息之后（`--before`）；没有锚点时放在文末，返回新 rev。
pub fn insert_summary(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
    before: Option<&str>,
    markdown: &str,
) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.push("insert".to_string());
    args.push(doc.to_string());
    if let Some(reference) = before {
        args.push("--before".to_string());
        args.push(reference.to_string());
    } else {
        args.push("--end".to_string());
    }
    args.extend(["--md".to_string(), "-".to_string(), "--json".to_string()]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet(bin, &refs, Some(markdown.as_bytes())).map(|out| parse_new_rev(&out))
}

/// 是否旧版 Quiet（没有 comment 命令）。
pub fn comment_unsupported(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("unknown command") || lower.contains("no command") || lower.contains("不是有效")
}

/// Quiet CLI 失败的粗略分类：入口提示与错误文案据此区分。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuietErrorKind {
    /// 找不到可执行文件。
    NotInstalled,
    /// 旧版 CLI（没有 comment 命令）。
    OldVersion,
    /// 文档不存在（被删除或改名）。
    DocMissing,
    /// 调用超时。
    Timeout,
    /// 其它错误。
    Other,
}

pub fn classify_error(error: &str) -> QuietErrorKind {
    let lower = error.to_ascii_lowercase();
    if lower.contains("无法启动 quiet cli")
        || lower.contains("os error 2")
        || lower.contains("no such file")
    {
        QuietErrorKind::NotInstalled
    } else if lower.contains("超时") {
        QuietErrorKind::Timeout
    } else if lower.contains("no document")
        || lower.contains("no such document")
        || lower.contains("not_found")
    {
        QuietErrorKind::DocMissing
    } else if comment_unsupported(error) {
        QuietErrorKind::OldVersion
    } else {
        QuietErrorKind::Other
    }
}

/// `quiet info DOC --json` 的关键字段。
#[derive(Debug, Clone, Default)]
pub struct QuietDocInfo {
    pub rev: String,
    pub modified: String,
    pub title: String,
    pub size: u64,
}

/// 读取文档信息；文档缺失时错误可用 `classify_error` 识别。
pub fn info(bin: &Path, library: Option<&Path>, doc: &str) -> Result<QuietDocInfo, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend(["info".to_string(), doc.to_string(), "--json".to_string()]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    let v = parse_quiet_json(&out).ok_or_else(|| format!("解析 Quiet info 失败：{out}"))?;
    Ok(QuietDocInfo {
        rev: v
            .get("rev")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        modified: v
            .get("modified")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        title: v
            .get("title")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        size: v.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
    })
}

/// `quiet read DOC --as md`：读取 Quiet 当前正文（Markdown）。
pub fn read_markdown(bin: &Path, library: Option<&Path>, doc: &str) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "read".to_string(),
        doc.to_string(),
        "--as".to_string(),
        "md".to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet(bin, &refs, None)
}

/// 一条 Quiet 批注回复。
#[derive(Debug, Clone, Default)]
pub struct QuietCommentReply {
    pub author: String,
    pub at: String,
    pub text: String,
}

/// 一条 Quiet 原生批注；版本快照按它渲染批注清单。
#[derive(Debug, Clone, Default)]
pub struct QuietComment {
    pub id: String,
    pub status: String,
    pub quote: String,
    pub author: String,
    pub at: String,
    pub replies: Vec<QuietCommentReply>,
}

/// `quiet comments DOC --status all --json`。
pub fn list_comments(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
) -> Result<Vec<QuietComment>, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "comments".to_string(),
        doc.to_string(),
        "--status".to_string(),
        "all".to_string(),
        "--json".to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    let v = parse_quiet_json(&out).ok_or_else(|| format!("解析 Quiet comments 失败：{out}"))?;
    let mut comments = Vec::new();
    let Some(list) = v.get("comments").and_then(|c| c.as_array()) else {
        return Ok(comments);
    };
    for item in list {
        let mut replies = Vec::new();
        if let Some(list) = item.get("replies").and_then(|r| r.as_array()) {
            for reply in list {
                replies.push(QuietCommentReply {
                    author: reply
                        .get("author")
                        .and_then(|a| a.as_str())
                        .unwrap_or("")
                        .to_string(),
                    at: reply
                        .get("at")
                        .and_then(|a| a.as_str())
                        .unwrap_or("")
                        .to_string(),
                    text: reply
                        .get("text")
                        .and_then(|t| t.as_str())
                        .unwrap_or("")
                        .to_string(),
                });
            }
        }
        comments.push(QuietComment {
            id: item
                .get("id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            status: item
                .get("status")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            quote: item
                .get("quote")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            author: item
                .get("author")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            at: item
                .get("at")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            replies,
        });
    }
    Ok(comments)
}

/// 从 Quiet 命令输出里取提交后的新 rev（`changes[*].rev`）。
fn parse_new_rev(out: &str) -> String {
    let mut latest = String::new();
    for line in out.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        if let Some(changes) = v.get("changes").and_then(|c| c.as_array()) {
            for change in changes {
                if let Some(rev) = change.get("rev").and_then(|r| r.as_str()) {
                    if !rev.is_empty() {
                        latest = rev.to_string();
                    }
                }
            }
        }
    }
    latest
}

/// 是否「引用块根节点拒绝 `--quote`」的块级错误（Quiet 0.2.5+）。
///
/// 只能对该条引用块根改用不带 `--quote` 的整块批注重试；
/// 绝不能把它当成旧版 CLI 不支持 comment，否则整篇后续批注都会被降级。
pub fn quote_block_rejects_inline_quote(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("bad_args")
        && (lower.contains("takes comments as a whole") || lower.contains("leave out --quote"))
}

struct StagedImageDir(PathBuf);

impl Drop for StagedImageDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Quiet CLI 解析 `![alt](path)` 时遇到空格、括号等字符会截断路径导致图片无法复制到 `.assets/`。
/// 此处在调用 `quiet` 前把含高风险字符的本地图片临时硬链接（失败时复制）到干净的无空格目录，
/// 待 `quiet new` 同步复制完成后随 guard 自动清理。
fn stage_images_for_quiet(markdown: &str) -> (String, Option<StagedImageDir>) {
    let mut out_lines: Vec<String> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut stage_dir: Option<StagedImageDir> = None;
    let mut staged_map: HashMap<String, String> = HashMap::new();
    let mut seq = 0usize;

    for raw_line in markdown.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            out_lines.push(line.to_string());
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            out_lines.push(line.to_string());
            continue;
        }

        if let Some((alt, dest)) = parse_standalone_image_line(line) {
            if !is_remote_dest(dest) {
                // 链接目标里的括号可能已被编码成 %28/%29，落盘检查要能还原。
                let decoded = percent_decode_path(dest);
                let src_owned;
                let src_path = if Path::new(dest).is_file() {
                    Path::new(dest)
                } else {
                    src_owned = decoded;
                    Path::new(&src_owned)
                };
                if src_path.is_file() {
                    // Quiet 只复制 jpeg/jpg/png/gif/webp/bmp；其余格式转存成 PNG。
                    // 一律按解码后的真实文件判断扩展名（`pic(1).png` 不会因为编码看错）。
                    let convert = needs_png_conversion(src_path);
                    let src_text = src_path.to_string_lossy().to_string();
                    let encoded = src_path != Path::new(dest);
                    if needs_quiet_staging(dest)
                        || encoded
                        || needs_quiet_staging(&src_text)
                        || convert
                    {
                        if let Some(staged) = staged_map.get(dest) {
                            out_lines.push(format!("![{alt}]({staged})"));
                            continue;
                        }
                        if stage_dir.is_none() {
                            if let Some(dir) = create_clean_stage_dir() {
                                stage_dir = Some(StagedImageDir(dir));
                            }
                        }
                        if let Some(guard) = &stage_dir {
                            seq += 1;
                            let staged = if convert {
                                transcode_to_png(src_path, &guard.0, seq)
                            } else {
                                let target = guard.0.join(clean_staged_filename(seq, src_path));
                                std::fs::hard_link(src_path, &target)
                                    .or_else(|_| std::fs::copy(src_path, &target).map(|_| ()))
                                    .ok()
                                    .map(|_| target)
                            };
                            if let Some(target) = staged {
                                let staged_str = target.to_string_lossy().replace('\\', "/");
                                staged_map.insert(dest.to_string(), staged_str.clone());
                                out_lines.push(format!("![{alt}]({staged_str})"));
                                continue;
                            }
                            // 转存失败（如 .svg 无法解码）：保留原路径，不写会随 guard 删除的死临时路径。
                        }
                    }
                }
            }
        }
        out_lines.push(line.to_string());
    }

    let mut rewritten = out_lines.join("\n");
    if markdown.ends_with('\n') {
        rewritten.push('\n');
    }
    (rewritten, stage_dir)
}

fn parse_standalone_image_line(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("![")?;
    let bytes = rest.as_bytes();
    let mut i = 0;
    let mut depth = 1usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => i += 2,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    if depth != 0 || bytes.get(i + 1) != Some(&b'(') || !trimmed.ends_with(')') {
        return None;
    }
    let alt = &rest[..i];
    let inner = rest[i + 2..rest.len() - 1].trim();
    let dest = inner
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(inner)
        .trim();
    if dest.is_empty() {
        return None;
    }
    Some((alt, dest))
}

/// `%28` / `%29` / `%20` 还原成字符（只处理这三类，路径里其它 `%` 原样保留）。
fn percent_decode_path(dest: &str) -> String {
    if !dest.contains('%') {
        return dest.to_string();
    }
    let bytes = dest.as_bytes();
    let mut out = String::with_capacity(dest.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() + 1 {
            let hex = dest.get(i + 1..i + 3).unwrap_or("");
            let decoded = match hex {
                "28" => Some('('),
                "29" => Some(')'),
                "20" => Some(' '),
                "3C" => Some('<'),
                "3E" => Some('>'),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                i += 3;
                continue;
            }
        }
        let ch = dest[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_remote_dest(dest: &str) -> bool {
    let lower = dest.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:")
}

fn needs_quiet_staging(dest: &str) -> bool {
    if is_remote_dest(dest) {
        return false;
    }
    dest.chars().any(is_quiet_unsafe_path_char)
}

/// Quiet 只复制这些扩展名（`crates/cli/src/library.rs` 的 `picture_copy`）。
const QUIET_IMAGE_EXTS: &[&str] = &["jpeg", "jpg", "png", "gif", "webp", "bmp"];

pub(crate) fn needs_png_conversion(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    !ext.is_empty() && !QUIET_IMAGE_EXTS.contains(&ext.as_str())
}

/// 把 Quiet 不认的图片格式（.tiff/.ico/…）转成 PNG 放进暂存目录。
pub(crate) fn transcode_to_png(src: &Path, stage: &Path, seq: usize) -> Option<PathBuf> {
    let decoded = image::open(src).ok()?;
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("img")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect::<String>();
    let stem = stem.trim_matches('_');
    let stem = if stem.is_empty() { "img" } else { stem };
    let target = stage.join(format!("{seq:03}_{stem}.png"));
    decoded.save_with_format(&target, image::ImageFormat::Png).ok()?;
    Some(target)
}

/// 把 Quiet 不认的图片格式转成指定路径的 PNG（导出资产用，失败返回 false）。
pub(crate) fn transcode_to_png_named(src: &Path, dest: &Path) -> bool {
    let Ok(decoded) = image::open(src) else {
        return false;
    };
    decoded.save_with_format(dest, image::ImageFormat::Png).is_ok()
}


fn is_quiet_unsafe_path_char(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '(' | ')' | '<' | '>' | '"' | '\'' | '#' | '?')
}

/// Quiet 解析图片路径时遇到空格会截断，暂存目录必须整条路径无空格：
/// `%TEMP%` 是 `C:\\Users\\Alice Smith\\…` 时要回退到无空格目录。
fn create_clean_stage_dir() -> Option<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    create_stage_dir_in(stage_dir_bases(), nanos)
}

/// 候选暂存根目录，按优先级排列；含空格/括号的一律不可用。
///
/// 不写死任何本机路径：先看 `FULLFOLD_STAGE_DIR` 显式覆盖，再试系统临时目录，
/// 最后退回各平台通用的无空格系统目录（Windows 用 ProgramData / SystemRoot\Temp /
/// LOCALAPPDATA，Unix 用 /tmp 与 `$HOME/.cache`）。候选是否真的可用由
/// `create_stage_dir_in` 逐个过滤（不可写或含空格就跳过）。
fn stage_dir_bases() -> Vec<PathBuf> {
    let mut bases: Vec<PathBuf> = Vec::new();
    if let Some(custom) = std::env::var_os("FULLFOLD_STAGE_DIR") {
        bases.push(PathBuf::from(custom));
    }
    let env_temp = std::env::temp_dir();
    if !has_unsafe_chars(&env_temp) {
        bases.push(env_temp);
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(program_data) = std::env::var_os("ProgramData") {
            bases.push(PathBuf::from(program_data).join("fullfold-stage"));
        }
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            bases.push(PathBuf::from(system_root).join("Temp").join("fullfold-stage"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            bases.push(PathBuf::from(local).join("fullfold").join("stage"));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        bases.push(PathBuf::from("/tmp"));
        if let Some(home) = std::env::var_os("HOME") {
            bases.push(PathBuf::from(home).join(".cache/fullfold/stage"));
        }
    }
    bases
}

fn create_stage_dir_in(bases: Vec<PathBuf>, nanos: u128) -> Option<PathBuf> {
    // 同一时钟刻度内多次调用也要拿到不同目录。
    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    for base in bases {
        if has_unsafe_chars(&base) || std::fs::create_dir_all(&base).is_err() {
            continue;
        }
        for attempt in 0..8u32 {
            let dir = base.join(format!(
                "fullfold_qstage_{}_{}_{}_{}",
                std::process::id(),
                nanos,
                seq,
                attempt
            ));
            if std::fs::create_dir_all(&dir).is_ok() {
                return Some(dir);
            }
        }
    }
    None
}

fn has_unsafe_chars(path: &Path) -> bool {
    path.to_string_lossy().chars().any(is_quiet_unsafe_path_char)
}

fn clean_staged_filename(seq: usize, path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("img")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect::<String>();
    let stem = stem.trim_matches('_');
    let stem = if stem.is_empty() { "img" } else { stem };
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(10)
        .collect::<String>();
    if ext.is_empty() {
        format!("{seq:03}_{stem}")
    } else {
        format!("{seq:03}_{stem}.{ext}")
    }
}

fn opening_fence(line: &str) -> Option<(char, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    // 列表里缩进 >= 4 空格的围栏代码块也要认出来。
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let ch = *bytes.get(i)? as char;
    if ch != '`' && ch != '~' {
        return None;
    }
    let mut count = 0;
    while i + count < bytes.len() && bytes[i + count] as char == ch {
        count += 1;
    }
    if count < 3 || (ch == '`' && line[i + count..].contains('`')) {
        return None;
    }
    Some((ch, count))
}

fn is_closing_fence(line: &str, ch: char, min_len: usize) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let mut count = 0;
    while i + count < bytes.len() && bytes[i + count] as char == ch {
        count += 1;
    }
    count >= min_len && line[i + count..].trim().is_empty()
}

/// 只清理换行与控制字符：Quiet 自己会把 `/ : * ? " < > |` 映射成全角文件名，
/// 提前抹掉可读标点只会让标题变难认。
pub(crate) fn sanitize_quiet_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated = truncate_graphemes(&collapsed, 80);
    let trimmed = truncated.trim();
    if trimmed.is_empty() {
        "未命名剪藏".to_string()
    } else {
        trimmed.to_string()
    }
}

/// 按字符截断；没超长就原样返回，超长时只在实际切口处做安全回退，
/// 不切碎 ZWJ Emoji、肤色/变体修饰、组合音标与国旗（Regional Indicator 必须成对）。
fn truncate_graphemes(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    let mut keep = max_chars;
    while keep > 0 && is_grapheme_modifier(chars[keep - 1]) {
        keep -= 1;
    }
    let mut flags = 0usize;
    let mut idx = keep;
    while idx > 0 && is_regional_indicator(chars[idx - 1]) {
        flags += 1;
        idx -= 1;
    }
    if flags % 2 == 1 {
        keep -= 1;
    }
    chars[..keep].iter().collect()
}

/// 不能作为截断末字符的修饰符：ZWJ、变体选择符、肤色、标签字符、组合音标。
fn is_grapheme_modifier(ch: char) -> bool {
    let code = ch as u32;
    ch == '\u{200d}'
        || matches!(code, 0xfe00..=0xfe0f | 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f | 0x0300..=0x036f)
}

fn is_regional_indicator(ch: char) -> bool {
    matches!(ch as u32, 0x1f1e6..=0x1f1ff)
}

fn run_quiet(bin: &Path, args: &[&str], stdin_data: Option<&[u8]>) -> Result<String, String> {
    run_quiet_timeout(bin, args, stdin_data, std::time::Duration::from_secs(30))
}

fn read_pipe(mut pipe: impl std::io::Read) -> Vec<u8> {
    let mut buf = Vec::new();
    let _ = pipe.read_to_end(&mut buf);
    buf
}

/// 带超时执行；边等边读 stdout/stderr，避免大输出把管道写满后互等。
fn run_quiet_timeout(
    bin: &Path,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    timeout: std::time::Duration,
) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("无法启动 quiet CLI（{}）：{e}", bin.display()))?;
    // 子进程可能提前退出（如参数非法），这时写 stdin 会 BrokenPipe：
    // 不能把 stderr 里的 JSON 报错吞掉，先记下写入错误，等拿到输出再决定。
    let mut write_err: Option<String> = None;
    if let Some(data) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            if let Err(e) = stdin.write_all(data) {
                if e.kind() != std::io::ErrorKind::BrokenPipe {
                    write_err = Some(format!("向 quiet CLI 写入内容失败：{e}"));
                }
            }
        }
    }
    let out_thread = child
        .stdout
        .take()
        .map(|pipe| std::thread::spawn(move || read_pipe(pipe)));
    let err_thread = child
        .stderr
        .take()
        .map(|pipe| std::thread::spawn(move || read_pipe(pipe)));
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("Quiet CLI 超时（{}s 未返回）", timeout.as_secs()));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => return Err(format!("等待 quiet CLI 结束失败：{e}")),
        }
    };
    let stdout = String::from_utf8_lossy(
        &out_thread
            .map(|handle| handle.join().unwrap_or_default())
            .unwrap_or_default(),
    )
    .trim()
    .to_string();
    let stderr = String::from_utf8_lossy(
        &err_thread
            .map(|handle| handle.join().unwrap_or_default())
            .unwrap_or_default(),
    )
    .trim()
    .to_string();
    if !status.success() {
        // Quiet 的 `--json` 报错写在 stderr：优先抽人类可读的 message。
        if let Some(msg) = quiet_error_message(&stderr).or_else(|| quiet_error_message(&stdout)) {
            return Err(format!("Quiet CLI 报错：{msg}"));
        }
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("Quiet CLI 执行失败：{detail}"));
    }
    if let Some(err) = write_err {
        return Err(err);
    }
    Ok(stdout)
}

/// 从 Quiet 的 JSON 输出里取错误信息；`error` 既可能是对象也可能是字符串。
fn quiet_error_message(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    for line in text.lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        if let Some(msg) = v.get("error") {
            if let Some(msg) = msg.as_str() {
                return Some(msg.to_string());
            }
            if let Some(message) = msg.get("message").and_then(|m| m.as_str()) {
                // 带上错误码：分类器靠 bad_args / usage 等判定（--json 模式下
                // stderr 只有对象，不带码会把块级拒绝误判成普通失败）。
                return Some(match msg.get("code").and_then(|c| c.as_str()) {
                    Some(code) if !code.is_empty() => format!("{code}: {message}"),
                    _ => message.to_string(),
                });
            }
        }
        if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
            return Some(msg.to_string());
        }
    }
    None
}

/// `quiet new --json --open` 会输出多行 JSON；重名时新文档真实路径在
/// `changes[*].path`，`path` 仍是旧名。逐行解析，优先取 created 的 path。
fn extract_created_path(stdout: &str) -> Option<String> {
    // `--json --open` 是 NDJSON，个别命令是美化过的多行 JSON：用流式解析统一处理。
    let mut values: Vec<serde_json::Value> = Vec::new();
    let stream = serde_json::Deserializer::from_str(stdout).into_iter::<serde_json::Value>();
    for value in stream.flatten() {
        values.push(value);
    }
    if values.is_empty() {
        // 输出被截断/夹杂日志时退回逐行解析。
        for line in stdout.lines() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                values.push(v);
            }
        }
    }
    let mut fallback: Option<String> = None;
    for v in values {
        if let Some(changes) = v.get("changes").and_then(|c| c.as_array()) {
            for change in changes {
                let action = change.get("action").and_then(|a| a.as_str()).unwrap_or("");
                if let Some(path) = change.get("path").and_then(|p| p.as_str()) {
                    if !path.is_empty() {
                        if action == "created" {
                            return Some(path.to_string());
                        }
                        if fallback.is_none() {
                            fallback = Some(path.to_string());
                        }
                    }
                }
            }
        }
        if fallback.is_none() {
            if let Some(path) = v.get("path").and_then(|p| p.as_str()) {
                if !path.is_empty() {
                    fallback = Some(path.to_string());
                }
            }
        }
    }
    fallback
}

fn parse_libraries_json(text: &str) -> Result<Vec<QuietLibrary>, String> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("解析 quiet folders JSON 失败：{e}"))?;
    let arr = v
        .get("folders")
        .and_then(|f| f.as_array())
        .ok_or_else(|| "quiet folders 输出缺少 folders 数组".to_string())?;
    let mut out = Vec::new();
    for item in arr {
        let name = item
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let path = item
            .get("path")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        out.push(QuietLibrary {
            name,
            path,
            is_default: item
                .get("default")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
            available: item
                .get("available")
                .and_then(|x| x.as_bool())
                .unwrap_or(true),
        });
    }
    Ok(out)
}

fn parse_folders_json(text: &str, library_name: &str) -> Result<Vec<QuietFolder>, String> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("解析 quiet ls JSON 失败：{e}"))?;
    let arr = v
        .as_array()
        .ok_or_else(|| "quiet ls 输出不是数组".to_string())?;
    let prefix = format!("{library_name}/");
    let mut out = Vec::new();
    for item in arr {
        let path = item
            .get("path")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if path.is_empty() {
            continue;
        }
        let title = item
            .get("title")
            .and_then(|x| x.as_str())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path).to_string());
        let rel = path.strip_prefix(&prefix).unwrap_or(&path);
        let depth = rel.matches('/').count();
        out.push(QuietFolder { path, title, depth });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn tiny_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 30, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn parses_quiet_json_with_leading_log_lines_and_pretty_print() {
        let out = "log line\n{\n  \"changes\": [\n    {\"path\": \"doc/a.xml\"}\n  ]\n}\n";
        let value = parse_quiet_json(out).expect("应跳过日志并解析多行 JSON");
        assert_eq!(value["changes"][0]["path"], "doc/a.xml");
        assert!(parse_quiet_json("not json").is_none());
    }

    #[test]
    fn classifies_quiet_errors_for_entry_hints() {
        assert_eq!(
            classify_error("无法启动 quiet CLI（/tmp/quiet）：系统找不到指定的文件。"),
            QuietErrorKind::NotInstalled
        );
        assert_eq!(
            classify_error("Quiet CLI 报错：no document \"x.xml\""),
            QuietErrorKind::DocMissing
        );
        assert_eq!(
            classify_error("Quiet CLI 报错：error[usage]: unknown command \"comment\""),
            QuietErrorKind::OldVersion
        );
        assert_eq!(
            classify_error("Quiet CLI 超时（30s 未返回）"),
            QuietErrorKind::Timeout
        );
        assert_eq!(classify_error("Quiet CLI 执行失败：permission denied"), QuietErrorKind::Other);
    }

    #[test]
    fn parses_new_rev_from_changes() {
        let out = "{\"changes\":[{\"path\":\"a.xml\",\"rev_before\":\"old\",\"rev\":\"new1\"}]}";
        assert_eq!(parse_new_rev(out), "new1");
        assert_eq!(parse_new_rev("not json"), "");
        assert_eq!(parse_new_rev("{\"changes\":[{\"path\":\"a.xml\"}]}"), "");
    }

    #[test]
    fn comment_unsupported_only_matches_missing_command() {
        assert!(comment_unsupported(
            "Quiet CLI 报错：error[usage]: unknown command \"comment\""
        ));
        assert!(comment_unsupported("不是有效命令"));
        assert!(comment_unsupported("no command: comment"));
        assert!(!comment_unsupported(
            "Quiet CLI 执行失败：error[bad_args]: a quote block takes comments as a whole: leave out --quote"
        ));
        assert!(!comment_unsupported("Quiet CLI 执行失败：permission denied"));
    }

    #[test]
    fn quote_root_inline_quote_rejection_is_classified_separately() {
        let err = "Quiet CLI 执行失败：error[bad_args]: a quote block takes comments as a whole: leave out --quote";
        assert!(quote_block_rejects_inline_quote(err));
        assert!(!quote_block_rejects_inline_quote(
            "Quiet CLI 报错：error[usage]: unknown command \"comment\""
        ));
        assert!(!quote_block_rejects_inline_quote("Quiet CLI 执行失败：permission denied"));
    }

    #[test]
    fn parses_libraries_and_folders_json() {
        let libs_json = r#"{"folders":[{"name":"doc","path":"/Users/a/doc","key":"k1","default":true,"available":true}]}"#;
        let libs = parse_libraries_json(libs_json).unwrap();
        assert_eq!(libs.len(), 1);
        assert_eq!(libs[0].name, "doc");
        assert!(libs[0].is_default);

        let folders_json = r#"[
            {"path":"doc/00-inbox","id":"1","title":"00-inbox","kind":"folder"},
            {"path":"doc/01-project/romax","id":"2","title":"romax","kind":"folder"}
        ]"#;
        let folders = parse_folders_json(folders_json, "doc").unwrap();
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].depth, 0);
        assert_eq!(folders[1].depth, 1);
        assert_eq!(folders[1].path, "doc/01-project/romax");
    }

    #[test]
    fn sanitizes_quiet_titles_without_killing_punctuation() {
        // 换行/控制字符清掉，可读标点保留（Quiet 自己做文件名映射）
        assert_eq!(sanitize_quiet_title("  a/b:c*d\ne "), "a/b:c*d e");
        assert_eq!(sanitize_quiet_title("   "), "未命名剪藏");
        assert_eq!(sanitize_quiet_title("标题\u{7}\u{1b}"), "标题");
        // 截断不切碎 ZWJ emoji
        let family = "👨\u{200d}👩\u{200d}👧";
        let title = format!("{}{}", "字".repeat(79), family);
        let out = sanitize_quiet_title(&title);
        assert!(out.ends_with("👨"), "不应留下半个 ZWJ 序列：{out}");
    }

    #[test]
    fn picks_created_path_from_double_json_output() {
        let out = concat!(
            "{\"key\":\"d1\",\"path\":\"inbox/旧名.xml\",\"title\":\"旧名\",\"new\":true, \"changes\":[{\"path\":\"inbox/旧名.xml\",\"action\":\"created\",\"rev\":\"a\"}],\"committed\":true}\n",
            "{\"key\":\"d1\",\"path\":\"inbox/新名.xml\",\"title\":\"新名\",\"new\":true, \"changes\":[{\"path\":\"inbox/新名.xml\",\"action\":\"created\",\"rev\":\"b\"}],\"committed\":true}\n",
            "{\"opened\":true}\n"
        );
        assert_eq!(
            extract_created_path(out).as_deref(),
            Some("inbox/旧名.xml"),
            "应逐个 JSON 取 created 的真实路径"
        );
        // 只有重名才会 path 与 changes 不一致：以 changes 为准
        let renamed = "{\"path\":\"inbox/标题.xml\",\"changes\":[{\"path\":\"inbox/标题 1.xml\",\"action\":\"created\"}]}";
        assert_eq!(
            extract_created_path(renamed).as_deref(),
            Some("inbox/标题 1.xml")
        );
        // 美化过的多行 JSON 也要能解析（流式反序列化）
        let pretty = "{\n  \"path\": \"inbox/旧名.xml\",\n  \"changes\": [\n    {\"path\": \"inbox/新名.xml\", \"action\": \"created\"}\n  ]\n}";
        assert_eq!(
            extract_created_path(pretty).as_deref(),
            Some("inbox/新名.xml")
        );
        assert!(extract_created_path("not json").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn stdin_broken_pipe_keeps_cli_error_message() {
        // 子进程不读 stdin 就退出：写入会 BrokenPipe，但 stderr 的 JSON 报错不能被吞。
        let payload = vec![b'x'; 512 * 1024];
        let script = r#"echo {"error":{"code":"bad_args","message":"title required"}} 1>&2 & exit 3"#;
        let err = run_quiet(
            &PathBuf::from("cmd.exe"),
            &["/c", script],
            Some(&payload),
        )
        .unwrap_err();
        assert!(
            err.contains("title required"),
            "应优先返回 CLI 的报错而不是写入错误：{err}"
        );
        assert!(!err.contains("写入内容失败"), "{err}");
    }

    #[test]
    fn reads_error_message_from_stderr_json() {
        // 分类器依赖错误码（bad_args / usage / not_found），必须在消息里保留。
        let stderr = "{\"error\":{\"code\":\"not_found\",\"message\":\"[[x]]: no such document\",\"hint\":null}}";
        assert_eq!(
            quiet_error_message(stderr).as_deref(),
            Some("not_found: [[x]]: no such document")
        );
        let as_string = "{\"error\":\"标题不能为空\"}";
        assert_eq!(quiet_error_message(as_string).as_deref(), Some("标题不能为空"));
        assert!(quiet_error_message("plain text").is_none());
    }

    #[test]
    fn stage_dir_skips_spaced_temp() {
        // 本机真实环境：暂存目录整条路径必须无空格
        let dir = create_clean_stage_dir().expect("应能创建暂存目录");
        let text = dir.to_string_lossy().to_string();
        assert!(
            !text.chars().any(is_quiet_unsafe_path_char),
            "暂存目录整条路径不能有空格/括号等字符：{text}"
        );
        assert!(dir.is_dir());
        let _ = std::fs::remove_dir_all(&dir);

        // %TEMP% 含空格（如 C:\\Users\\Alice Smith\\AppData\\Local\\Temp）时必须回退
        let spaced = std::env::temp_dir()
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("Alice Smith");
        let clean_base = clean_test_base().expect("需要一个可写的无空格目录做基准");
        let clean = clean_base.join("fullfold_stage_probe");
        let picked = create_stage_dir_in(vec![spaced.clone(), clean.clone()], 987_654_321)
            .expect("应回退到无空格目录");
        let picked_text = picked.to_string_lossy().replace('\\', "/");
        let clean_text = clean.to_string_lossy().replace('\\', "/");
        assert!(
            picked_text.starts_with(&clean_text),
            "应跳过含空格的候选目录：{picked_text} 不在 {clean_text}"
        );
        let _ = std::fs::remove_file(picked.join("probe"));
        let _ = std::fs::remove_dir_all(&picked);
        let _ = std::fs::remove_dir_all(&clean);
        let _ = std::fs::remove_dir_all(&clean_base);
        assert!(
            !clean_base.exists(),
            "单测不应遗留临时目录：{}",
            clean_base.display()
        );

        // 只有含空格的候选目录时宁可不暂存，也不能把坏路径交给 Quiet
        assert!(create_stage_dir_in(vec![spaced], 42).is_none());
    }

    /// 单测用：在可写的无空格父目录下新建一个唯一工作目录；调用方负责删除。
    ///
    /// 不依赖具体盘符或用户名，也不只看目录是否存在：会真的写入一个探针文件确认可写。
    fn clean_test_base() -> Option<PathBuf> {
        let mut parents = vec![std::env::temp_dir()];
        #[cfg(target_os = "windows")]
        {
            if let Some(program_data) = std::env::var_os("ProgramData") {
                parents.push(PathBuf::from(program_data));
            }
            if let Some(system_root) = std::env::var_os("SystemRoot") {
                parents.push(PathBuf::from(system_root).join("Temp"));
            }
            if let Ok(drive) = std::env::var("SystemDrive") {
                parents.push(PathBuf::from(format!("{drive}\\")));
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            parents.push(PathBuf::from("/tmp"));
        }
        for parent in parents {
            if parent.to_string_lossy().chars().any(is_quiet_unsafe_path_char) {
                continue;
            }
            if std::fs::create_dir_all(&parent).is_err() {
                continue;
            }
            let base = parent.join(format!("fullfold-stage-test-{}", std::process::id()));
            // 清掉上次异常退出可能留下的同名目录，保证本次从干净状态开始。
            let _ = std::fs::remove_dir_all(&base);
            if std::fs::create_dir(&base).is_err() {
                continue;
            }
            // 真正写一个探针文件确认可写，而不是只看目录是否存在。
            let probe = base.join("writable-probe");
            if std::fs::write(&probe, b"ok").is_err() {
                let _ = std::fs::remove_dir_all(&base);
                continue;
            }
            let _ = std::fs::remove_file(&probe);
            return Some(base);
        }
        None
    }

    #[test]
    fn decodes_encoded_image_destinations() {
        assert_eq!(
            percent_decode_path("C:\\图库\\pic %281%29.png"),
            "C:\\图库\\pic (1).png"
        );
        assert_eq!(percent_decode_path("C:\\a%20b.png"), "C:\\a b.png");
        // 其它百分号原样保留（文件名里本来就有 % 的情况）
        assert_eq!(percent_decode_path("C:\\100%.png"), "C:\\100%.png");
    }

    #[test]
    fn detects_which_images_need_conversion() {
        assert!(needs_png_conversion(Path::new("/tmp/a.tiff")));
        assert!(needs_png_conversion(Path::new("/tmp/a.ico")));
        assert!(needs_png_conversion(Path::new("/tmp/a.svg")));
        assert!(!needs_png_conversion(Path::new("/tmp/a.PNG")));
        assert!(!needs_png_conversion(Path::new("/tmp/a.jpeg")));
        assert!(!needs_png_conversion(Path::new("/tmp/a.webp")));
        assert!(!needs_png_conversion(Path::new("/tmp/a.bmp")));
    }

    #[test]
    fn stages_encoded_paren_image_in_space_free_dir() {
        let base = temp_dir("paren");
        // 目录本身没有空格，只有文件名含括号
        let img_dir = base.join("图库无空格");
        std::fs::create_dir_all(&img_dir).unwrap();
        let img = img_dir.join("pic(1).png");
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([10, 20, 30, 255]),
        ))
        .save_with_format(&img, image::ImageFormat::Png)
        .unwrap();

        let raw = img.to_string_lossy().replace('\\', "/");
        let encoded = raw.replace('(', "%28").replace(')', "%29");
        for dest in [raw.clone(), encoded.clone()] {
            let md = format!("![p]({dest})\n");
            let (rewritten, guard) = stage_images_for_quiet(&md);
            let guard = guard.expect("含括号的图片必须暂存，否则 Quiet 会截断路径破图");
            let line = rewritten.lines().next().unwrap().to_string();
            assert!(line.starts_with("![p]("), "{line}");
            let staged = line
                .trim_start_matches("![p](")
                .trim_end_matches(')')
                .to_string();
            assert!(
                !staged.chars().any(is_quiet_unsafe_path_char),
                "暂存路径不应含括号/空格：{staged}"
            );
            assert!(staged.ends_with(".png"), "{staged}");
            assert!(Path::new(&staged).is_file(), "暂存文件应存在：{staged}");
            assert_eq!(image::open(&staged).unwrap().width(), 2);
            drop(guard);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn truncates_titles_without_breaking_emoji_or_accents() {
        // 没超长：原样返回，不剥修饰符
        assert_eq!(truncate_graphemes("总结 ❤️", 80), "总结 ❤️");
        assert_eq!(truncate_graphemes("点赞 👍🏽", 80), "点赞 👍🏽");
        assert_eq!(truncate_graphemes("cafe\u{301}", 80), "cafe\u{301}");
        assert_eq!(truncate_graphemes("🇨🇳 国旗", 80), "🇨🇳 国旗");

        // 超长且切在修饰符/ZWJ 上：安全回退
        // 只丢变体选择符，基字符保留（仍是可读的心形）
        assert_eq!(truncate_graphemes("ab❤️", 3), "ab❤");
        assert_eq!(truncate_graphemes("ab👍🏽", 3), "ab👍");
        assert_eq!(truncate_graphemes("ab\u{200d}cd", 3), "ab");
        // 国旗不能只剩半边
        assert_eq!(truncate_graphemes("🇨🇳x", 1), "");
        assert_eq!(truncate_graphemes("a🇨🇳x", 2), "a");
        assert_eq!(truncate_graphemes("a🇨🇳", 3), "a🇨🇳");
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "fullfold_quiet_unit_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    fn tiff_bytes(width: u32, height: u32) -> Vec<u8> {
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            width,
            height,
            image::Rgba([200, 40, 40, 255]),
        ));
        let path = std::env::temp_dir().join(format!(
            "fullfold_tiff_src_{}_{}.tiff",
            std::process::id(),
            width * 1000 + height
        ));
        img.save_with_format(&path, image::ImageFormat::Tiff).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        bytes
    }

    #[test]
    fn converts_tiff_to_png_and_keeps_svg_untouched() {
        let base = temp_dir("convert");
        let img_dir = base.join("图库 with space");
        std::fs::create_dir_all(&img_dir).unwrap();
        let tiff = img_dir.join("扫描 图.tiff");
        std::fs::write(&tiff, tiff_bytes(4, 3)).unwrap();
        let svg = img_dir.join("矢量 图.svg");
        std::fs::write(&svg, b"<svg/>").unwrap();

        let md = format!(
            "![t]({})\n\n![s]({})\n\n```md\n![]({})\n```\n",
            tiff.display(),
            svg.display(),
            tiff.display()
        );
        let (rewritten, guard) = stage_images_for_quiet(&md);
        let guard = guard.expect("TIFF 应被暂存");
        let lines: Vec<&str> = rewritten.lines().collect();
        // TIFF 转成无空格目录里的 PNG
        assert!(lines[0].starts_with("![t]("), "{rewritten}");
        assert!(lines[0].ends_with(".png)"), "{rewritten}");
        let staged = lines[0]
            .trim_start_matches("![t](")
            .trim_end_matches(')')
            .to_string();
        assert!(!staged.contains(' '), "{staged}");
        let staged_path = Path::new(&staged);
        assert!(staged_path.is_file(), "转存的 PNG 应真实存在：{staged}");
        assert_eq!(
            image::open(staged_path).unwrap().width(),
            4,
            "转存后应能解码"
        );
        // SVG 无法解码：保留原路径，不写会随 guard 删除的死临时路径
        assert_eq!(lines[2], format!("![s]({})", svg.display()));
        // 代码块里的图片语法不动
        assert_eq!(lines[5], format!("![]({})", tiff.display()));
        drop(guard);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn locate_gallery_root_prefers_saved_and_reports_missing_saved() {
        let base = temp_dir("locate");
        let lib = base.join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        // 手动路径有效：优先使用，不需要 CLI。
        let found = locate_gallery_root(None, Some(&lib), None).unwrap();
        assert_eq!(found.as_deref(), Some(lib.as_path()));
        // 手动路径失效：明确报错（界面显示可修复提示），不回退到其它库。
        let missing = base.join("missing");
        let err = locate_gallery_root(None, Some(&missing), None).unwrap_err();
        assert!(err.contains("不存在"), "{err}");
        // 没有手动路径、也没有 CLI：入口隐藏。
        assert_eq!(locate_gallery_root(None, None, None).unwrap(), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 真实 Quiet 端到端：10 类网页内容一次性导入隔离库，再读 Quiet 自己生成的 XML 断言。
    #[test]
    fn end_to_end_rich_doc_export_with_local_quiet_cli_if_installed() {
        use fullfold_core::{
            Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
            Fullfold, Highlight, Patch,
        };

        let Some(bin) = find_quiet_bin() else {
            return;
        };
        let base = temp_dir("e2e");
        let lib_dir = base.join("lib");
        let sub_dir = lib_dir.join("inbox");
        let clip_lib = base.join("图库 with space");
        std::fs::create_dir_all(lib_dir.join(".quiet")).unwrap();
        std::fs::create_dir_all(&sub_dir).unwrap();

        // 1x1 合法 PNG data URI
        let png_b64 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

        // 白名单外的 .tiff：放在含空格目录里，导出时必须转存成无空格 PNG
        let tiff_dir = base.join("扫描 目录");
        std::fs::create_dir_all(&tiff_dir).unwrap();
        let tiff = tiff_dir.join("图表 一.tiff");
        std::fs::write(&tiff, tiff_bytes(6, 4)).unwrap();

        let markdown = format!(
            concat!(
                "# 富文本标题\n\n",
                "## 公式\n\n",
                "中文公式$E=mc^2$紧邻汉字。\n\n",
                "$$\na=1\nb=2$$\n\n",
                "$$\n\\begin{{aligned}}x&=1\\\\\\alpha y&=2\\end{{aligned}}\n$$\n\n",
                "## 表格\n\n",
                "| 命令 | 说明 |\n| --- | --- |\n| `a | b` | 管道 |\n| `x ｜ y` | 全角 |\n\n",
                "## 代码\n\n",
                "    第一行 echo\n    第二行 log\n\n",
                "## HTML 残留\n\n",
                "<details><summary>更多</summary>细节 &amp; 其他 &nbsp; 文本 E=mc<sup>2</sup></details>\n\n",
                "-------\n\n",
                "自动链接 <https://example.com/a_(b)>\n\n",
                "引用式 [文字][ref]\n\n[ref]: https://example.com/target\n\n",
                "wiki 引用 [[不存在页面]] 结束\n\n",
                "![](https://cdn.example.com/a.png)\n\n",
                "![扫描]({})\n"
            ),
            tiff.display()
        );

        let backend = Fullfold::open(&clip_lib).unwrap();
        let payload = CapturePayload {
            kind: CaptureKind::Article,
            source: CaptureSource {
                url: "https://example.com/a_(b)".into(),
                title: "富文本标题".into(),
                ..Default::default()
            },
            images: vec![CaptureImage {
                url: "https://cdn.example.com/a.png".into(),
                alt: "图A".into(),
                data_base64: Some(png_b64.into()),
                author: None,
                source_url: None,
                ..Default::default()
            }],
            article: Some(CaptureArticle {
                markdown,
                html: "<p>富文本标题</p>".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
        let item_id = &report.items[0];
        backend
            .patch(
                item_id,
                &Patch {
                    highlights: Some(vec![
                        Highlight {
                            id: "hl_2".into(),
                            start: 120,
                            end: 130,
                            quote: "[!NOTE] 第二段引文\n[[也不存在]]".into(),
                            color: "yellow".into(),
                            note: "批注第二行\n# 续行不是标题".into(),
                            created_at: 2,
                        },
                        Highlight {
                            id: "hl_1".into(),
                            start: 10,
                            end: 20,
                            quote: "💡 第一段引文".into(),
                            color: "green".into(),
                            note: String::new(),
                            created_at: 1,
                        },
                    ]),
                    ..Default::default()
                },
            )
            .unwrap();
        let exp = backend.export_quiet_markdown(item_id, true).unwrap();
        // 清洗后不应再有未被中和的 [[…]]
        assert!(
            !exp.markdown.contains("[[" ) || exp.markdown.contains("\\[[不存在页面]]"),
            "{}",
            exp.markdown
        );

        let doc_path = export_rich_doc_impl(
            &bin,
            Some(&lib_dir),
            &exp.title,
            &exp.markdown,
            "inbox",
            false,
        )
        .expect("quiet CLI 导入富文本文档应成功");
        assert!(doc_path.ends_with(".xml"), "unexpected path: {doc_path}");

        let xml_path = lib_dir.join(doc_path.replace('/', std::path::MAIN_SEPARATOR_STR));
        assert!(xml_path.is_file(), "应生成富文本 .xml：{}", xml_path.display());
        let xml = std::fs::read_to_string(&xml_path).unwrap();

        // 1) 结构：标题、标题块、段落
        assert!(xml.contains("<title>富文本标题</title>"), "{xml}");
        // 中和后原文仍可读，但不能再变成 wiki 链接/内部提及
        assert!(xml.contains("[[不存在页面]]"), "原文应保留可读：{xml}");
        assert!(!xml.contains("<cite"), "不应生成内部提及：{xml}");
        assert!(!xml.contains("not_found"), "{xml}");

        // 2) 图片全部落盘且非空
        let mut checked = 0usize;
        for part in xml.split("<img src=\"").skip(1) {
            if let Some(src) = part.split('"').next() {
                if src.starts_with(".assets/") {
                    let in_lib = lib_dir.join(src);
                    let in_sub = sub_dir.join(src);
                    let file = if in_lib.is_file() {
                        in_lib
                    } else {
                        assert!(
                            in_sub.is_file(),
                            "引用的资源文件未落盘：{src}（已查 {} 与 {}）",
                            in_lib.display(),
                            in_sub.display()
                        );
                        in_sub
                    };
                    assert!(
                        std::fs::metadata(&file).unwrap().len() > 0,
                        "资源文件为空：{}",
                        file.display()
                    );
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 2, "PNG + 转存后的 TIFF 共 2 张图：{xml}");

        // 3) 公式：块级两行都在，矩阵换行保住，行内公式识别
        assert!(xml.contains("<latex>a=1\nb=2</latex>"), "块级公式末行被吞：{xml}");
        assert!(xml.contains("\\\\ \\alpha"), "矩阵换行被吃掉：{xml}");
        assert!(xml.contains("<latex>E=mc^2</latex>"), "行内公式未识别：{xml}");

        // 4) 表格列结构与内容
        let thead = xml.split("<thead>").nth(1).and_then(|s| s.split("</thead>").next()).unwrap();
        assert_eq!(thead.matches("<th>").count(), 2, "表格应为 2 列：{xml}");
        assert!(xml.contains("<code>a | b</code>"), "单元格代码内容被劈开：{xml}");
        assert!(xml.contains("<code>x | y</code>"), "全角竖线劈开列：{xml}");

        // 5) 代码块
        assert!(xml.contains("第一行 echo"), "{xml}");
        assert!(xml.contains("第二行 log"), "{xml}");
        assert!(!xml.contains("    echo"), "缩进代码块未转成围栏：{xml}");

        // 6) HTML 残留
        assert!(xml.contains("<b>更多</b>"), "{xml}");
        assert!(xml.contains("细节 &amp; 其他"), "{xml}");
        assert!(!xml.contains("&lt;details&gt;"), "{xml}");

        // 7) 高亮与批注（Markdown 文件导出仍保留文本汇总；Quiet 文档导出走 DocxXML）
        assert!(xml.contains("划词高亮与批注"), "{xml}");
        assert!(xml.contains("批注：批注第二行"), "{xml}");
        assert!(!xml.contains("<callout"), "高亮引文被误读成 Callout：{xml}");

        // 8) 链接：含 ) 的 URL 不被截断
        assert!(xml.contains("https://example.com/a_%28b%29"), "{xml}");
        assert!(xml.contains("https://example.com/target"), "{xml}");

        // 9) 重名二次导出拿到真实新路径
        let again = export_rich_doc_impl(
            &bin,
            Some(&lib_dir),
            &exp.title,
            &exp.markdown,
            "inbox",
            false,
        )
        .expect("重名导入也应成功");
        assert_ne!(again, doc_path, "重名导出应生成独立新文档");
        let again_path = lib_dir.join(again.replace('/', std::path::MAIN_SEPARATOR_STR));
        assert!(again_path.is_file(), "重名导出的文件应存在：{again}");
        assert_eq!(xml_files_count(&sub_dir), 2, "两次导出应有两篇独立文档");

        // Windows 上先释放图库句柄，否则临时目录删不掉。
        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
        assert!(!base.exists(), "临时图库应被清掉：{}", base.display());
    }

    fn xml_files_count(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| e.path().extension().is_some_and(|ext| ext == "xml"))
                    .count()
            })
            .unwrap_or(0)
    }
    /// 真实 quiet 0.2.3 / 0.2.5：DocxXML 原位 4 色 + 图片资产 + 旧版批注兜底。
    #[test]
    fn end_to_end_docxml_highlights_with_local_quiet_if_installed() {
        use fullfold_core::{
            Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight,
            Patch,
        };
        let Some(bin) = find_quiet_bin() else {
            return;
        };
        let base = temp_dir("docxml-hl");
        let lib_dir = base.join("lib");
        std::fs::create_dir_all(lib_dir.join(".quiet")).unwrap();
        let md = "第一段有 黄色 与 绿色 高亮。\n\n第二段有 蓝色 和 粉色。\n\n![图](files/inline/pic.png)\n";
        let backend = Fullfold::open(&base.join("clip")).unwrap();
        let payload = CapturePayload {
            kind: CaptureKind::Article,
            source: CaptureSource { url: "https://example.com/hl".into(), title: "原位高亮".into(), ..Default::default() },
            article: Some(CaptureArticle {
                markdown: md.into(),
                html: "<p>x</p>".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
        let id = report.items[0].clone();
        let item_dir = {
            let mut p = backend.original_path(&id).unwrap();
            while let Some(parent) = p.parent() {
                if parent.join("item.json").is_file() {
                    break;
                }
                p = parent.to_path_buf();
            }
            p.parent().unwrap().to_path_buf()
        };
        std::fs::create_dir_all(item_dir.join("files/inline")).unwrap();
        std::fs::write(item_dir.join("files/inline/pic.png"), tiny_png()).unwrap();
        let mut hls = Vec::new();
        for (n, (quote, color, note)) in [
            ("黄色", "yellow", "黄批注"),
            ("绿色", "green", ""),
            ("蓝色", "blue", "蓝批注"),
            ("粉色", "pink", "粉批注"),
        ].iter().enumerate() {
            let start = md.find(quote).unwrap();
            hls.push(Highlight { id: format!("hl{n}"), start, end: start + quote.len(), quote: (*quote).into(), color: (*color).into(), note: (*note).into(), created_at: 1 });
        }
        backend.patch(&id, &Patch { highlights: Some(hls), ..Default::default() }).unwrap();
        let export = backend.export_quiet_docxml(&id, true).unwrap();
        assert!(export.unplaced.is_empty(), "{:?}", export.unplaced);
        let mut xml = export.xml.clone();
        std::fs::create_dir_all(lib_dir.join(".assets")).unwrap();
        for (n, asset) in export.assets.iter().enumerate() {
            let name = asset.file_name().unwrap().to_string_lossy().to_string();
            let unique = format!("test-{n}-{name}");
            std::fs::copy(asset, lib_dir.join(".assets").join(&unique)).unwrap();
            xml = xml.replace(&format!("src=\".assets/{name}\""), &format!("src=\".assets/{unique}\""));
            assert!(xml.contains(&unique), "{xml}");
        }
        let xml_path = base.join("doc.xml");
        std::fs::write(&xml_path, &xml).unwrap();
        let doc = import_docxml(&bin, Some(&lib_dir), &xml_path, "", false).unwrap();
        let xml_file = lib_dir.join(&doc);
        let imported = std::fs::read_to_string(&xml_file).unwrap();
        for color in ["light-yellow", "light-green", "light-blue", "light-red"] {
            assert!(imported.contains(&format!("background-color=\"{color}\"")), "{imported}");
        }
        assert!(imported.contains("<img src=\".assets/"), "{imported}");

        let blocks = list_blocks(&bin, &doc, Some(&lib_dir)).unwrap();
        let paragraph = blocks
            .iter()
            .find(|b| !b.is_quote_root && b.kind != "quote" && b.text.contains("黄色"))
            .expect("应有包含“黄色”的普通正文块");
        match add_comment(
            &bin,
            Some(&lib_dir),
            &doc,
            &paragraph.reference,
            "普通段落原位批注",
            "黄色",
            1,
            "Fullfold",
        ) {
            Ok(_rev) => {
                // 0.2.5+：引用块根带 --quote 会被 bad_args 拒绝，只能整块批注。
                let quote_root = blocks
                    .iter()
                    .find(|b| b.is_quote_root)
                    .expect("元信息引用块根应存在");
                let err = add_comment(
                    &bin,
                    Some(&lib_dir),
                    &doc,
                    &quote_root.reference,
                    "引用块根整块批注",
                    "黄色",
                    1,
                    "Fullfold",
                )
                .unwrap_err();
                assert!(
                    quote_block_rejects_inline_quote(&err),
                    "引用块根带 --quote 应被识别为块级拒绝：{err}"
                );
                assert!(
                    !comment_unsupported(&err),
                    "bad_args 不得误判为旧版不支持 comment：{err}"
                );
                add_block_comment(
                    &bin,
                    Some(&lib_dir),
                    &doc,
                    &quote_root.reference,
                    "引用块根不带 --quote 应整块落上",
                    "Fullfold",
                )
                .expect("引用块根应支持不带 --quote 的整块批注");
            }
            Err(err) => {
                // 0.2.3 等旧版没有 comment 命令：保留原有的版本级降级断言。
                assert!(
                    comment_unsupported(&err),
                    "普通段落批注失败，但既非旧版不支持也非可识别错误：{err}"
                );
            }
        }

        insert_summary(&bin, Some(&lib_dir), &doc, None, "## 划词高亮与批注（未能原位标注）\n\n> 黄色\n\n批注：旧版也应优雅降级\n").unwrap();
        let blocks = list_blocks(&bin, &doc, Some(&lib_dir)).unwrap();
        assert!(blocks.iter().any(|b| b.text.contains("未能原位标注")), "{blocks:?}");

        drop(backend);
        let _ = std::fs::remove_dir_all(&base);
    }



}
