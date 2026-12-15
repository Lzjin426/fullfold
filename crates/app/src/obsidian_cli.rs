//! Obsidian 1.12+ 官方 CLI 的保守封装。
//!
//! 只做三件事：定位 `obsidian` 可执行文件、带短超时探测 CLI 是否在线、通过
//! `create` / `append` / `open` 创建并校验笔记。任何失败都原样返回错误，由上层
//! 无感回退到安全直写。Windows 子进程一律走 `platform::process`（自动 `CREATE_NO_WINDOW`）。

use std::path::{Path, PathBuf};
use std::time::Duration;

/// CLI 探测超时：应用没开 / CLI 未开启时不拖住导出流程。
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// 单条 CLI 指令超时。
pub(crate) const RUN_TIMEOUT: Duration = Duration::from_secs(30);
/// 单次 `content=` 参数的最大字符数（远低于 Windows 32K 命令行上限）。
pub(crate) const CONTENT_CHUNK_CHARS: usize = 6000;

/// 查找本机官方 Obsidian CLI。
///
/// - 环境变量 `FULLFOLD_OBSIDIAN_CLI=off` 可显式禁用（测试与隔离截图用）；
/// - Windows 只认 `Obsidian.com`（控制台重定向器），绝不直接启动 `Obsidian.exe` 弹窗；
/// - macOS / Linux 认 `obsidian`。
pub(crate) fn find_obsidian_cli() -> Option<PathBuf> {
    if let Some(override_val) = std::env::var_os("FULLFOLD_OBSIDIAN_CLI") {
        let text = override_val.to_string_lossy().trim().to_string();
        let lower = text.to_ascii_lowercase();
        if matches!(lower.as_str(), "off" | "0" | "false" | "none" | "disabled") {
            return None;
        }
        if !text.is_empty() {
            let path = PathBuf::from(&text);
            if path.is_file() {
                return Some(path);
            }
            if let Some(found) = find_in_path(&text) {
                return Some(found);
            }
            return None;
        }
    }
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["Obsidian.com"]
    } else {
        &["obsidian"]
    };
    for name in names {
        if let Some(found) = find_in_path(name) {
            return Some(found);
        }
    }
    #[cfg(target_os = "windows")]
    {
        // 用户级安装（%LOCALAPPDATA%\Obsidian 或 \Programs\Obsidian）常不在 PATH。
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            for candidate in [
                local.join("Obsidian").join("Obsidian.com"),
                local
                    .join("Programs")
                    .join("Obsidian")
                    .join("Obsidian.com"),
            ] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        for base in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(base) {
                let candidate = PathBuf::from(dir).join("Obsidian").join("Obsidian.com");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

#[cfg(not(target_family = "wasm"))]
fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(target_family = "wasm")]
fn find_in_path(_name: &str) -> Option<PathBuf> {
    None
}

/// 类型别名：测试可注入 mock 运行器。
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) type CliRunner<'a> =
    dyn Fn(&Path, &Path, &[String], Duration) -> Result<String, String> + 'a;

/// 探测 CLI 是否在线：执行 `obsidian version`，2 秒超时。
pub(crate) fn cli_live(bin: &Path) -> bool {
    #[cfg(not(target_family = "wasm"))]
    {
        let args = vec!["version".to_string()];
        match run_cli(None, bin, &args, PROBE_TIMEOUT) {
            Ok(_) => true,
            Err(_) => false,
        }
    }
    #[cfg(target_family = "wasm")]
    {
        let _ = bin;
        false
    }
}

/// 通过官方 CLI 创建笔记并校验落盘内容。
///
/// 长文按块 `create` + 多次 `append`；任何一条失败或最终内容不一致都返回错误，
/// 由调用方删除本文件并回退安全直写。
pub(crate) fn create_note(
    bin: &Path,
    vault_root: &Path,
    note_rel_no_ext: &str,
    markdown: &str,
) -> Result<(), String> {
    #[cfg(not(target_family = "wasm"))]
    {
        let runner = |cwd: &Path, bin: &Path, args: &[String], timeout: Duration| {
            run_cli(Some(cwd), bin, args, timeout)
        };
        create_note_with(&runner, bin, vault_root, note_rel_no_ext, markdown)
    }
    #[cfg(target_family = "wasm")]
    {
        let _ = (bin, vault_root, note_rel_no_ext, markdown);
        Err(crate::i18n::t("网页演示版不支持 Obsidian CLI").to_string())
    }
}

