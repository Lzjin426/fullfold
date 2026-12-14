//! 视频登录态：结构化 Cookie、临时 `0600` Netscape `cookies.txt` 与逐跳匹配。
//!
//! 会话只存在内存里（桥侧 30 分钟 TTL）；需要交给 `yt-dlp` 时写成用户私有临时目录
//! 下的标准 Netscape 7 列文件，进程结束或守卫 `Drop` 时零覆写并删除。
//! 直链 HTTP 下载则按请求 URL 的 host / path / scheme 逐跳筛选 Cookie，
//! 绝不把登录态带到无关域。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// 临时 cookie 文件默认目录名（位于用户私有临时目录下）。
pub const COOKIE_TMP_DIR: &str = "fullfold-video-cookies";
/// 孤儿临时文件清理阈值：超过 2 小时的残留直接删除。
const ORPHAN_MAX_AGE: Duration = Duration::from_secs(2 * 60 * 60);

/// 结构化 Cookie；字段与浏览器 `cookies` API 对齐，只保留下载需要的部分。
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct StructuredCookie {
    /// Cookie 域（可带前导点表示共享子域）。
    pub domain: String,
    /// 是否仅限该主机（浏览器 `hostOnly`）。
    #[serde(default)]
    pub host_only: bool,
    /// 生效路径。
    #[serde(default = "default_cookie_path")]
    pub path: String,
    /// 是否仅 HTTPS。
    #[serde(default)]
    pub secure: bool,
    /// 过期时间（unix 秒，可带小数）；会话 Cookie 为 `None`。
    #[serde(default)]
    pub expiration_date: Option<f64>,
    /// Cookie 名。
    pub name: String,
    /// Cookie 值；Debug 一律脱敏。
    pub value: String,
}

fn default_cookie_path() -> String {
    "/".to_string()
}

impl std::fmt::Debug for StructuredCookie {
    /// 手写 Debug：值一律脱敏，避免日志 / panic 信息泄露登录态。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StructuredCookie")
            .field("domain", &self.domain)
            .field("host_only", &self.host_only)
            .field("path", &self.path)
            .field("secure", &self.secure)
            .field("expiration_date", &self.expiration_date)
            .field("name", &self.name)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

impl StructuredCookie {
    /// 规范化域：统一小写、非 host-only 时确保前导点；控制字符一律拒绝。
    fn normalized_domain(&self) -> Option<String> {
        let domain = sanitize_field(self.domain.trim().trim_start_matches('.'))?;
        if domain.is_empty() {
            return None;
        }
        let domain = domain.to_ascii_lowercase();
        if self.host_only {
            Some(domain)
        } else {
            Some(format!(".{domain}"))
        }
    }

    /// 是否匹配给定 URL（host / path / secure / 过期全部满足）。
    fn matches_url(&self, url: &url::Url, now_secs: u64) -> bool {
        if self.secure && url.scheme() != "https" {
            return false;
        }
        let Some(domain) = self.normalized_domain() else {
            return false;
        };
        let bare = domain.trim_start_matches('.');
        let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
            return false;
        };
        let host_ok = if self.host_only {
            host == bare
        } else {
            host == bare || host.ends_with(&domain)
        };
        if !host_ok {
            return false;
        }
        if let Some(expiry) = self.expiration_date
            && expiry.is_finite()
            && expiry > 0.0
            && expiry as u64 <= now_secs
        {
            return false;
        }
        let path = if self.path.trim().is_empty() {
            "/"
        } else {
            self.path.trim()
        };
        path_matches(url.path(), path)
    }
}

