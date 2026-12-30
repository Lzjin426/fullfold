//! 视频相关命令：秒存（video-intake）、手动下载（video-download）、引擎管理（video-engines）。

use std::path::PathBuf;

use fullfold_core::video::{
    engine_preview, ensure_engine, is_installed, EngineInstallEvent, EngineInstallOptions,
    EngineTool, VideoDownloadEvent, VideoDownloadOptions, VideoError, VideoPhase, VideoToolset,
};
use fullfold_core::{Backend, Fullfold};
use serde_json::json;

use crate::args::Rest;
use crate::errors::{CliError, Result};
use crate::output;

/// `--engines <目录>`；缺省取 `FULLFOLD_ENGINES_DIR`，最后回退平台默认数据目录。
pub fn parse_engines_dir(mut rest: Rest) -> Result<(PathBuf, Rest)> {
    let mut engines: Option<PathBuf> = std::env::var_os("FULLFOLD_ENGINES_DIR").map(PathBuf::from);
    let mut remaining: Vec<String> = Vec::new();
    while let Some(arg) = rest.next() {
        if arg == "--engines" {
            engines = Some(PathBuf::from(rest.value("--engines")?));
        } else {
            remaining.push(arg);
        }
    }
    Ok((engines.unwrap_or_else(default_engines_dir), Rest::new(remaining)))
}

fn default_engines_dir() -> PathBuf {
    fullfold_core::config::paths::cli_default_engines_dir(false)
}

pub fn video_error(error: VideoError) -> CliError {
    match error {
        VideoError::EngineMissing(message) => CliError::Unsupported(message),
        VideoError::Unsupported(message) => CliError::Unsupported(message),
        VideoError::LinkExpired(message) => CliError::Unsupported(message),
        other => CliError::Io(other.to_string()),
    }
}

/// 已安装则复用；未安装时报错并提示安装命令（CLI 不做隐式的大体积下载，
/// 显式同意体量走 `video-engines install`）。
fn require_toolset(engines: &std::path::Path, need_ffmpeg: bool) -> Result<VideoToolset> {
    let mut required = vec![EngineTool::YtDlp];
    if need_ffmpeg {
        required.push(EngineTool::Ffmpeg);
    }
    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|tool| !is_installed(*tool, engines))
        .map(EngineTool::label)
        .collect();
    if !missing.is_empty() {
        return Err(CliError::Unsupported(format!(
            "视频引擎未安装：{}；先运行 fullfold-cli video-engines install --engines {}",
            missing.join(" / "),
            engines.display()
        )));
    }
    let tool_path = |tool: EngineTool| -> Result<PathBuf> {
        let mut skip = |_: EngineInstallEvent| {};
        ensure_engine(tool, engines, &EngineInstallOptions::default(), &mut skip)
            .map_err(video_error)
    };
    let yt_dlp = tool_path(EngineTool::YtDlp)?;
    let ffmpeg = if need_ffmpeg {
        tool_path(EngineTool::Ffmpeg)?
    } else {
        engines.join("ffmpeg")
    };
    Ok(VideoToolset { yt_dlp, ffmpeg })
}

