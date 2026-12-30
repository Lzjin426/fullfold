//! 跨平台系统壳层动作：在文件管理器中定位、外部打开文件/目录、校验并打开网页链接。

use std::io;
use std::path::Path;

#[cfg(not(target_family = "wasm"))]
use super::process;

/// 严格校验外部链接：仅允许 `http://` 与 `https://`，拦截危险协议与控制/注入字符。
pub(crate) fn validate_http_url(raw: &str) -> io::Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, crate::i18n::t("链接为空")));
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::t("仅允许打开 http:// 或 https:// 链接"),
        ));
    };
    if rest.is_empty() || rest.starts_with('/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::t("链接缺少有效主机名"),
        ));
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '"' | '<' | '>' | '`' | '|' | '^' | '\\')
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::t("链接包含非法控制或壳层字符"),
        ));
    }
    Ok(trimmed.to_string())
}

/// 为用户在信息栏手动输入的网址补全 `https://` 前缀（已有其他危险协议时拒绝补全）。
pub(crate) fn normalize_user_http_url(raw: &str) -> io::Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, crate::i18n::t("链接为空")));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return validate_http_url(trimmed);
    }
    // 明确携带其他 scheme（如 `file://`、`javascript:`、`ms-msdt:`）时交给校验器直接拒绝，
    // 但允许 `host:8080/path` 这类带端口的裸主机名补全 `https://`。
    let prefix = trimmed.split(['/', '?', '#']).next().unwrap_or("");
    if let Some((before_colon, after_colon)) = prefix.split_once(':') {
        let is_port = !after_colon.is_empty() && after_colon.chars().all(|c| c.is_ascii_digit());
        if !is_port || before_colon.is_empty() {
            return validate_http_url(trimmed);
        }
    }
    validate_http_url(&format!("https://{trimmed}"))
}

/// 隔离验收用的壳层动作记录：设置 `FULLFOLD_SHELL_RECORD` 时把动作与目标路径追加到 JSONL，
/// 不拉起前台应用；只编入 devtools 构建，生产版本没有这个分支。
#[cfg(all(feature = "devtools", not(target_family = "wasm")))]
fn record_shell_action(action: &str, path: &Path) -> bool {
    let Ok(record_path) = std::env::var("FULLFOLD_SHELL_RECORD") else {
        return false;
    };
    if record_path.trim().is_empty() {
        return false;
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(record_path)
    else {
        return false;
    };
    use std::io::Write;
    let line = serde_json::json!({
        "action": action,
        "path": path.to_string_lossy(),
    });
    let _ = writeln!(file, "{line}");
    true
}

/// 在系统文件管理器中定位并选中指定文件（macOS `open -R` / Windows `explorer /select` / Linux `xdg-open`）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn reveal_in_file_manager(path: &Path) -> io::Result<()> {
    #[cfg(feature = "devtools")]
    if record_shell_action("reveal", path) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = process::new_command("open");
        cmd.arg("-R").arg(path);
        process::spawn_detached(&mut cmd)
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = process::new_command("explorer");
        // raw_arg 让 `/select,"含空格的完整路径"` 原样传给资源管理器，避免被再次加引号。
        cmd.raw_arg(format!("/select,\"{}\"", path.display()));
        process::spawn_detached(&mut cmd)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let target = path.parent().unwrap_or(path);
        let mut cmd = process::new_command("xdg-open");
        cmd.arg(target);
        process::spawn_detached(&mut cmd)
    }
}

#[cfg(target_family = "wasm")]
pub(crate) fn reveal_in_file_manager(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// 用系统默认程序打开网页链接（严格校验 `http://` / `https://` 防协议与壳层注入）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn open_url(url: &str) -> io::Result<()> {
    let validated = validate_http_url(url)?;
    #[cfg(target_os = "macos")]
    {
        let mut cmd = process::new_command("open");
        cmd.arg(&validated);
        process::spawn_detached(&mut cmd)
    }
    #[cfg(target_os = "windows")]
    {
        // 通过 rundll32 url.dll,FileProtocolHandler 拉起默认浏览器，绕过 cmd.exe 对 `&`/`%` 的解析。
        let mut cmd = process::new_command("rundll32");
        cmd.arg("url.dll,FileProtocolHandler").arg(&validated);
        process::spawn_detached(&mut cmd)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let mut cmd = process::new_command("xdg-open");
        cmd.arg(&validated);
        process::spawn_detached(&mut cmd)
    }
}

#[cfg(target_family = "wasm")]
pub(crate) fn open_url(url: &str) -> io::Result<()> {
    let _ = validate_http_url(url)?;
    Ok(())
}