/// RFC 6265 的路径前缀匹配：`/a` 匹配 `/a`、`/a/b`，不匹配 `/ab`。
fn path_matches(request_path: &str, cookie_path: &str) -> bool {
    if cookie_path == "/" {
        return true;
    }
    let request_path = if request_path.is_empty() {
        "/"
    } else {
        request_path
    };
    if request_path == cookie_path {
        return true;
    }
    request_path
        .strip_prefix(cookie_path)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// 字段清洗：拒绝制表符、换行与其它控制字符（防止 Netscape 文件注入）。
fn sanitize_field(value: &str) -> Option<&str> {
    (!value.is_empty() && !value.chars().any(char::is_control)).then_some(value)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// 按 URL 筛选匹配的 Cookie，拼成 `Cookie` 请求头；无匹配返回 `None`。
///
/// 逐跳重定向必须对每一跳的新 URL 重新调用，绝不跨域泄露。
pub fn cookie_header_for_url(cookies: &[StructuredCookie], url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let now = now_secs();
    let mut parts: Vec<String> = Vec::new();
    for cookie in cookies {
        let Some(name) = sanitize_field(cookie.name.trim()) else {
            continue;
        };
        let Some(value) = sanitize_field(cookie.value.as_str()) else {
            continue;
        };
        if !cookie.matches_url(&parsed, now) {
            continue;
        }
        parts.push(format!("{name}={value}"));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// 旧 `cookie_header` 兜底：把 `a=1; b=2` 拆成结构化 Cookie，域取来源页主域。
pub fn cookies_from_header(header: &str, page_url: Option<&str>) -> Vec<StructuredCookie> {
    let Some(domain) = page_url.and_then(base_domain_of) else {
        return Vec::new();
    };
    header
        .split(';')
        .filter_map(|pair| {
            let (name, value) = pair.split_once('=')?;
            let name = name.trim();
            let value = value.trim();
            if name.is_empty() || sanitize_field(name).is_none() || sanitize_field(value).is_none() {
                return None;
            }
            Some(StructuredCookie {
                domain: domain.clone(),
                host_only: false,
                path: "/".to_string(),
                secure: true,
                expiration_date: None,
                name: name.to_string(),
                value: value.to_string(),
            })
        })
        .collect()
}

/// 来源页的「主域」：取主机名最后两段（够覆盖 x.com / weibo.com / xiaohongshu.com 等）。
fn base_domain_of(page_url: &str) -> Option<String> {
    let host = url::Url::parse(page_url.trim())
        .ok()?
        .host_str()?
        .to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() || !host.contains('.') {
        return Some(host);
    }
    let mut labels: Vec<&str> = host.split('.').collect();
    let keep = labels.len().saturating_sub(2);
    labels.drain(..keep);
    Some(labels.join("."))
}

/// 生成 Netscape 7 列格式内容；没有任何可写 Cookie 时返回 `None`。
pub fn netscape_contents(
    cookies: &[StructuredCookie],
    legacy_header: Option<&str>,
    page_url: Option<&str>,
) -> Option<String> {
    let mut lines: Vec<String> = cookies.iter().filter_map(netscape_line).collect();
    if lines.is_empty()
        && let Some(header) = legacy_header.map(str::trim).filter(|value| !value.is_empty())
    {
        lines = cookies_from_header(header, page_url)
            .iter()
            .filter_map(netscape_line)
            .collect();
    }
    if lines.is_empty() {
        return None;
    }
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
    Some(out)
}

/// 一条 Cookie 的 Netscape 7 列行；含控制字符时整条丢弃（防注入）。
fn netscape_line(cookie: &StructuredCookie) -> Option<String> {
    let domain = cookie.normalized_domain()?;
    let name = sanitize_field(cookie.name.trim())?;
    let value = sanitize_field(cookie.value.as_str())?;
    let path = sanitize_field(cookie.path.trim()).unwrap_or("/");
    let path = if path.is_empty() { "/" } else { path };
    let expiry = cookie
        .expiration_date
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| value as u64)
        .unwrap_or(0);
    Some(format!(
        "{domain}\t{}\t{path}\t{}\t{expiry}\t{name}\t{value}",
        if cookie.host_only { "FALSE" } else { "TRUE" },
        if cookie.secure { "TRUE" } else { "FALSE" },
    ))
}

/// `0600` 临时 cookies.txt 的 RAII 守卫：`Drop` 时零覆写并删除。
pub struct TempCookieFile {
    path: Option<PathBuf>,
}

impl TempCookieFile {
    /// 在默认私有临时目录创建；无 Cookie 时返回 `None`（调用方照常无凭据下载）。
    pub fn create(
        cookies: &[StructuredCookie],
        legacy_header: Option<&str>,
        page_url: Option<&str>,
    ) -> std::io::Result<Option<Self>> {
        let dir = std::env::temp_dir().join(COOKIE_TMP_DIR);
        Self::create_in(&dir, cookies, legacy_header, page_url)
    }

    /// 指定目录创建（测试与自定义私有目录用）；顺手清理超过 2 小时的孤儿文件。
    pub fn create_in(
        dir: &Path,
        cookies: &[StructuredCookie],
        legacy_header: Option<&str>,
        page_url: Option<&str>,
    ) -> std::io::Result<Option<Self>> {
        let Some(contents) = netscape_contents(cookies, legacy_header, page_url) else {
            return Ok(None);
        };
        prepare_private_dir(dir)?;
        cleanup_orphans(dir);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        // 文件名带全局递增序号：并发创建天然不撞名；万一撞上就换号重试。
        for _ in 0..8 {
            let seq = COOKIE_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!(
                "cookies-{}-{}-{seq}.txt",
                std::process::id(),
                now_nanos()
            ));
            match options.open(&path) {
                Ok(mut file) => {
                    file.write_all(contents.as_bytes())?;
                    file.flush()?;
                    return Ok(Some(Self { path: Some(path) }));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "无法创建唯一的临时 cookies 文件",
        ))
    }

    /// 临时文件路径；未写文件时为 `None`。
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

/// 清理超过 2 小时的孤儿临时文件（崩溃遗留）；只碰本模块命名的普通文件。
fn cleanup_orphans(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with("cookies-") || !name.ends_with(".txt") {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > ORPHAN_MAX_AGE);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

static COOKIE_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Unix 上 `O_NOFOLLOW`：打开临时文件时拒绝符号链接，防被替换后覆写他人文件。
#[cfg(unix)]
const O_NOFOLLOW: i32 = if cfg!(target_os = "macos") {
    0x100
} else {
    0o400000
};

/// 创建并校验用户私有临时目录：必须是当前用户所有、非符号链接、权限 0o700。
#[cfg(unix)]
fn prepare_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        return verify_private_dir(dir, &meta);
    }
    match std::fs::create_dir(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = std::fs::symlink_metadata(dir)?;
            return verify_private_dir(dir, &meta);
        }
        Err(error) => return Err(error),
    }
    let meta = std::fs::symlink_metadata(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    verify_private_dir(dir, &meta)
}

#[cfg(unix)]
fn verify_private_dir(dir: &Path, meta: &std::fs::Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if meta.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "临时 cookies 目录不能是符号链接",
        ));
    }
    if !meta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "临时 cookies 路径不是目录",
        ));
    }
    if let Some(uid) = current_uid()
        && meta.uid() != uid
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "临时 cookies 目录不属于当前用户",
        ));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// 当前用户 UID：标准库不直接暴露，走一次 `id -u` 并缓存。