pub fn video_intake(backend: &Fullfold, json: bool, rest: Rest) -> Result<()> {
    let (engines, mut rest) = parse_engines_dir(rest)?;
    let mut cookie: Option<String> = None;
    let mut url: Option<String> = None;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--cookie" => cookie = Some(rest.value("--cookie")?),
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            word => {
                if url.is_some() {
                    return Err(CliError::Usage(format!(
                        "video-intake 一次只收一条链接，多余参数：{word}"
                    )));
                }
                url = Some(word.to_string());
            }
        }
    }
    let Some(url) = url else {
        return Err(CliError::Usage(
            "video-intake 需要视频链接：fullfold-cli video-intake <url>".to_string(),
        ));
    };
    let tools = require_toolset(&engines, false)?;
    let probe = fullfold_core::video::probe_url(&tools, &url, cookie.as_deref())
        .map_err(video_error)?;
    let request = fullfold_core::video::VideoClippingRequest {
        page_url: probe.webpage_url.clone().unwrap_or(url),
        media_url: None,
        title: probe.title.clone(),
        poster: probe.thumbnail_url.clone(),
        platform: probe.platform.clone(),
        captured_at: None,
        duration_ms: Some(probe.duration_ms),
        expected_bytes: probe.expected_bytes,
        tags: Vec::new(),
        folders: Vec::new(),
        private_url: None,
    };
    let outcome = backend.save_video_clipping(&request).map_err(video_error)?;
    let item = backend.item(&outcome.id)?;
    let ready = backend
        .video_state(&outcome.id)
        .map(|state| state.ready)
        .unwrap_or(false);
    if json {
        let payload = json!({
            "ok": true,
            "id": outcome.id,
            "duplicate": outcome.duplicate,
            "title": item.title,
            "kind": output::kind_name(item.kind),
            "platform": probe.platform,
            "duration_ms": item.duration_ms,
            "expected_bytes": probe.expected_bytes,
            "source_url": item.source_url,
            "cover": item.cover,
            "video_ready": ready,
        });
        output::print_json(&payload)?;
    } else {
        println!("已秒存：{}（{}）", item.title, outcome.id);
        println!("  平台：{}", probe.platform.as_deref().unwrap_or("-"));
        println!(
            "  时长：{}",
            if item.duration_ms > 0 {
                format!("{:.1} 秒", item.duration_ms as f64 / 1000.0)
            } else {
                "未知".to_string()
            }
        );
        if let Some(bytes) = probe.expected_bytes {
            println!(
                "  预计体积：{}（下载前提示，不设硬上限）",
                output::bytes(bytes)
            );
        }
        if outcome.duplicate {
            println!("  同来源已存在视频剪藏，未重复入库");
        }
        println!(
            "  已入剪藏栏；不会自动下载，需要时运行 video-download {}",
            outcome.id
        );
    }
    Ok(())
}

pub fn video_download(backend: &Fullfold, json: bool, rest: Rest) -> Result<()> {
    let (engines, mut rest) = parse_engines_dir(rest)?;
    let mut cookie: Option<String> = None;
    let mut id: Option<String> = None;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--cookie" => cookie = Some(rest.value("--cookie")?),
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            word => {
                if id.is_some() {
                    return Err(CliError::Usage(format!(
                        "video-download 一次只下载一条，多余参数：{word}"
                    )));
                }
                id = Some(word.to_string());
            }
        }
    }
    let Some(id) = id else {
        return Err(CliError::Usage(
            "video-download 需要条目 ID：fullfold-cli video-download <id>".to_string(),
        ));
    };
    let tools = require_toolset(&engines, true)?;
    let options = VideoDownloadOptions {
        cookie_header: cookie,
        cookies: Vec::new(),
        force: false,
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut logged_step = 0u64;
    let summary = backend
        .download_video(&id, &tools, &options, &cancel, &mut |event| match event {
            VideoDownloadEvent::Phase(VideoPhase::Resolving) => {
                if !json {
                    eprintln!("解析视频地址…");
                }
            }
            VideoDownloadEvent::Phase(VideoPhase::Downloading) => {
                if !json {
                    eprintln!("开始下载…");
                }
            }
            VideoDownloadEvent::Phase(VideoPhase::Finalizing) => {
                if !json {
                    eprintln!("整理视频（必要时转码）…");
                }
            }
            VideoDownloadEvent::Retry { attempt, reason } => {
                if !json {
                    eprintln!("  {reason}，开始第 {attempt} 次尝试（.part 续传）");
                }
            }
            VideoDownloadEvent::Progress {
                downloaded, total, ..
            } => {
                let percent = total
                    .filter(|total| *total > 0)
                    .map(|total| downloaded.saturating_mul(100) / total);
                let step = percent.map(|percent| percent / 10);
                if let Some(step) = step
                    && !json
                    && step != logged_step
                {
                    logged_step = step;
                    eprintln!(
                        "  {} / {}（{}%）",
                        output::bytes(downloaded),
                        output::bytes(total.unwrap_or(0)),
                        percent.unwrap_or(0)
                    );
                }
            }
        })
        .map_err(video_error)?;
    if json {
        let payload = json!({
            "ok": true,
            "video_id": summary.video_id,
            "already_ready": summary.already_ready,
            "bytes": summary.bytes,
            "sha256": summary.sha256,
            "duration_ms": summary.duration_ms,
            "width": summary.width,
            "height": summary.height,
            "path": summary.path.display().to_string(),
        });
        output::print_json(&payload)?;
    } else if summary.already_ready {
        println!("已可播放：{}", summary.path.display());
    } else {
        println!("下载完成：{}", summary.path.display());
        println!(
            "  {} · {}×{}",
            output::bytes(summary.bytes),
            summary.width,
            summary.height
        );
        if !summary.sha256.is_empty() {
            println!("  sha256：{}", summary.sha256);
        }
    }
    Ok(())
}

