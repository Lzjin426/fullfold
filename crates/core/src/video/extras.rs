//! 视频引擎（yt-dlp / ffmpeg）安装管理：固定版本、SHA-256 校验、退避重试、
//! 临时文件 + 原子 rename。已安装的引擎直接复用，不再联网。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::manifest::{self, EngineArtifact};
use super::VideoError;

/// 可由首启引导下载的外部引擎。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineTool {
    /// 视频下载器。
    YtDlp,
    /// 合流 / remux 工具。
    Ffmpeg,
}

impl EngineTool {
    /// 安装目录名。
    pub const fn dir_name(self) -> &'static str {
        match self {
            EngineTool::YtDlp => "yt-dlp",
            EngineTool::Ffmpeg => "ffmpeg",
        }
    }

    /// 展示名。
    pub const fn label(self) -> &'static str {
        match self {
            EngineTool::YtDlp => "yt-dlp",
            EngineTool::Ffmpeg => "ffmpeg",
        }
    }
}

/// 安装前展示给用户的体积 / 许可信息（显式同意体量用）。
#[derive(Debug, Clone)]
pub struct EnginePreview {
    /// 引擎。
    pub tool: EngineTool,
    /// 版本。
    pub version: String,
    /// 下载字节数；清单未记录时为 `None`。
    pub bytes: Option<u64>,
    /// 许可标识。
    pub license: String,
}

/// 安装选项；默认 3 次退避重试（5s / 20s / 60s）。
#[derive(Debug, Clone)]
pub struct EngineInstallOptions {
    /// 最大尝试次数（含首次）。
    pub attempts: u32,
    /// 第 n 次失败后等待的时长。
    pub backoff: Vec<Duration>,
}

impl Default for EngineInstallOptions {
    fn default() -> Self {
        Self {
            attempts: 3,
            backoff: vec![
                Duration::from_secs(5),
                Duration::from_secs(20),
                Duration::from_secs(60),
            ],
        }
    }
}

/// 安装过程事件（进度条 / 重试原因）。
#[derive(Debug, Clone)]
pub enum EngineInstallEvent {
    /// 正在下载。
    Downloading {
        /// 已下载字节。
        downloaded: u64,
        /// 总字节；未知为 `None`。
        total: Option<u64>,
    },
    /// 校验 SHA-256。
    Verifying,
    /// 解压引擎。
    Extracting,
    /// 第 `attempt` 次尝试失败，等待后重试。
    Retry {
        /// 下一次是第几次尝试（从 2 开始）。
        attempt: u32,
        /// 失败原因。
        reason: String,
    },
}

/// 安装前预览：版本、体积与许可；平台未固定引擎时返回 `None`。
pub fn engine_preview(tool: EngineTool) -> Option<EnginePreview> {
    manifest::artifact(tool).map(|artifact| EnginePreview {
        tool,
        version: artifact.version.to_string(),
        bytes: artifact.has_size().then_some(artifact.size),
        license: artifact.license.to_string(),
    })
}

/// 确保引擎已安装：存在且校验标记匹配时直接复用；否则下载安装到
/// `<base_dir>/<tool>/<version>/<filename>`。返回可执行文件绝对路径。
pub fn ensure_engine(
    tool: EngineTool,
    base_dir: &Path,
    options: &EngineInstallOptions,
    on_event: &mut dyn FnMut(EngineInstallEvent),
) -> Result<PathBuf, VideoError> {
    let artifact = manifest::artifact(tool).ok_or_else(|| {
        VideoError::EngineMissing(format!(
            "当前平台尚未固定 {} 的下载源（{}）",
            tool.label(),
            std::env::consts::OS
        ))
    })?;
    ensure_artifact(artifact, base_dir, options, on_event)
}

fn marker_path(dir: &Path) -> PathBuf {
    dir.join(".sha256")
}

fn installed_binary(artifact: &EngineArtifact, base_dir: &Path) -> PathBuf {
    base_dir
        .join(artifact.tool.dir_name())
        .join(artifact.version)
        .join(artifact.filename)
}

