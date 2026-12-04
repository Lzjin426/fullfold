//! Quiet.md CLI 集成：自动发现本机 `quiet` 可执行文件、列举库与多级文件夹树、
//! 新建子文件夹，并通过 `quiet new --kind doc --md -` 直接导入为 Quiet 富文本文档（`.xml` + `.assets/`）。

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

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
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) {
        if let Some(path) = v.get("path").and_then(|x| x.as_str()) {
            return Ok(path.to_string());
        }
    }
    Ok(format!("{target_in}/{clean_title}.xml"))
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
            if needs_quiet_staging(dest) {
                let src_path = Path::new(dest);
                if src_path.is_file() {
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
                        let target = guard.0.join(clean_staged_filename(seq, src_path));
                        let ok = std::fs::hard_link(src_path, &target)
                            .or_else(|_| std::fs::copy(src_path, &target).map(|_| ()))
                            .is_ok();
                        if ok {
                            let staged_str = target.to_string_lossy().replace('\\', "/");
                            staged_map.insert(dest.to_string(), staged_str.clone());
                            out_lines.push(format!("![{alt}]({staged_str})"));
                            continue;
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

fn needs_quiet_staging(dest: &str) -> bool {
    let lower = dest.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:") {
        return false;
    }
    dest.chars().any(is_quiet_unsafe_path_char)
}

fn is_quiet_unsafe_path_char(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '(' | ')' | '<' | '>' | '"' | '\'' | '#' | '?')
}

fn create_clean_stage_dir() -> Option<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut base = std::env::temp_dir();
    if base.to_string_lossy().chars().any(is_quiet_unsafe_path_char) {
        #[cfg(unix)]
        {
            base = PathBuf::from("/tmp");
        }
    }
    let dir = base.join(format!("fullfold_qstage_{}_{}", std::process::id(), nanos));
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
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
    while i < bytes.len() && i < 3 && bytes[i] == b' ' {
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
    while i < bytes.len() && i < 3 && bytes[i] == b' ' {
        i += 1;
    }
    let mut count = 0;
    while i + count < bytes.len() && bytes[i + count] as char == ch {
        count += 1;
    }
    count >= min_len && line[i + count..].trim().is_empty()
}

fn sanitize_quiet_title(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' => ' ',
            _ => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(80).collect();
    if truncated.is_empty() {
        "未命名剪藏".to_string()
    } else {
        truncated
    }
}

fn run_quiet(bin: &Path, args: &[&str], stdin_data: Option<&[u8]>) -> Result<String, String> {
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
    if let Some(data) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(data)
                .map_err(|e| format!("向 quiet CLI 写入内容失败：{e}"))?;
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("等待 quiet CLI 结束失败：{e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&stdout) {
            if let Some(msg) = v
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
            {
                return Err(format!("Quiet CLI 报错：{msg}"));
            }
        }
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!("Quiet CLI 执行失败：{detail}"));
    }
    Ok(stdout)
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
    fn sanitizes_quiet_titles() {
        assert_eq!(sanitize_quiet_title("  a/b:c*d\n  e "), "a b c d e");
        assert_eq!(sanitize_quiet_title("   "), "未命名剪藏");
    }

    #[test]
    fn stages_spaced_and_parenthesized_local_images_and_cleans_up() {
        let base = std::env::temp_dir().join(format!(
            "fullfold_stage_unit_{}",
            std::process::id()
        ));
        let img_dir = base.join("图库 with space");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&img_dir).unwrap();
        let img1 = img_dir.join("pic (1).png");
        std::fs::write(&img1, b"fake-png").unwrap();

        let md = format!(
            "![示例]({})\n\n```md\n![]({})\n```\n",
            img1.display(),
            img1.display()
        );
        let stage_path = {
            let (rewritten, guard) = stage_images_for_quiet(&md);
            let dir = guard.as_ref().expect("应创建临时暂存目录").0.clone();
            let lines: Vec<&str> = rewritten.lines().collect();
            assert!(lines[0].starts_with("![示例]("));
            assert!(!lines[0].contains(' '));
            assert!(!lines[0].contains("(1)"));
            assert!(lines[0].ends_with(".png)"));
            // 代码块内不应被改写
            assert_eq!(lines[3], format!("![]({})", img1.display()));
            assert!(dir.is_dir());
            dir
        };
        assert!(!stage_path.exists(), "guard drop 后临时目录应自动清理");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn end_to_end_rich_doc_export_with_local_quiet_cli_if_installed() {
        use fullfold_core::{
            Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
            Fullfold,
        };

        let Some(bin) = find_quiet_bin() else {
            return;
        };
        let base = std::env::temp_dir().join(format!("fullfold_quiet_e2e_{}", std::process::id()));
        let lib_dir = base.join("lib");
        let sub_dir = lib_dir.join("inbox");
        let clip_lib = base.join("图库 with space");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(lib_dir.join(".quiet")).unwrap();
        std::fs::create_dir_all(&sub_dir).unwrap();

        // 1x1 合法 PNG data URI
        let png_b64 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

        // 通过真实 Fullfold 建库（库路径含中文与空格），并捕获含同行多图 + 链接包图 + 表格的文章
        let backend = Fullfold::open(&clip_lib).unwrap();
        let payload = CapturePayload {
            kind: CaptureKind::Article,
            source: CaptureSource {
                url: "https://example.com/multi-img".into(),
                title: "Fullfold多图导出验证".into(),
                ..Default::default()
            },
            images: vec![
                CaptureImage {
                    url: "https://cdn.example.com/a.png".into(),
                    alt: "图A".into(),
                    data_base64: Some(png_b64.into()),
                    ..Default::default()
                },
                CaptureImage {
                    url: "https://cdn.example.com/b.png".into(),
                    alt: "图B".into(),
                    data_base64: Some(png_b64.into()),
                    ..Default::default()
                },
                CaptureImage {
                    url: "https://cdn.example.com/c.png".into(),
                    alt: "图C".into(),
                    data_base64: Some(png_b64.into()),
                    ..Default::default()
                },
            ],
            article: Some(CaptureArticle {
                markdown: concat!(
                    "正文段落测试。\n\n",
                    "![](https://cdn.example.com/a.png) ![](https://cdn.example.com/b.png)\n\n",
                    "[![图C](https://cdn.example.com/c.png)](https://example.com/link)\n\n",
                    "| A | B |\n| --- | --- |\n| 1 | 2 |\n"
                )
                .into(),
                html: "<p>正文段落测试。</p>".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
        let item_id = &report.items[0];
        let exp = backend.export_quiet_markdown(item_id, true).unwrap();

        let doc_path = export_rich_doc_impl(
            &bin,
            Some(&lib_dir),
            &exp.title,
            &exp.markdown,
            "inbox",
            false,
        )
        .expect("quiet CLI 导入富文本文档应成功");
        assert!(
            doc_path.contains("Fullfold多图导出验证.xml"),
            "unexpected path: {doc_path}"
        );

        let xml_path = sub_dir.join("Fullfold多图导出验证.xml");
        assert!(xml_path.is_file(), "应生成富文本 .xml 文件");
        let xml = std::fs::read_to_string(&xml_path).unwrap();
        assert!(xml.contains("<title>Fullfold多图导出验证</title>"));
        assert!(xml.contains("<table>"));
        assert!(
            !xml.contains("![](") && !xml.contains("![图C]("),
            "不应残留未解析的 Markdown 图片语法：{xml}"
        );
        let img_count = xml.matches("<img src=\".assets/").count();
        assert_eq!(img_count, 3, "3 张图片应全部导入为 .assets/：{xml}");

        // 验证 XML 中引用的每一张 `.assets/...` 图片都真实存在于磁盘（库根或目标目录的 `.assets/`）
        let mut verified = 0usize;
        for part in xml.split("<img src=\"").skip(1) {
            if let Some(src) = part.split('"').next() {
                if src.starts_with(".assets/") {
                    let in_lib = lib_dir.join(src);
                    let in_sub = sub_dir.join(src);
                    assert!(
                        in_lib.is_file() || in_sub.is_file(),
                        "引用的资源文件未落盘：{src}（已查 {} 与 {}）",
                        in_lib.display(),
                        in_sub.display()
                    );
                    verified += 1;
                }
            }
        }
        assert_eq!(verified, 3, "应验证 3 个 .assets/ 实体图片文件");

        let _ = std::fs::remove_dir_all(&base);
    }
}
