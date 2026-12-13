//! Quiet.md CLI 集成：自动发现本机 `quiet` 可执行文件、列举库与多级文件夹树、
//! 新建子文件夹，并通过 `quiet new --kind doc --md -` 直接导入为 Quiet 富文本文档（`.xml` + `.assets/`）。

use std::path::{Path, PathBuf};


#[cfg(not(target_family = "wasm"))]
mod staging;
#[cfg(not(target_family = "wasm"))]
pub use staging::*;
mod title;
pub use title::*;
#[cfg(not(target_family = "wasm"))]
mod parse;
#[cfg(not(target_family = "wasm"))]
pub use parse::*;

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
#[cfg(not(target_family = "wasm"))]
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
/// 网页演示没有本机 Quiet CLI。
#[cfg(target_family = "wasm")]
pub fn find_quiet_bin() -> Option<PathBuf> {
    None
}

#[cfg(not(target_family = "wasm"))]
pub fn list_libraries(bin: &Path) -> Result<Vec<QuietLibrary>, String> {
    let out = run_quiet(bin, &["folders", "--json"], None)?;
    parse_libraries_json(&out)
}

/// 列出指定库下的全部多级文件夹（不含库根本身；调用方会把库根作为第一项展示）。
#[cfg(not(target_family = "wasm"))]
pub fn list_folders(bin: &Path, library_name: &str) -> Result<Vec<QuietFolder>, String> {
    let out = run_quiet(
        bin,
        &["ls", library_name, "-r", "--kind", "folder", "--json"],
        None,
    )?;
    parse_folders_json(&out, library_name)
}

/// 在指定库/父目录下新建子文件夹，返回新建后的 Quiet 路径。
#[cfg(not(target_family = "wasm"))]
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
#[cfg(not(target_family = "wasm"))]
pub fn export_rich_doc(
    bin: &Path,
    title: &str,
    markdown: &str,
    target_in: &str,
    open_after: bool,
) -> Result<String, String> {
    export_rich_doc_impl(bin, None, title, markdown, target_in, open_after)
}

#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn export_rich_doc_impl(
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
#[cfg(not(target_family = "wasm"))]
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

/// 解析 Quiet 的 JSON 输出：兼容多行、前后夹日志/空行的情况。
#[cfg(not(target_family = "wasm"))]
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
#[cfg(not(target_family = "wasm"))]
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

#[cfg(not(target_family = "wasm"))]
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
#[cfg(not(target_family = "wasm"))]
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
#[cfg(not(target_family = "wasm"))]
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

/// 把兜底汇总插到元信息之后（`--before`）；没有锚点时放在文末，绝不抢正文标题。
#[cfg(not(target_family = "wasm"))]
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
#[doc(hidden)]
pub fn parse_new_rev(out: &str) -> String {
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

#[cfg(not(target_family = "wasm"))]
fn run_quiet(bin: &Path, args: &[&str], stdin_data: Option<&[u8]>) -> Result<String, String> {
    run_quiet_timeout(bin, args, stdin_data, std::time::Duration::from_secs(30))
}

/// 带超时执行；经 `platform::process::run_capture` 并发排空 stdout/stderr，Windows 自动隐藏黑窗。
fn run_quiet_timeout(
    bin: &Path,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    timeout: std::time::Duration,
) -> Result<String, String> {
    let captured = crate::platform::process::run_capture(bin, args, stdin_data, timeout).map_err(
        |err| match err {
            crate::platform::process::CaptureError::Spawn(e) => {
                format!("无法启动 quiet CLI（{}）：{e}", bin.display())
            }
            crate::platform::process::CaptureError::Timeout(t) => {
                format!("Quiet CLI 超时（{}s 未返回）", t.as_secs())
            }
            crate::platform::process::CaptureError::Wait(e) => {
                format!("等待 quiet CLI 结束失败：{e}")
            }
        },
    )?;
    let stdout = String::from_utf8_lossy(&captured.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&captured.stderr).trim().to_string();
    if !captured.status.success() {
        // Quiet 的 `--json` 报错写在 stderr：优先抽人类可读的 message。
        if let Some(msg) = quiet_error_message(&stderr).or_else(|| quiet_error_message(&stdout)) {
            return Err(format!("Quiet CLI 报错：{msg}"));
        }
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("Quiet CLI 执行失败：{detail}"));
    }
    if let Some(e) = captured.stdin_write_error {
        return Err(format!("向 quiet CLI 写入内容失败：{e}"));
    }
    Ok(stdout)
}

/// 从 Quiet 的 JSON 输出里取错误信息；`error` 既可能是对象也可能是字符串。
#[cfg(not(target_family = "wasm"))]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quiet_json_with_leading_log_lines_and_pretty_print() {
        let out = "log line\n{\n  \"changes\": [\n    {\"path\": \"doc/a.xml\"}\n  ]\n}\n";
        let value = parse_quiet_json(out).expect("应跳过日志并解析多行 JSON");
        assert_eq!(value["changes"][0]["path"], "doc/a.xml");
        assert!(parse_quiet_json("not json").is_none());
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

}