/// 已安装且校验标记一致。
pub fn is_installed(tool: EngineTool, base_dir: &Path) -> bool {
    let Some(artifact) = manifest::artifact(tool) else {
        return false;
    };
    let binary = installed_binary(artifact, base_dir);
    if !binary.is_file() {
        return false;
    }
    let marker = marker_path(binary.parent().unwrap_or(base_dir));
    std::fs::read_to_string(marker)
        .map(|sha| sha.trim() == artifact.sha256)
        .unwrap_or(false)
}

/// 安装一个清单产物；`base_dir` 即应用的 `engines/` 目录。
pub(crate) fn ensure_artifact(
    artifact: &EngineArtifact,
    base_dir: &Path,
    options: &EngineInstallOptions,
    on_event: &mut dyn FnMut(EngineInstallEvent),
) -> Result<PathBuf, VideoError> {
    let dir = base_dir
        .join(artifact.tool.dir_name())
        .join(artifact.version);
    let binary = dir.join(artifact.filename);
    let marker_matches = std::fs::read_to_string(marker_path(&dir))
        .map(|sha| sha.trim() == artifact.sha256)
        .unwrap_or(false);
    if binary.is_file() && marker_matches {
        return Ok(binary);
    }
    std::fs::create_dir_all(&dir)
        .map_err(|error| VideoError::Other(format!("创建引擎目录失败：{error}")))?;

    let attempts = options.attempts.max(1);
    let mut last_error = VideoError::Network("引擎下载尚未开始".to_string());
    for attempt in 1..=attempts {
        match install_once(artifact, &dir, on_event) {
            Ok(()) => return Ok(binary),
            Err(error) => {
                last_error = error;
                if attempt < attempts {
                    let wait = options
                        .backoff
                        .get((attempt - 1) as usize)
                        .copied()
                        .unwrap_or(Duration::from_secs(5));
                    on_event(EngineInstallEvent::Retry {
                        attempt: attempt + 1,
                        reason: last_error.to_string(),
                    });
                    std::thread::sleep(wait);
                }
            }
        }
    }
    Err(last_error)
}

/// 单次尝试：下载（支持断点续传）→ 校验 →（解压）→ 原子落位 → 写校验标记。
fn install_once(
    artifact: &EngineArtifact,
    dir: &Path,
    on_event: &mut dyn FnMut(EngineInstallEvent),
) -> Result<(), VideoError> {
    let download_name = if artifact.is_archive() {
        format!("{}.zip", artifact.filename)
    } else {
        artifact.filename.to_string()
    };
    let part = dir.join(format!("{download_name}.part"));
    download_with_resume(artifact, &part, on_event)?;

    on_event(EngineInstallEvent::Verifying);
    verify_file(&part, artifact.sha256, artifact.size)?;

    let binary = dir.join(artifact.filename);
    match artifact.archive_entry {
        Some(entry) => {
            on_event(EngineInstallEvent::Extracting);
            extract_zip_entry(&part, entry, &binary)?;
            let _ = std::fs::remove_file(&part);
        }
        None => {
            let staged = dir.join(format!("{}.staged", artifact.filename));
            let _ = std::fs::remove_file(&staged);
            std::fs::rename(&part, &staged)
                .map_err(|error| VideoError::Other(format!("引擎落盘失败：{error}")))?;
            let _ = std::fs::remove_file(&binary);
            std::fs::rename(&staged, &binary)
                .map_err(|error| VideoError::Other(format!("引擎落盘失败：{error}")))?;
        }
    }
    // 下载/解压出的文件默认没有执行位；macOS 上直接 spawn 会被拒（EACCES）。
    make_executable(&binary)?;
    let _ = std::fs::write(marker_path(dir), artifact.sha256);
    Ok(())
}

