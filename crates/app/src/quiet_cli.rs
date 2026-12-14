//! Quiet.md CLI 集成：自动发现本机 `quiet` 可执行文件、列举库与多级文件夹树、
//! 新建子文件夹，并通过 `quiet new --kind doc --md -` 直接导入为 Quiet 富文本文档（`.xml` + `.assets/`）。

#[cfg(not(target_family = "wasm"))]
use std::path::Path;
use std::path::PathBuf;


#[cfg(not(target_family = "wasm"))]
mod connect;
#[cfg(not(target_family = "wasm"))]
pub use connect::*;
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
#[cfg(not(target_family = "wasm"))]
mod comments;
#[cfg(not(target_family = "wasm"))]
pub use comments::*;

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

/// Quiet 里一篇可被重新关联的文档（搜索命中）。
///
/// 定义在未按平台门控的根部：网页演示不跑 Quiet CLI，但界面共用同一套文档
/// 搜索 / 重新关联状态，类型必须两侧都存在。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietDocHit {
    /// 库内相对路径（或库名下的 Quiet 路径）。
    pub path: String,
    /// 文档标题。
    pub title: String,
    /// 当前修订号。
    pub rev: String,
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
    list_folders_in(bin, library_name, None)
}

/// 按库名或精确库根列出多级文件夹；存在同名库时传 `library_root` 避免 ambiguous。
#[cfg(not(target_family = "wasm"))]
pub fn list_folders_in(
    bin: &Path,
    library_name: &str,
    library_root: Option<&Path>,
) -> Result<Vec<QuietFolder>, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(root) = library_root {
        args.push("--library".to_string());
        args.push(root.to_string_lossy().into_owned());
        args.extend([
            "ls".to_string(),
            "-r".to_string(),
            "--kind".to_string(),
            "folder".to_string(),
            "--json".to_string(),
        ]);
    } else {
        args.extend([
            "ls".to_string(),
            "-r".to_string(),
            "--kind".to_string(),
            "folder".to_string(),
            "--json".to_string(),
            "--".to_string(),
            library_name.to_string(),
        ]);
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    let mut folders = parse_folders_json(&out, library_name)?;
    if library_root.is_some() && !library_name.is_empty() {
        let prefix = format!("{library_name}/");
        for folder in &mut folders {
            if !folder.path.starts_with(&prefix) {
                let rel = folder.path.trim_start_matches('/');
                folder.depth = rel.matches('/').count();
                folder.path = format!("{prefix}{rel}");
            }
        }
    }
    Ok(folders)
}

/// 在指定库/父目录下新建子文件夹，返回新建后的 Quiet 路径。
#[cfg(not(target_family = "wasm"))]
pub fn create_folder(bin: &Path, parent_in: &str, name: &str) -> Result<String, String> {
    create_folder_in(bin, None, parent_in, name)
}

/// 在指定库根（或全局路径）的父目录下新建子文件夹；用 `--` 防护前导 `-` 目录名。
#[cfg(not(target_family = "wasm"))]
pub fn create_folder_in(
    bin: &Path,
    library_root: Option<&Path>,
    parent_in: &str,
    name: &str,
) -> Result<String, String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err("文件夹名不能为空".to_string());
    }
    let mut args: Vec<String> = Vec::new();
    if let Some(root) = library_root {
        args.push("--library".to_string());
        args.push(root.to_string_lossy().into_owned());
    }
    args.push("mkdir".to_string());
    if !parent_in.is_empty() {
        args.push("--in".to_string());
        args.push(parent_in.to_string());
    }
    args.push("--json".to_string());
    args.push("--".to_string());
    args.push(clean.to_string());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    if let Some(v) = parse_quiet_json(&out) {
        if let Some(p) = v.get("path").and_then(|x| x.as_str()) {
            return Ok(p.to_string());
        }
    }
    if parent_in.is_empty() {
        Ok(clean.to_string())
    } else {
        Ok(format!("{parent_in}/{clean}"))
    }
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
        "--kind".to_string(),
        "doc".to_string(),
    ]);
    if !(library_override.is_some() && target_in.is_empty()) {
        args.push("--in".to_string());
        args.push(target_in.to_string());
    }
    args.extend(["--md".to_string(), "-".to_string(), "--json".to_string()]);
    if open_after {
        args.push("--open".to_string());
    }
    args.push("--".to_string());
    args.push(clean_title.clone());
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &arg_refs, Some(staged_md.as_bytes()))?;
    if let Some(path) = extract_created_path(&out) {
        return Ok(path);
    }
    if target_in.is_empty() {
        Ok(format!("{clean_title}.xml"))
    } else {
        Ok(format!("{target_in}/{clean_title}.xml"))
    }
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
    args.push("--".to_string());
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

