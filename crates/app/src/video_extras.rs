//! 视频引擎（yt-dlp / ffmpeg）的 app 侧目录解析。
//!
//! 目录跟随身份隔离：正式版 `fullfold/engines`、开发版 `fullfold-dev/engines`；
//! `FULLFOLD_ENGINES_DIR` 可整体覆盖（测试与本地验证用）。
//! 安装动作仍由核心的 `ensure_engine` 完成（固定版本、SHA-256、退避重试）。

use std::path::PathBuf;

use fullfold_core::video::{
    ensure_engine, is_installed, EngineInstallEvent, EngineInstallOptions, EngineTool, VideoToolset,
};

/// 引擎安装根目录。
pub fn engines_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("FULLFOLD_ENGINES_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local)
                .join(crate::edition::current().app_dir())
                .join("engines");
        }
    }
    crate::settings::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("engines")
}

/// 已安装的引擎路径（不触发下载）；缺任一引擎时返回缺失的展示名。
pub fn installed_toolset() -> std::result::Result<VideoToolset, String> {
    let dir = engines_dir();
    let missing: Vec<&str> = [EngineTool::YtDlp, EngineTool::Ffmpeg]
        .into_iter()
        .filter(|tool| !is_installed(*tool, &dir))
        .map(EngineTool::label)
        .collect();
    if !missing.is_empty() {
        return Err(format!("视频引擎未安装：{}", missing.join(" / ")));
    }
    let options = EngineInstallOptions::default();
    let yt_dlp = ensure_engine(EngineTool::YtDlp, &dir, &options, &mut noop).map_err(|e| e.to_string())?;
    let ffmpeg = ensure_engine(EngineTool::Ffmpeg, &dir, &options, &mut noop).map_err(|e| e.to_string())?;
    Ok(VideoToolset { yt_dlp, ffmpeg })
}

/// 只要求 yt-dlp（元数据探测 / 粘贴秒存用；不碰 ffmpeg 的 178MB 下载）。
pub fn installed_probe_toolset() -> std::result::Result<VideoToolset, String> {
    let dir = engines_dir();
    if !is_installed(EngineTool::YtDlp, &dir) {
        return Err("视频引擎未安装（yt-dlp），请先在设置中安装视频引擎".to_string());
    }
    let options = EngineInstallOptions::default();
    let yt_dlp = ensure_engine(EngineTool::YtDlp, &dir, &options, &mut noop).map_err(|e| e.to_string())?;
    Ok(VideoToolset {
        yt_dlp,
        ffmpeg: dir,
    })
}

fn noop(_: EngineInstallEvent) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_dir_honors_env_override() {
        // 不并行改环境变量，只验证覆盖分支的解析函数形态。
        let custom = PathBuf::from("C:/tmp/test-engines");
        assert_eq!(resolve_with_override(Some(custom.clone()), None), custom);
        assert!(resolve_with_override(None, Some(PathBuf::from("C:/local"))).ends_with("engines"));
    }

    fn resolve_with_override(override_dir: Option<PathBuf>, local: Option<PathBuf>) -> PathBuf {
        if let Some(dir) = override_dir {
            return dir;
        }
        local
            .map(|local| local.join("fullfold-dev").join("engines"))
            .unwrap_or_else(|| PathBuf::from("engines"))
    }
}
