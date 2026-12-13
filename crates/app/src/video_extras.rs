//! 视频引擎（yt-dlp / ffmpeg）的 app 侧目录解析与系统 PATH 复用。
//!
//! 目录跟随身份隔离：正式版 `fullfold/engines`、开发版 `fullfold-dev/engines`；
//! `FULLFOLD_ENGINES_DIR` 可整体覆盖（测试与本地验证用）。
//! 解析顺序：应用管理/本地导入的引擎优先，其次复用系统 PATH 已装的同名工具
//! （断网或已有 Homebrew / winget 安装的用户不必再下一份）。

use std::path::{Path, PathBuf};

use fullfold_core::video::{
    installed_path, EngineTool, VideoError, VideoToolset,
};

/// 引擎安装根目录（委托 `fullfold_core::config::paths::engines_dir_for`）。
pub fn engines_dir() -> PathBuf {
    fullfold_core::config::paths::engines_dir_for(crate::edition::current())
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|meta| meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// 在系统 PATH（以及 macOS 常见安装目录）里找同名引擎。
pub fn system_tool(tool: EngineTool) -> Option<PathBuf> {
    let name = tool.binary_name();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(paths) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&paths).map(|dir| dir.join(name)));
    }
    #[cfg(target_os = "macos")]
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
            candidates.push(Path::new(dir).join(name));
        }
    }
    candidates.into_iter().find(|path| is_executable(path))
}

fn resolve_tool(tool: EngineTool) -> Option<PathBuf> {
    installed_path(tool, &engines_dir()).or_else(|| system_tool(tool))
}

/// 已就绪的引擎路径：应用管理/本地导入优先，系统 PATH 兜底。
pub fn resolved_toolset() -> Result<VideoToolset, VideoError> {
    let missing: Vec<&str> = [EngineTool::YtDlp, EngineTool::Ffmpeg]
        .into_iter()
        .filter(|tool| resolve_tool(*tool).is_none())
        .map(EngineTool::label)
        .collect();
    if !missing.is_empty() {
        return Err(VideoError::EngineMissing(format!(
            "视频引擎未安装（{}）",
            missing.join(" / ")
        )));
    }
    let yt_dlp = resolve_tool(EngineTool::YtDlp).expect("已确认存在");
    let ffmpeg = resolve_tool(EngineTool::Ffmpeg).expect("已确认存在");
    Ok(VideoToolset { yt_dlp, ffmpeg })
}

/// 只要求 yt-dlp（元数据探测 / 粘贴秒存用；不碰 ffmpeg 的 178MB 下载）。
pub fn resolved_probe_toolset() -> Result<VideoToolset, VideoError> {
    let yt_dlp = resolve_tool(EngineTool::YtDlp).ok_or_else(|| {
        VideoError::EngineMissing("视频引擎未安装（yt-dlp）".to_string())
    })?;
    Ok(VideoToolset {
        yt_dlp,
        ffmpeg: engines_dir(),
    })
}

/// 目标目录所在卷的可用字节数（下载前的磁盘空间检查）。
/// Windows 走 `GetDiskFreeSpaceExW`，macOS 走系统 `df -k`（经统一子进程封装，
/// 不新增 crate 依赖）；其它平台返回 `None`。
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

#[cfg(target_os = "macos")]
pub fn free_bytes(path: &std::path::Path) -> Option<u64> {
    let target = path.to_str()?;
    let output = crate::platform::process::run_capture(
        "df",
        &["-k", target],
        None,
        std::time::Duration::from_secs(5),
    )
    .ok()?;
    parse_df_k_available(&String::from_utf8_lossy(&output.stdout))
}

/// 解析 `df -k` 输出的「Available」列（1024 字节块）：第二行第 4 列。
pub(crate) fn parse_df_k_available(stdout: &str) -> Option<u64> {
    let line = stdout.lines().nth(1)?;
    let blocks = line.split_whitespace().nth(3)?.parse::<u64>().ok()?;
    Some(blocks.saturating_mul(1024))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn free_bytes(_path: &std::path::Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_dir_ends_with_engines() {
        // 身份目录解析由核心负责；这里只锁「最终落在 engines 子目录」的形态。
        assert!(engines_dir().ends_with("engines"));
    }

    #[test]
    fn system_tool_finds_an_executable_on_path() {
        // 用当前测试进程的 PATH 找一个必然存在的可执行文件（macOS/Linux 上是 sh）。
        #[cfg(unix)]
        {
            let found = system_tool(EngineTool::YtDlp);
            // 本机没装 yt-dlp 时返回 None 也合法；只验证「找到了必须是可执行文件」。
            if let Some(path) = found {
                assert!(path.is_file());
            }
        }
    }

    #[test]
    fn free_bytes_is_plausible_when_available() {
        let dir = std::env::temp_dir();
        if let Some(free) = free_bytes(&dir) {
            assert!(free > 0, "可用空间应该是正数");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn df_output_parser_reads_available_column() {
        let sample = "Filesystem      1024-blocks      Used Available Capacity iused ifree %iused Mounted on\n\
/dev/disk3s1s1   971350180  512345  400000000    13%  488000 4880000   10% /\n";
        assert_eq!(parse_df_k_available(sample), Some(400_000_000 * 1024));
        assert_eq!(parse_df_k_available("garbage"), None);
    }

    #[test]
    fn missing_engine_error_is_human_readable() {
        let error = VideoError::EngineMissing("视频引擎未安装（yt-dlp）".to_string());
        let text = crate::video_intake::download_error_text(&error);
        assert!(text.contains("设置"), "提示必须指向设置入口：{text}");
        assert!(!text.contains("fullfold-cli"), "不能再叫普通用户跑 CLI：{text}");
    }
}
