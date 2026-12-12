//! yt-dlp 下载（最佳 mp4 合流）+ ffmpeg remux faststart。
//!
//! 产出先落在条目目录的临时工作区（`.video-dl/`），成功后由调用方原子改名进
//! `files/original.mp4`；下载途中可取消，失败会清理临时文件。

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use super::probe::classify_stderr;
use super::{VideoError, VideoToolset};

/// 下载阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoPhase {
    /// yt-dlp 下载与合流。
    Downloading,
    /// ffmpeg remux faststart。
    Remuxing,
}

/// 下载阶段事件。
#[derive(Debug, Clone)]
pub enum VideoDownloadEvent {
    /// 进入新阶段（下载 / 合流）。
    Phase(VideoPhase),
    /// 下载进度。
    Progress {
        /// 已下载字节。
        downloaded: u64,
        /// 总字节；未知为 `None`。
        total: Option<u64>,
    },
}

/// 产出文件（已完成 remux、位于工作区）。
pub(crate) struct DownloadedFile {
    /// remux 后的 mp4 路径。
    pub path: PathBuf,
}

/// 下载并 remux 一条视频；`workdir` 由调用方创建与清理。
pub(crate) fn download_media(
    tools: &VideoToolset,
    target_url: &str,
    workdir: &Path,
    cookie_header: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
) -> Result<DownloadedFile, VideoError> {
    std::fs::create_dir_all(workdir)
        .map_err(|error| VideoError::Other(format!("创建下载目录失败：{error}")))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    on_progress(VideoDownloadEvent::Phase(VideoPhase::Downloading));
    let raw = run_ytdlp(tools, target_url, workdir, cookie_header, cancel, on_progress)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    on_progress(VideoDownloadEvent::Phase(VideoPhase::Remuxing));
    let final_path = remux_faststart(tools, &raw, workdir, cancel)?;
    Ok(DownloadedFile { path: final_path })
}

/// 运行 yt-dlp 把媒体拉进工作区，返回下载产物路径。
fn run_ytdlp(
    tools: &VideoToolset,
    target_url: &str,
    workdir: &Path,
    cookie_header: Option<&str>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(VideoDownloadEvent),
) -> Result<PathBuf, VideoError> {
    let output_template = workdir.join("dl.%(ext)s");
    let mut command = Command::new(&tools.yt_dlp);
    command.args([
        "--no-playlist",
        "--newline",
        "--no-colors",
        "--no-mtime",
        "--progress-template",
        "download:%(progress.downloaded_bytes)s %(progress.total_bytes_estimate)s",
        "-f",
        "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b",
        "--merge-output-format",
        "mp4",
    ]);
    if let Some(dir) = tools.ffmpeg.parent() {
        command.arg("--ffmpeg-location").arg(dir);
    }
    if let Some(cookie) = cookie_header.map(str::trim).filter(|value| !value.is_empty()) {
        command.args(["--add-header", &format!("Cookie: {cookie}")]);
    }
    command
        .arg("-o")
        .arg(&output_template)
        .arg(target_url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| VideoError::EngineMissing(format!("无法启动 yt-dlp：{error}")))?;

    // stderr 单独线程收集：失败分类要用完整输出，又不能让管道写满阻塞子进程。
    let stderr_handle = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => text.push_str(&String::from_utf8_lossy(&buf)),
                }
            }
            text
        })
    });

    let mut cancelled = false;
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                let _ = child.kill();
                break;
            }
            let Ok(line) = line else { break };
            if let Some(rest) = line.trim().strip_prefix("download:") {
                let mut parts = rest.split_whitespace();
                let downloaded = parts.next().and_then(|v| v.parse::<u64>().ok());
                let total = parts.next().and_then(|v| v.parse::<u64>().ok());
                if let Some(downloaded) = downloaded {
                    on_progress(VideoDownloadEvent::Progress { downloaded, total });
                }
            }
        }
    }
    let status = child
        .wait()
        .map_err(|error| VideoError::Other(format!("等待 yt-dlp 失败：{error}")))?;
    let stderr = stderr_handle
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if cancelled {
        return Err(VideoError::Cancelled);
    }
    if !status.success() {
        return Err(classify_stderr(&stderr));
    }
    find_downloaded(workdir)
}

/// 在工作区里找 yt-dlp 的最终产物（忽略 `.part` / `.ytdl` 中间文件）。
fn find_downloaded(workdir: &Path) -> Result<PathBuf, VideoError> {
    let entries = std::fs::read_dir(workdir)
        .map_err(|error| VideoError::Other(format!("读取下载目录失败：{error}")))?;
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("dl."))
        })
        .collect();
    candidates.sort();
    candidates.pop().ok_or_else(|| {
        VideoError::Other("下载完成但没有找到视频文件".to_string())
    })
}

/// ffmpeg 无损 remux 并把 moov 前置（faststart），输出 `final.mp4`。
fn remux_faststart(
    tools: &VideoToolset,
    input: &Path,
    workdir: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, VideoError> {
    if !tools.ffmpeg.is_file() {
        return Err(VideoError::EngineMissing(format!(
            "缺少 ffmpeg：{}",
            tools.ffmpeg.display()
        )));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(VideoError::Cancelled);
    }
    let part = workdir.join("final.mp4.part");
    let final_path = workdir.join("final.mp4");
    let _ = std::fs::remove_file(&part);
    let output = Command::new(&tools.ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(input)
        .args(["-c", "copy", "-movflags", "+faststart", "-f", "mp4"])
        .arg(&part)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| VideoError::EngineMissing(format!("无法启动 ffmpeg：{error}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let message = stderr
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("ffmpeg 合流失败")
            .trim()
            .to_string();
        return Err(VideoError::Other(format!("合流失败：{message}")));
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&part);
        return Err(VideoError::Cancelled);
    }
    std::fs::rename(&part, &final_path)
        .map_err(|error| VideoError::Other(format!("合流落盘失败：{error}")))?;
    Ok(final_path)
}