/// 严格校验 Obsidian 自定义协议链接（仅 `obsidian://`，拦截控制/空白/引号等壳层字符）。
fn validate_obsidian_uri(raw: &str) -> io::Result<String> {
    let trimmed = raw.trim();
    if !trimmed
        .get(..11)
        .is_some_and(|head| head.eq_ignore_ascii_case("obsidian://"))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::t("仅允许打开 obsidian:// 链接"),
        ));
    }
    if trimmed.chars().any(|c| {
        c.is_control() || c.is_whitespace() || matches!(c, '"' | '<' | '>' | '`' | '|' | '^' | '\\')
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Obsidian 链接包含非法字符",
        ));
    }
    Ok(trimmed.to_string())
}

/// 用系统协议处理器打开 `obsidian://open?...` 链接。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn open_obsidian_uri(uri: &str) -> io::Result<()> {
    let validated = validate_obsidian_uri(uri)?;
    #[cfg(target_os = "macos")]
    {
        let mut cmd = process::new_command("open");
        cmd.arg(&validated);
        process::spawn_detached(&mut cmd)
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = process::new_command("rundll32");
        cmd.arg("url.dll,FileProtocolHandler").arg(&validated);
        process::spawn_detached(&mut cmd)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let mut cmd = process::new_command("xdg-open");
        cmd.arg(&validated);
        process::spawn_detached(&mut cmd)
    }
}

#[cfg(target_family = "wasm")]
pub(crate) fn open_obsidian_uri(uri: &str) -> io::Result<()> {
    let _ = validate_obsidian_uri(uri)?;
    Ok(())
}

/// 用系统默认程序打开本地文件或直接打开目录。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn open_path(path: &Path) -> io::Result<()> {
    #[cfg(feature = "devtools")]
    if record_shell_action("open", path) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = process::new_command("open");
        cmd.arg(path);
        process::spawn_detached(&mut cmd)
    }
    #[cfg(target_os = "windows")]
    {
        if path.is_dir() {
            let mut cmd = process::new_command("explorer");
            cmd.arg(path);
            process::spawn_detached(&mut cmd)
        } else {
            let mut cmd = process::new_command("cmd");
            cmd.args(["/C", "start", ""]).arg(path);
            process::spawn_detached(&mut cmd)
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let mut cmd = process::new_command("xdg-open");
        cmd.arg(path);
        process::spawn_detached(&mut cmd)
    }
}

#[cfg(target_family = "wasm")]
pub(crate) fn open_path(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// 打开 macOS 系统设置里的「照片」隐私权限页面（iCloud 照片授权引导）。
#[cfg(target_os = "macos")]
pub(crate) fn open_photos_privacy_settings() -> io::Result<()> {
    const PHOTOS_PRIVACY_PANE: &str =
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Photos";
    let mut cmd = process::new_command("open");
    cmd.arg(PHOTOS_PRIVACY_PANE);
    process::spawn_detached(&mut cmd)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn open_photos_privacy_settings() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "仅 macOS 支持 iCloud 照片权限设置",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_http_url_allows_standard_http_and_https() {
        assert_eq!(
            validate_http_url("  https://example.com/a?x=1&y=%20#top  ").unwrap(),
            "https://example.com/a?x=1&y=%20#top"
        );
        assert_eq!(
            validate_http_url("HTTP://EXAMPLE.COM/path").unwrap(),
            "HTTP://EXAMPLE.COM/path"
        );
    }

    #[test]
    fn validate_http_url_rejects_dangerous_schemes_and_injection() {
        for bad in [
            "",
            "   ",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ms-msdt:/id",
            "cmd:/c calc",
            "https://",
            "https:///no-host",
            "https://example.com/a\n--flag",
            "https://example.com/a b",
            "https://example.com/\"&calc",
            "https://example.com/|calc",
            "https://example.com/`id`",
        ] {
            assert!(validate_http_url(bad).is_err(), "应拒绝非法链接：{bad:?}");
        }
    }

    #[test]
    fn normalize_user_http_url_prepends_https_only_for_schemeless_hosts() {
        assert_eq!(
            normalize_user_http_url("example.com/docs").unwrap(),
            "https://example.com/docs"
        );
        assert_eq!(
            normalize_user_http_url("localhost:3000/test").unwrap(),
            "https://localhost:3000/test"
        );
        assert!(normalize_user_http_url("javascript:alert(1)").is_err());
        assert!(normalize_user_http_url("file:///etc/passwd").is_err());
    }
}
