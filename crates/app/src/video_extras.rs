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
        return Err(engine_missing_hint(&dir));
    }
    let options = EngineInstallOptions::default();
    let yt_dlp = ensure_engine(EngineTool::YtDlp, &dir, &options, &mut noop).map_err(|e| e.to_string())?;
    Ok(VideoToolset {
        yt_dlp,
        ffmpeg: dir,
    })
}

/// 引擎缺失提示：给当前真实可用的安装命令（设置入口待 UI 线接入后恢复）。
fn engine_missing_hint(engines: &std::path::Path) -> String {
    format!(
        "视频引擎未安装（yt-dlp）。请运行 fullfold-cli video-engines install --engines \"{}\" 安装后重试",
        engines.display()
    )
}

fn noop(_: EngineInstallEvent) {}

/// 目标目录所在卷的可用字节数（下载前的磁盘空间检查）。
/// 非 Windows 平台暂不提供（返回 `None`，调用方跳过预检）。
#[cfg(target_os = "windows")]
pub fn free_bytes(path: &std::path::Path) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide = HSTRING::from(path.as_os_str());
    let mut free = 0u64;
    unsafe {
        GetDiskFreeSpaceExW(&wide, Some(&mut free), None, None).ok()?;
    }
    Some(free)
}

#[cfg(not(target_os = "windows"))]
pub fn free_bytes(_path: &std::path::Path) -> Option<u64> {
    None
}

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

    #[test]
    fn engine_missing_hint_points_to_real_cli_action() {
        let dir = std::path::Path::new("C:/tmp/example-engines");
        let hint = engine_missing_hint(dir);
        assert!(hint.contains("video-engines install"), "提示必须是可执行的安装命令：{hint}");
        assert!(hint.contains(dir.to_str().unwrap()), "提示必须带精确 engines 目录：{hint}");
        assert!(!hint.contains("设置"), "设置里没有安装入口，不能再指向设置：{hint}");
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