/// Unix 上补执行位（macOS 的 yt-dlp / ffmpeg 都依赖它才能启动）；Windows 空实现。
fn make_executable(path: &Path) -> Result<(), VideoError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| VideoError::Other(format!("设置引擎可执行权限失败：{error}")))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// 下载到 `.part`；已有部分文件时带 Range 续传，服务器忽略 Range 则从头再来。
fn download_with_resume(
    artifact: &EngineArtifact,
    part: &Path,
    on_event: &mut dyn FnMut(EngineInstallEvent),
) -> Result<(), VideoError> {
    let mut start = std::fs::metadata(part).map(|meta| meta.len()).unwrap_or(0);
    if artifact.has_size() && start > artifact.size {
        let _ = std::fs::remove_file(part);
        start = 0;
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .build();
    let mut request = agent.get(artifact.url);
    if start > 0 {
        request = request.set("Range", &format!("bytes={start}-"));
    }
    let response = request.call().map_err(|error| match error {
        ureq::Error::Status(code, _) => {
            VideoError::Network(format!("下载引擎失败：HTTP {code}"))
        }
        ureq::Error::Transport(transport) => {
            VideoError::Network(format!("下载引擎失败：{transport}"))
        }
    })?;
    let status = response.status();
    let mut file = if status == 206 && start > 0 {
        std::fs::OpenOptions::new()
            .append(true)
            .open(part)
            .map_err(|error| VideoError::Other(format!("打开临时文件失败：{error}")))?
    } else {
        start = 0;
        std::fs::File::create(part)
            .map_err(|error| VideoError::Other(format!("创建临时文件失败：{error}")))?
    };
    let content_len = response
        .header("Content-Length")
        .and_then(|value| value.parse::<u64>().ok());
    let mut total = content_len.map(|len| len + start);
    if artifact.has_size() {
        total = Some(artifact.size);
    }
    let mut downloaded = start;
    on_event(EngineInstallEvent::Downloading { downloaded, total });
    let mut reader = response.into_reader();
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let read = reader
            .read(&mut buf)
            .map_err(|error| VideoError::Network(format!("下载中断：{error}")))?;
        if read == 0 {
            break;
        }
        file.write_all(&buf[..read])
            .map_err(|error| VideoError::Other(format!("写入临时文件失败：{error}")))?;
        downloaded += read as u64;
        on_event(EngineInstallEvent::Downloading { downloaded, total });
    }
    file.flush()
        .map_err(|error| VideoError::Other(format!("写入临时文件失败：{error}")))?;
    if let Some(expected) = total
        && downloaded < expected
    {
        return Err(VideoError::Network(format!(
            "下载不完整：{downloaded}/{expected} 字节"
        )));
    }
    Ok(())
}

fn verify_file(path: &Path, expected_sha: &str, expected_size: u64) -> Result<(), VideoError> {
    let actual_size = std::fs::metadata(path)
        .map_err(|error| VideoError::Other(format!("读取下载文件失败：{error}")))?
        .len();
    if expected_size > 0 && actual_size != expected_size {
        let _ = std::fs::remove_file(path);
        return Err(VideoError::Network(format!(
            "引擎体积不符：{actual_size} != {expected_size}"
        )));
    }
    let mut file = std::fs::File::open(path)
        .map_err(|error| VideoError::Other(format!("读取下载文件失败：{error}")))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|error| VideoError::Other(format!("读取下载文件失败：{error}")))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let actual = crate::util::hex_lower(&hasher.finalize());
    if actual != expected_sha {
        let _ = std::fs::remove_file(path);
        return Err(VideoError::Network(format!(
            "引擎哈希校验失败：{actual} != {expected_sha}"
        )));
    }
    Ok(())
}