/// 解析可能为 NDJSON / 多行混排的多个 JSON 对象；解析不了的输出返回空表。
#[cfg(not(target_family = "wasm"))]
fn parse_quiet_values(out: &str) -> Vec<serde_json::Value> {
    let mut values: Vec<serde_json::Value> = Vec::new();
    let stream = serde_json::Deserializer::from_str(out.trim())
        .into_iter::<serde_json::Value>();
    for value in stream.flatten() {
        values.push(value);
    }
    if values.is_empty() {
        if let Some(value) = parse_quiet_json(out) {
            values.push(value);
        }
    }
    if values.is_empty() {
        for line in out.lines() {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                values.push(value);
            }
        }
    }
    values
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
    args.push("import".to_string());
    if !(library.is_some() && target_in.is_empty()) {
        args.push("--in".to_string());
        args.push(target_in.to_string());
    }
    args.extend([
        "--json".to_string(),
        "--".to_string(),
        xml_path.to_string_lossy().into_owned(),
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
    let path = made.unwrap_or_else(|| {
        let stem = xml_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("未命名");
        if target_in.is_empty() {
            stem.to_string()
        } else {
            format!("{target_in}/{stem}")
        }
    });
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
    args.extend([
        "blocks".to_string(),
        "--json".to_string(),
        "--".to_string(),
        doc.to_string(),
    ]);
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

/// 在原位词句上挂一条 Quiet 原生批注，返回提交结果（新 rev 与批注线程 ID）。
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
    if let Some(reference) = before {
        args.push("--before".to_string());
        args.push(reference.to_string());
    } else {
        args.push("--end".to_string());
    }
    args.extend([
        "--md".to_string(),
        "-".to_string(),
        "--json".to_string(),
        "--".to_string(),
        doc.to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet(bin, &refs, Some(markdown.as_bytes())).map(|out| parse_new_rev(&out))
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

#[cfg(not(target_family = "wasm"))]
pub fn classify_error(error: &str) -> QuietErrorKind {
    let lower = error.to_ascii_lowercase();
    if lower.contains("无法启动 quiet 连接组件")
        || lower.contains("无法启动 quiet cli")
        || lower.contains("未找到 quiet 连接组件")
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
#[cfg(not(target_family = "wasm"))]
pub fn info(bin: &Path, library: Option<&Path>, doc: &str) -> Result<QuietDocInfo, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "info".to_string(),
        "--json".to_string(),
        "--".to_string(),
        doc.to_string(),
    ]);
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
///
/// 必须显式传 `--max-chars 0`：0.2.12 默认截断到 40,000 字，
/// 长文同步会静默丢尾段。
#[cfg(not(target_family = "wasm"))]
pub fn read_markdown(bin: &Path, library: Option<&Path>, doc: &str) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "read".to_string(),
        "--as".to_string(),
        "md".to_string(),
        "--max-chars".to_string(),
        "0".to_string(),
        "--".to_string(),
        doc.to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet(bin, &refs, None)
}

/// 从 Quiet 命令输出里取提交后的新 rev（`changes[*].rev`），支持单行、NDJSON 与多行美化 JSON。
#[doc(hidden)]
#[cfg(not(target_family = "wasm"))]
pub fn parse_new_rev(out: &str) -> String {
    let mut latest = String::new();
    for v in parse_quiet_values(out) {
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
#[cfg(not(target_family = "wasm"))]
fn run_quiet_timeout(
    bin: &Path,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    timeout: std::time::Duration,
) -> Result<String, String> {
    let captured = crate::platform::process::run_capture(bin, args, stdin_data, timeout).map_err(
        |err| match err {
            crate::platform::process::CaptureError::Spawn(e) => {
                format!("无法启动 Quiet 连接组件（{}）：{e}", bin.display())
            }
            crate::platform::process::CaptureError::Timeout(t) => {
                format!("Quiet 连接组件响应超时（{} 秒）", t.as_secs())
            }
            crate::platform::process::CaptureError::Wait(e) => {
                format!("等待 Quiet 连接组件结束失败：{e}")
            }
        },
    )?;
    let stdout = String::from_utf8_lossy(&captured.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&captured.stderr).trim().to_string();
    if !captured.status.success() {
        // Quiet 的 `--json` 报错写在 stderr：优先抽人类可读的 message。
        if let Some(msg) = quiet_error_message(&stderr).or_else(|| quiet_error_message(&stdout)) {
            return Err(format!("Quiet 连接组件报错：{msg}"));
        }
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("Quiet 连接组件执行失败：{detail}"));
    }
    if let Some(e) = captured.stdin_write_error {
        return Err(format!("向 Quiet 连接组件发送内容失败：{e}"));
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