#[cfg(unix)]
fn current_uid() -> Option<u32> {
    static UID: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *UID.get_or_init(|| {
        let output = std::process::Command::new("id").arg("-u").output().ok()?;
        String::from_utf8_lossy(&output.stdout).trim().parse().ok()
    })
}

#[cfg(not(unix))]
fn prepare_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

impl Drop for TempCookieFile {
    fn drop(&mut self) {
        let Some(path) = self.path.take() else {
            return;
        };
        let mut options = std::fs::OpenOptions::new();
        options.write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(O_NOFOLLOW);
        }
        if let Ok(mut file) = options.open(&path) {
            if let Ok(meta) = file.metadata() {
                let zeros = vec![0u8; meta.len().min(64 * 1024) as usize];
                let mut left = meta.len();
                while left > 0 {
                    let chunk = zeros.len().min(left as usize);
                    if file.write_all(&zeros[..chunk]).is_err() {
                        break;
                    }
                    left -= chunk as u64;
                }
                let _ = file.flush();
            }
        }
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(domain: &str, host_only: bool, path: &str, secure: bool, name: &str, value: &str) -> StructuredCookie {
        StructuredCookie {
            domain: domain.to_string(),
            host_only,
            path: path.to_string(),
            secure,
            expiration_date: None,
            name: name.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn netscape_file_has_header_and_seven_columns() {
        let cookies = vec![
            cookie("xiaohongshu.com", false, "/", true, "web_session", "SECRET"),
            cookie("www.xiaohongshu.com", true, "/api", false, "a1", "v1"),
        ];
        let text = netscape_contents(&cookies, None, None).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("# Netscape HTTP Cookie File"));
        let first = lines.next().unwrap();
        let cols: Vec<&str> = first.split('\t').collect();
        assert_eq!(cols.len(), 7, "必须是标准 7 列：{first}");
        assert_eq!(cols[0], ".xiaohongshu.com", "非 host-only 必须补前导点");
        assert_eq!(cols[1], "TRUE");
        assert_eq!(cols[2], "/");
        assert_eq!(cols[3], "TRUE");
        assert_eq!(cols[4], "0");
        assert_eq!(cols[5], "web_session");
        assert_eq!(cols[6], "SECRET");
        let second = lines.next().unwrap();
        let cols: Vec<&str> = second.split('\t').collect();
        assert_eq!(cols[0], "www.xiaohongshu.com");
        assert_eq!(cols[1], "FALSE");
    }

    #[test]
    fn domain_is_lowercased_in_netscape_output() {
        let text = netscape_contents(
            &[cookie("WWW.Xiaohongshu.COM", false, "/", true, "a", "1")],
            None,
            None,
        )
        .unwrap();
        assert!(text.contains(".www.xiaohongshu.com\tTRUE"), "{text}");
        assert!(!text.contains("Xiaohongshu"), "域必须统一小写：{text}");
    }

    #[test]
    fn netscape_file_falls_back_to_legacy_header_domain() {
        let text = netscape_contents(&[], Some("sid=abc; uid=42"), Some("https://www.xiaohongshu.com/explore/1"))
            .expect("旧 cookie_header 必须能兜底");
        assert!(text.contains(".xiaohongshu.com\tTRUE\t/\tTRUE\t0\tsid\tabc"), "{text}");
        assert!(text.contains("\tuid\t42"));
        assert!(netscape_contents(&[], None, None).is_none());
    }

    #[test]
    fn netscape_drops_control_characters_to_prevent_injection() {
        let mut evil = cookie("example.com", false, "/", false, "a", "v");
        evil.value = "v\n.evil.com\tTRUE\t/\tFALSE\t0\tx\ty".to_string();
        let text = netscape_contents(&[evil], None, None);
        assert!(text.is_none(), "控制字符必须整条丢弃：{text:?}");
    }

    #[test]
    fn temp_cookie_file_is_private_and_removed_with_zeroed_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let cookie_dir = dir.path().join("cookies");
        let guard = TempCookieFile::create_in(
            &cookie_dir,
            &[cookie("example.com", false, "/", true, "sid", "SECRET")],
            None,
            None,
        )
        .unwrap()
        .expect("有 Cookie 时必须写文件");
        let path = guard.path().unwrap().to_path_buf();
        assert!(path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "临时 cookies.txt 必须是 0600");
        }
        drop(guard);
        assert!(!path.exists(), "Drop 后必须删除临时文件");
        let leftovers: Vec<_> = std::fs::read_dir(&cookie_dir).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "不得残留 cookies 文件");
    }

    #[cfg(unix)]
    #[test]
    fn temp_cookie_file_drop_zeroes_content_before_delete() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cookie_dir = dir.path().join("cookies");
        let guard = TempCookieFile::create_in(
            &cookie_dir,
            &[cookie("example.com", false, "/", true, "sid", "SECRET-VALUE")],
            None,
            None,
        )
        .unwrap()
        .expect("有 Cookie 时必须写文件");
        let path = guard.path().unwrap().to_path_buf();
        let len = std::fs::metadata(&path).unwrap().len();
        // 取消目录写权限：Drop 里 remove_file 会失败，文件留下供检查。
        std::fs::set_permissions(&cookie_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        drop(guard);
        let bytes = std::fs::read(&path).expect("删除失败时文件应仍在");
        assert_eq!(bytes.len() as u64, len);
        assert!(bytes.iter().all(|byte| *byte == 0), "Drop 必须先零覆写内容");
        std::fs::set_permissions(&cookie_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn temp_cookie_file_cleans_orphans() {
        let dir = tempfile::tempdir().unwrap();
        let orphan = dir.path().join("cookies-old.txt");
        std::fs::write(&orphan, b"old").unwrap();
        let unrelated = dir.path().join("notes.txt");
        std::fs::write(&unrelated, b"keep me").unwrap();
        let old = SystemTime::now() - Duration::from_secs(3 * 60 * 60);
        for path in [&orphan, &unrelated] {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(old).unwrap();
        }
        let guard = TempCookieFile::create_in(
            dir.path(),
            &[cookie("example.com", false, "/", false, "a", "1")],
            None,
            None,
        )
        .unwrap();
        assert!(!orphan.exists(), "超过 2 小时的孤儿 cookies 文件必须清理");
        assert!(unrelated.exists(), "不得误删非本模块命名的文件");
        drop(guard);
    }

    #[cfg(unix)]
    #[test]
    fn temp_cookie_dir_is_private_and_rejects_symlinks() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let cookie_dir = dir.path().join("cookies");
        let guard = TempCookieFile::create_in(
            &cookie_dir,
            &[cookie("example.com", false, "/", false, "a", "1")],
            None,
            None,
        )
        .unwrap()
        .unwrap();
        let mode = std::fs::metadata(&cookie_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "临时 cookies 目录必须是 0700");
        drop(guard);
        std::fs::remove_dir(&cookie_dir).unwrap();

        // 预置符号链接目录：拒绝写入，避免被引导到攻击者目录。
        let target = dir.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        symlink(&target, &cookie_dir).unwrap();
        let error = TempCookieFile::create_in(
            &cookie_dir,
            &[cookie("example.com", false, "/", false, "a", "1")],
            None,
            None,
        )
        .err()
        .expect("符号链接目录必须拒绝");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(std::fs::read_dir(&target).unwrap().next().is_none(), "不得写入链接目标");
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_temp_cookie_files_get_unique_names() {
        let dir = tempfile::tempdir().unwrap();
        let first = TempCookieFile::create_in(
            dir.path(),
            &[cookie("example.com", false, "/", false, "a", "1")],
            None,
            None,
        )
        .unwrap()
        .unwrap();
        let second = TempCookieFile::create_in(
            dir.path(),
            &[cookie("example.com", false, "/", false, "b", "2")],
            None,
            None,
        )
        .unwrap()
        .unwrap();
        assert_ne!(first.path(), second.path());
        assert!(first.path().unwrap().is_file());
        assert!(second.path().unwrap().is_file());
    }

    #[cfg(unix)]
    #[test]
    fn drop_does_not_follow_symlink_replacing_the_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"do-not-touch").unwrap();
        let guard = TempCookieFile::create_in(
            dir.path(),
            &[cookie("example.com", false, "/", false, "a", "1")],
            None,
            None,
        )
        .unwrap()
        .unwrap();
        let path = guard.path().unwrap().to_path_buf();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&victim, &path).unwrap();
        drop(guard);
        assert_eq!(std::fs::read(&victim).unwrap(), b"do-not-touch");
        assert!(!path.exists(), "符号链接本身应被删除");
    }

    #[test]
    fn direct_cookie_matching_respects_domain_path_and_scheme() {
        let cookies = vec![
            cookie("xiaohongshu.com", false, "/", true, "web_session", "S1"),
            cookie("api.xiaohongshu.com", true, "/v1", false, "a1", "S2"),
            cookie("evil.com", true, "/", false, "x", "BAD"),
        ];
        let header = cookie_header_for_url(&cookies, "https://www.xiaohongshu.com/explore/1")
            .expect("同主域必须命中");
        assert_eq!(header, "web_session=S1");
        // 非 https 不携带 secure Cookie。
        assert_eq!(
            cookie_header_for_url(&cookies, "http://www.xiaohongshu.com/explore/1"),
            None
        );
        // host-only 精确主机 + 路径前缀。
        let api = cookie_header_for_url(&cookies, "https://api.xiaohongshu.com/v1/feed");
        assert!(api.unwrap().contains("a1=S2"));
        // 路径不匹配：host-only 的 a1 不携带，但 path=/ 的 web_session 仍然适用。
        let deeper = cookie_header_for_url(&cookies, "https://api.xiaohongshu.com/v2/feed")
            .expect("path=/ 的 Cookie 覆盖所有子域路径");
        assert_eq!(deeper, "web_session=S1");
        assert!(!deeper.contains("a1"), "路径不匹配的 host-only Cookie 不得携带");
        assert_eq!(
            cookie_header_for_url(&cookies, "https://other.com/"),
            None,
            "跨域绝不携带"
        );
    }

    #[test]
    fn expired_cookies_are_skipped() {
        let mut expired = cookie("example.com", false, "/", false, "a", "1");
        expired.expiration_date = Some(1.0);
        assert_eq!(cookie_header_for_url(&[expired], "https://example.com/x"), None);
    }

    #[test]
    fn debug_never_prints_cookie_value() {
        let value = cookie("x.com", false, "/", true, "auth_token", "super-secret");
        let text = format!("{value:?}");
        assert!(!text.contains("super-secret"));
        assert!(text.contains("[REDACTED]"));
    }
}