pub fn video_engines(json: bool, rest: Rest) -> Result<()> {
    let (engines, mut rest) = parse_engines_dir(rest)?;
    let mut action = "status".to_string();
    let mut only: Option<EngineTool> = None;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--tool" => {
                only = Some(match rest.value("--tool")?.as_str() {
                    "yt-dlp" | "ytdlp" => EngineTool::YtDlp,
                    "ffmpeg" => EngineTool::Ffmpeg,
                    other => {
                        return Err(CliError::Usage(format!(
                            "--tool 只支持 yt-dlp / ffmpeg，收到：{other}"
                        )));
                    }
                });
            }
            "status" | "install" => action = arg,
            flag if flag.starts_with('-') => {
                return Err(CliError::Usage(format!("未知选项：{flag}")));
            }
            other => {
                return Err(CliError::Usage(format!(
                    "video-engines 只支持 status / install，收到：{other}"
                )));
            }
        }
    }
    let tools: Vec<EngineTool> = match only {
        Some(tool) => vec![tool],
        None => vec![EngineTool::YtDlp, EngineTool::Ffmpeg],
    };
    let mut rows = Vec::new();
    for tool in tools {
        let preview = engine_preview(tool);
        if action == "install" {
            if let Some(preview) = &preview
                && !json
            {
                let volume = preview
                    .bytes
                    .map(output::bytes)
                    .unwrap_or_else(|| "未知体积".to_string());
                println!(
                    "安装 {} {}（{volume}，{}）到 {}",
                    tool.label(),
                    preview.version,
                    preview.license,
                    engines.display()
                );
            }
            let mut last_logged = 0u64;
            let path = ensure_engine(tool, &engines, &EngineInstallOptions::default(), &mut |event| {
                match event {
                    EngineInstallEvent::Downloading { downloaded, total, source: _ } => {
                        if downloaded.saturating_sub(last_logged) > 5 * 1024 * 1024 {
                            last_logged = downloaded;
                            if !json {
                                let suffix = total
                                    .map(|total| format!(" / {}", output::bytes(total)))
                                    .unwrap_or_default();
                                eprintln!("  下载中 {}{suffix}", output::bytes(downloaded));
                            }
                        }
                    }
                    EngineInstallEvent::Retry { attempt, reason } => {
                        eprintln!("  第 {attempt} 次尝试（上一次失败：{reason}）");
                    }
                    EngineInstallEvent::Verifying => eprintln!("  校验 SHA-256…"),
                    EngineInstallEvent::Extracting => eprintln!("  解压…"),
                }
            })
            .map_err(video_error)?;
            if !json {
                println!("已安装：{}", path.display());
            }
            rows.push(json!({
                "tool": tool.label(),
                "installed": true,
                "path": path.display().to_string(),
            }));
        } else {
            let installed = is_installed(tool, &engines);
            let mut path = None;
            if installed {
                let mut skip = |_: EngineInstallEvent| {};
                if let Ok(found) = ensure_engine(tool, &engines, &EngineInstallOptions::default(), &mut skip) {
                    path = Some(found.display().to_string());
                }
            }
            if !json {
                if installed {
                    println!("{}：已安装 {}", tool.label(), path.clone().unwrap_or_default());
                } else {
                    let volume = preview
                        .as_ref()
                        .and_then(|preview| preview.bytes)
                        .map(output::bytes)
                        .unwrap_or_else(|| "未知体积".to_string());
                    println!(
                        "{}：未安装（下载体积约 {volume}，运行 video-engines install 安装）",
                        tool.label()
                    );
                }
            }
            rows.push(json!({
                "tool": tool.label(),
                "installed": installed,
                "path": path,
            }));
        }
    }
    if json {
        output::print_json(&json!({
            "ok": true,
            "engines_dir": engines.display().to_string(),
            "tools": rows,
        }))?;
    }
    Ok(())
}