/// 可注入运行器的 CLI 创建实现（便于单元测试 mock 成功 / 失败路径）。
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn create_note_with(
    runner: &CliRunner<'_>,
    bin: &Path,
    vault_root: &Path,
    note_rel_no_ext: &str,
    markdown: &str,
) -> Result<(), String> {
    let note_path = vault_root.join(format!("{note_rel_no_ext}.md"));
    if note_path.exists() {
        return Err(crate::i18n::t("目标笔记已存在").to_string());
    }
    let chunks = chunk_markdown(markdown, CONTENT_CHUNK_CHARS);
    if chunks.is_empty() {
        let args = vec![
            "create".to_string(),
            format!("path={note_rel_no_ext}"),
            "content=".to_string(),
        ];
        runner(vault_root, bin, &args, RUN_TIMEOUT)?;
    } else {
        let first = vec![
            "create".to_string(),
            format!("path={note_rel_no_ext}"),
            format!("content={}", chunks[0]),
        ];
        if let Err(e) = runner(vault_root, bin, &first, RUN_TIMEOUT) {
            cleanup_partial(&note_path);
            return Err(e);
        }
        for chunk in chunks.iter().skip(1) {
            let args = vec![
                "append".to_string(),
                format!("path={note_rel_no_ext}.md"),
                format!("content={chunk}"),
            ];
            if let Err(e) = runner(vault_root, bin, &args, RUN_TIMEOUT) {
                cleanup_partial(&note_path);
                return Err(e);
            }
        }
    }
    let written = std::fs::read_to_string(&note_path)
        .map_err(|e| crate::i18n::tf("CLI 未生成目标笔记：{e}", &[("e", format!("{}", e))]))?;
    if normalize_newlines(&written) != normalize_newlines(markdown) {
        cleanup_partial(&note_path);
        return Err(crate::i18n::t("CLI 写入内容与预期不一致").to_string());
    }
    Ok(())
}

fn cleanup_partial(note_path: &Path) {
    // 只清理本次唯一命名的目标文件，绝不碰库内其它内容。
    let _ = std::fs::remove_file(note_path);
}

/// 通过官方 CLI 打开已创建的笔记（`open path=...`，工作目录为库根）。
pub(crate) fn open_note(
    bin: &Path,
    vault_root: &Path,
    note_rel: &str,
) -> Result<(), String> {
    #[cfg(not(target_family = "wasm"))]
    {
        let args = vec!["open".to_string(), format!("path={note_rel}")];
        run_cli(Some(vault_root), bin, &args, RUN_TIMEOUT).map(|_| ())
    }
    #[cfg(target_family = "wasm")]
    {
        let _ = (bin, vault_root, note_rel);
        Err(crate::i18n::t("网页演示版不支持 Obsidian CLI").to_string())
    }
}

/// 生成 `obsidian://open?vault=...&file=...`，对查询参数做标准百分号编码。
pub(crate) fn obsidian_open_uri(vault_name: &str, note_rel: &str) -> String {
    let note_without_ext = note_rel.strip_suffix(".md").unwrap_or(note_rel);
    format!(
        "obsidian://open?vault={}&file={}",
        percent_encode_component(vault_name),
        percent_encode_component(note_without_ext)
    )
}