/// 从 zip 里取出单个条目到 `dest`。Windows 用系统 `tar`（bsdtar），
/// 失败时回退 PowerShell `Expand-Archive`；macOS 用 `ditto`。
fn extract_zip_entry(zip: &Path, entry: &str, dest: &Path) -> Result<(), VideoError> {
    let work = dest
        .parent()
        .map(|dir| dir.join(".extract"))
        .ok_or_else(|| VideoError::Other("引擎目录无效".to_string()))?;
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)
        .map_err(|error| VideoError::Other(format!("创建解压目录失败：{error}")))?;
    let extracted = work.join(entry);
    let tar_ok = std::process::Command::new("tar")
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(&work)
        .arg(entry)
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !tar_ok || !extracted.is_file() {
        #[cfg(target_os = "windows")]
        {
            let ps = std::process::Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "Expand-Archive -Force -LiteralPath $args[0] -DestinationPath $args[1]",
                ])
                .arg(zip)
                .arg(&work)
                .status()
                .map(|status| status.success())
                .unwrap_or(false);
            if !ps || !extracted.is_file() {
                let _ = std::fs::remove_dir_all(&work);
                return Err(VideoError::Other(
                    "解压引擎失败：tar 与 PowerShell 均不可用".to_string(),
                ));
            }
        }
        #[cfg(target_os = "macos")]
        {
            let ditto = std::process::Command::new("ditto")
                .arg("-xk")
                .arg(zip)
                .arg(&work)
                .status()
                .map(|status| status.success())
                .unwrap_or(false);
            if !ditto || !extracted.is_file() {
                let _ = std::fs::remove_dir_all(&work);
                return Err(VideoError::Other("解压引擎失败：ditto 不可用".to_string()));
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = std::fs::remove_dir_all(&work);
            return Err(VideoError::Other("当前平台不支持解压引擎".to_string()));
        }
    }
    let _ = std::fs::remove_file(dest);
    std::fs::rename(&extracted, dest)
        .map_err(|error| VideoError::Other(format!("放置引擎失败：{error}")))?;
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// 极简 HTTP 服务：按脚本逐连接应答，记录收到的 Range 头。
    struct TestServer {
        addr: String,
        hits: Arc<AtomicUsize>,
        ranges: Arc<std::sync::Mutex<Vec<Option<String>>>>,
        shutdown: Arc<AtomicUsize>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    fn spawn_server(script: Vec<ScriptAction>, body: Vec<u8>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let ranges = Arc::new(std::sync::Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicUsize::new(0));
        let hits2 = hits.clone();
        let ranges2 = ranges.clone();
        let shutdown2 = shutdown.clone();
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if shutdown2.load(Ordering::Relaxed) != 0 {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let index = hits2.fetch_add(1, Ordering::Relaxed);
                let mut request = [0u8; 2048];
                let n = stream.read(&mut request).unwrap_or(0);
                let head = String::from_utf8_lossy(&request[..n]).to_string();
                let range = head.lines().find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("range:")
                        .map(|value| value.trim().to_string())
                });
                ranges2.lock().unwrap().push(range.clone());
                let action = script.get(index).copied().unwrap_or(ScriptAction::Serve);
                match action {
                    ScriptAction::Fail500 => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    ScriptAction::CloseMidway => {
                        let _ = stream.write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                            .as_bytes(),
                        );
                        let _ = stream.write_all(&body[..body.len() / 3]);
                    }
                    ScriptAction::Serve => {
                        let start = range
                            .and_then(|value| value.strip_prefix("bytes=").map(str::to_string))
                            .and_then(|value| {
                                value.trim_end_matches('-').parse::<usize>().ok()
                            })
                            .unwrap_or(0)
                            .min(body.len());
                        let slice = &body[start..];
                        if start > 0 {
                            let _ = stream.write_all(
                                format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                                    slice.len(),
                                    start,
                                    body.len() - 1,
                                    body.len()
                                )
                                .as_bytes(),
                            );
                        } else {
                            let _ = stream.write_all(
                                format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    slice.len()
                                )
                                .as_bytes(),
                            );
                        }
                        let _ = stream.write_all(slice);
                    }
                }
                let _ = stream.flush();
            }
        });
        TestServer {
            addr,
            hits,
            ranges,
            shutdown,
            handle: Some(handle),
        }
    }

    #[derive(Clone, Copy)]
    enum ScriptAction {
        Serve,
        Fail500,
        CloseMidway,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.shutdown.store(1, Ordering::Relaxed);
            // 唤醒阻塞中的 accept。
            let _ = std::net::TcpStream::connect(self.addr.trim_start_matches("http://"));
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn test_artifact(url: &'static str, body: &[u8]) -> EngineArtifact {
        EngineArtifact {
            tool: EngineTool::YtDlp,
            version: "test-1",
            url,
            sha256: Box::leak(
                crate::util::hex_lower(&Sha256::digest(body))
                    .into_boxed_str(),
            ),
            size: body.len() as u64,
            filename: "yt-dlp.exe",
            archive_entry: None,
            license: "Unlicense",
        }
    }

    fn fast_options(attempts: u32) -> EngineInstallOptions {
        EngineInstallOptions {
            attempts,
            backoff: vec![Duration::from_millis(1); 3],
        }
    }

    #[test]
    fn install_downloads_verifies_and_reuses() {
        let body = b"fake-yt-dlp-binary".to_vec();
        let server = spawn_server(vec![], body.clone());
        let artifact = test_artifact(Box::leak(server.addr.clone().into_boxed_str()), &body);
        let tmp = tempfile::tempdir().unwrap();
        let mut events = Vec::new();
        let path = ensure_artifact(&artifact, tmp.path(), &fast_options(1), &mut |event| {
            events.push(event)
        })
        .unwrap();
        assert!(path.is_file());
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(server.hits.load(Ordering::Relaxed), 1);

        // 第二次调用复用，不再联网。
        let path2 = ensure_artifact(&artifact, tmp.path(), &fast_options(1), &mut |_| {}).unwrap();
        assert_eq!(path, path2);
        assert_eq!(server.hits.load(Ordering::Relaxed), 1, "已安装引擎必须直接复用");
        assert!(events.iter().any(|event| matches!(
            event,
            EngineInstallEvent::Downloading { total: Some(_), .. }
        )));
        assert!(events
            .iter()
            .any(|event| matches!(event, EngineInstallEvent::Verifying)));
    }

    #[test]
    fn install_retries_then_succeeds_and_resumes_with_range() {
        let body = b"partial-then-full-body-for-retry".to_vec();
        let server = spawn_server(
            vec![ScriptAction::CloseMidway, ScriptAction::Serve],
            body.clone(),
        );
        let artifact = test_artifact(Box::leak(server.addr.clone().into_boxed_str()), &body);
        let tmp = tempfile::tempdir().unwrap();
        let mut retries = 0usize;
        let path = ensure_artifact(&artifact, tmp.path(), &fast_options(2), &mut |event| {
            if matches!(event, EngineInstallEvent::Retry { .. }) {
                retries += 1;
            }
        })
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(retries, 1);
        let ranges = server.ranges.lock().unwrap();
        assert!(ranges.len() >= 2);
        assert!(
            ranges[1].as_deref().is_some_and(|value| value.starts_with("bytes=")),
            "第二次尝试应带 Range 续传：{ranges:?}"
        );
    }

    #[test]
    fn install_fails_after_exhausting_retries() {
        let body = b"never-served".to_vec();
        let server = spawn_server(
            vec![ScriptAction::Fail500, ScriptAction::Fail500, ScriptAction::Fail500],
            body.clone(),
        );
        let artifact = test_artifact(Box::leak(server.addr.clone().into_boxed_str()), &body);
        let tmp = tempfile::tempdir().unwrap();
        let result = ensure_artifact(&artifact, tmp.path(), &fast_options(3), &mut |_| {});
        assert!(matches!(result, Err(VideoError::Network(_))));
        assert_eq!(server.hits.load(Ordering::Relaxed), 3, "恰好尝试三次");
        assert!(!tmp.path().join("yt-dlp").join("test-1").join("yt-dlp.exe").exists());
    }

    #[test]
    fn hash_mismatch_is_rejected() {
        let body = b"tampered-content".to_vec();
        let server = spawn_server(vec![], b"different-content".to_vec());
        let mut artifact = test_artifact(Box::leak(server.addr.clone().into_boxed_str()), &body);
        artifact.size = 0; // 只校验哈希
        let tmp = tempfile::tempdir().unwrap();
        let result = ensure_artifact(&artifact, tmp.path(), &fast_options(1), &mut |_| {});
        assert!(matches!(result, Err(VideoError::Network(_))));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn zip_entry_extraction_works() {
        // 用系统 tar 造一个真实 zip 再解出单条：与线上 178MB 包同一套路径。
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("ffmpeg.exe");
        std::fs::write(&src, b"fake-ffmpeg-binary").unwrap();
        let zip = tmp.path().join("pkg.zip");
        let status = std::process::Command::new("tar")
            .current_dir(tmp.path())
            .args(["-a", "-c", "-f"])
            .arg(&zip)
            .arg("ffmpeg.exe")
            .status()
            .unwrap();
        assert!(status.success());
        let dest = tmp.path().join("out").join("ffmpeg.exe");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        extract_zip_entry(&zip, "ffmpeg.exe", &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"fake-ffmpeg-binary");
    }

    #[cfg(unix)]
    #[test]
    fn installed_binaries_get_execute_permission_on_unix() {
        // macOS 回归：下载/解压出的 yt-dlp、ffmpeg 默认没有执行位，
        // 安装后必须 +x，否则 spawn 直接 EACCES。
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("ffmpeg");
        std::fs::write(&bin, b"fake").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o644)).unwrap();
        make_executable(&bin).unwrap();
        let mode = std::fs::metadata(&bin).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}
