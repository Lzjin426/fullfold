//! Quiet.md CLI 集成：自动发现本机 `quiet` 可执行文件、列举库与多级文件夹树、
//! 新建子文件夹，并通过 `quiet new --kind doc --md -` 直接导入为 Quiet 富文本文档（`.xml` + `.assets/`）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
    let clean_title = sanitize_quiet_title(title);
    let mut args = vec![
        "new",
        clean_title.as_str(),
        "--kind",
        "doc",
        "--in",
        target_in,
        "--md",
        "-",
        "--json",
    ];
    if open_after {
        args.push("--open");
    }
    let out = run_quiet(bin, &args, Some(markdown.as_bytes()))?;
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) {
        if let Some(path) = v.get("path").and_then(|x| x.as_str()) {
            return Ok(path.to_string());
        }
    }
    Ok(format!("{target_in}/{clean_title}.xml"))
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
    fn end_to_end_rich_doc_export_with_local_quiet_cli_if_installed() {
        let Some(bin) = find_quiet_bin() else {
            return;
        };
        let base = std::env::temp_dir().join(format!("fullfold_quiet_e2e_{}", std::process::id()));
        let lib_dir = base.join("lib");
        let sub_dir = lib_dir.join("inbox");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(lib_dir.join(".quiet")).unwrap();
        std::fs::create_dir_all(&sub_dir).unwrap();

        let md = "> 原文：[https://example.com](https://example.com)\n\n正文段落测试。\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n";
        let out = run_quiet(
            &bin,
            &[
                "--library",
                lib_dir.to_str().unwrap(),
                "new",
                "Fullfold导出验证",
                "--kind",
                "doc",
                "--in",
                "inbox",
                "--md",
                "-",
                "--json",
            ],
            Some(md.as_bytes()),
        )
        .expect("quiet CLI 导入富文本文档应成功");
        assert!(out.contains("Fullfold导出验证.xml"), "unexpected output: {out}");
        let xml_path = sub_dir.join("Fullfold导出验证.xml");
        assert!(xml_path.is_file(), "应生成富文本 .xml 文件");
        let xml = std::fs::read_to_string(&xml_path).unwrap();
        assert!(xml.contains("<title>Fullfold导出验证</title>"));
        assert!(xml.contains("<table>"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