fn percent_encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for byte in text.as_bytes() {
        let ch = *byte as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// 按字符数切块，尽量在换行处断开，保证拼回后与原文逐字节一致。
pub(crate) fn chunk_markdown(markdown: &str, max_chars: usize) -> Vec<String> {
    if markdown.is_empty() {
        return Vec::new();
    }
    let limit = max_chars.max(1);
    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut count = 0usize;
    for ch in markdown.chars() {
        current.push(ch);
        count += 1;
        if count >= limit {
            chunks.push(std::mem::take(&mut current));
            count = 0;
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(not(target_family = "wasm"))]
fn run_cli(
    cwd: Option<&Path>,
    bin: &Path,
    args: &[String],
    timeout: Duration,
) -> Result<String, String> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let captured = crate::platform::process::run_capture_in(cwd, bin, &refs, None, timeout)
        .map_err(|err| match err {
            crate::platform::process::CaptureError::Spawn(e) => crate::i18n::tf("无法启动 Obsidian CLI：{e}", &[("e", format!("{}", e))]),
            crate::platform::process::CaptureError::Timeout(t) => {
                crate::i18n::tf("Obsidian CLI 响应超时（{} 秒）", &[("0", format!("{}", t.as_secs()))])
            }
            crate::platform::process::CaptureError::Wait(e) => {
                crate::i18n::tf("等待 Obsidian CLI 结束失败：{e}", &[("e", format!("{}", e))])
            }
        })?;
    let stdout = String::from_utf8_lossy(&captured.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&captured.stderr).trim().to_string();
    if !captured.status.success() {
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        return Err(if msg.is_empty() {
            crate::i18n::t("Obsidian CLI 返回非零退出码").to_string()
        } else {
            msg
        });
    }
    Ok(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn chunks_reassemble_exactly_for_unicode_markdown() {
        let text = "第一段 🦛\n\n".repeat(40) + "尾部";
        let chunks = chunk_markdown(&text, 37);
        assert!(chunks.len() > 2);
        assert_eq!(chunks.concat(), text);
        assert!(chunks.iter().all(|c| c.chars().count() <= 37));
        assert!(chunk_markdown("", 10).is_empty());
    }

    #[test]
    fn obsidian_uri_percent_encodes_vault_and_file() {
        let uri = obsidian_open_uri("Second Brain", "Inbox/Clippings/笔记 1.md");
        assert_eq!(
            uri,
            "obsidian://open?vault=Second%20Brain&file=Inbox%2FClippings%2F%E7%AC%94%E8%AE%B0%201"
        );
    }

    #[test]
    fn mock_cli_success_writes_chunks_and_verifies_content() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("Vault");
        std::fs::create_dir_all(&vault).unwrap();
        let calls = RefCell::new(Vec::<String>::new());
        let runner = |cwd: &Path, _bin: &Path, args: &[String], _t: Duration| {
            let cmd = args.first().cloned().unwrap_or_default();
            let path_arg = args
                .iter()
                .find_map(|a| a.strip_prefix("path="))
                .unwrap_or("")
                .to_string();
            let content = args
                .iter()
                .find_map(|a| a.strip_prefix("content="))
                .unwrap_or("")
                .to_string();
            calls.borrow_mut().push(cmd.clone());
            let mut target = cwd.join(&path_arg);
            if target.extension().is_none() {
                target.set_extension("md");
            }
            match cmd.as_str() {
                "create" => {
                    if let Some(parent) = target.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                    }
                    std::fs::write(&target, content).map_err(|e| e.to_string())?;
                }
                "append" => {
                    let mut existing = std::fs::read_to_string(&target).map_err(|e| e.to_string())?;
                    existing.push_str(&content);
                    std::fs::write(&target, existing).map_err(|e| e.to_string())?;
                }
                other => return Err(format!("unexpected {other}")),
            }
            Ok(String::new())
        };
        let markdown = "---\ntitle: \"x\"\n---\n\n".to_string()
            + &"正文".repeat(CONTENT_CHUNK_CHARS / 2);
        create_note_with(
            &runner,
            Path::new("obsidian"),
            &vault,
            "Inbox/note",
            &markdown,
        )
        .unwrap();
        let written = std::fs::read_to_string(vault.join("Inbox").join("note.md")).unwrap();
        assert_eq!(written, markdown);
        let log = calls.borrow();
        assert_eq!(log[0], "create");
        assert!(log.len() >= 2);
        assert!(log[1..].iter().all(|c| c == "append"));
    }

    #[test]
    fn mock_cli_failure_cleans_partial_and_reports_error() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("Vault");
        std::fs::create_dir_all(&vault).unwrap();
        let calls = AtomicUsize::new(0);
        let runner = |cwd: &Path, _bin: &Path, args: &[String], _t: Duration| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                let path_arg = args
                    .iter()
                    .find_map(|a| a.strip_prefix("path="))
                    .unwrap_or("");
                let target = cwd.join(format!("{path_arg}.md"));
                let _ = std::fs::write(&target, "partial");
                Ok(String::new())
            } else {
                Err("cli disabled".to_string())
            }
        };
        let markdown = "字".repeat(CONTENT_CHUNK_CHARS + 5);
        let err = create_note_with(&runner, Path::new("obsidian"), &vault, "note", &markdown)
            .unwrap_err();
        assert!(err.contains("cli disabled"));
        assert!(!vault.join("note.md").exists());
    }

    #[test]
    fn mock_cli_mismatched_content_is_treated_as_failure() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("Vault");
        std::fs::create_dir_all(&vault).unwrap();
        let runner = |cwd: &Path, _bin: &Path, args: &[String], _t: Duration| {
            let path_arg = args
                .iter()
                .find_map(|a| a.strip_prefix("path="))
                .unwrap_or("");
            std::fs::write(cwd.join(format!("{path_arg}.md")), "wrong").unwrap();
            Ok(String::new())
        };
        let err = create_note_with(&runner, Path::new("obsidian"), &vault, "note", "expected")
            .unwrap_err();
        assert!(err.contains("不一致"), "{err}");
        assert!(!vault.join("note.md").exists());
    }
}
