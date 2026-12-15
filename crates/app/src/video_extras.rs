//! 视频引擎（yt-dlp / ffmpeg）的 app 侧目录解析与系统 PATH 复用。
//!
//! 目录跟随身份隔离：正式版 `fullfold/engines`、开发版 `fullfold-dev/engines`；
//! `FULLFOLD_ENGINES_DIR` 可整体覆盖（测试与本地验证用）。
//! 解析顺序：
//! - `yt-dlp`：优先复用系统 PATH 上的非 PyInstaller 原生版（如 Homebrew / pip，启动仅 ~150ms），
//!   未装时无缝回退应用托管的 PyInstaller 单文件包（启动 2–4s）；
//! - `ffmpeg`：应用管理/本地导入优先，系统 PATH 兜底。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use fullfold_core::video::{
    installed_path, EngineTool, VideoError, VideoToolset,
};

/// 外部引擎 `--version` 可用性探针结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProbeVerdict {
    /// 后台探针尚在进行，尚未确认可用（存在托管版时安全回退托管版，不阻塞 UI）。
    Pending,
    /// 已通过 `--version` 可用性校验。
    Usable,
    /// 执行失败或返回非零退出码，明确不可用。
    Broken,
}

static YT_DLP_PROBE_CACHE: OnceLock<Mutex<HashMap<PathBuf, ProbeVerdict>>> = OnceLock::new();

fn probe_cache() -> &'static Mutex<HashMap<PathBuf, ProbeVerdict>> {
    YT_DLP_PROBE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn system_search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(paths) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&paths));
    }
    #[cfg(target_os = "macos")]
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
            dirs.push(PathBuf::from(dir));
        }
    }
    dirs
}

fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// 枚举系统 PATH（以及 macOS 常见安装目录）中所有可执行的同名引擎候选（按优先级去重）。
pub fn system_tool_candidates(tool: EngineTool) -> Vec<PathBuf> {
    let name = tool.binary_name();
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in system_search_dirs() {
        let candidate = dir.join(name);
        if !is_executable(&candidate) {
            continue;
        }
        if out.iter().any(|existing| same_file(existing, &candidate)) {
            continue;
        }
        out.push(candidate);
    }
    out
}

/// 校验脚本型入口的 shebang（`#!`）解释器是否真实存在且可执行；非脚本文件直接返回 `true`。
pub(crate) fn shebang_interpreter_usable(path: &Path, search_dirs: &[PathBuf]) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    use std::io::Read;
    let mut buf = [0u8; 256];
    let n = match file.read(&mut buf) {
        Ok(n) if n >= 2 => n,
        _ => return false,
    };
    if &buf[..2] != b"#!" {
        return true;
    }
    #[cfg(unix)]
    {
        let slice = &buf[2..n];
        let line_end = slice
            .iter()
            .position(|&b| b == b'\n' || b == b'\r')
            .unwrap_or(slice.len());
        let Ok(line) = std::str::from_utf8(&slice[..line_end]) else {
            return false;
        };
        let mut parts = line.split_whitespace();
        let Some(interp) = parts.next() else {
            return false;
        };
        let interp_path = Path::new(interp);
        if !is_executable(interp_path) {
            return false;
        }
        if interp_path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("env"))
        {
            // 兼容 `#!/usr/bin/env python3` / `#!/usr/bin/env -S python3`：跳过选项校验目标命令。
            let Some(cmd) = parts.find(|tok| !tok.starts_with('-')) else {
                return false;
            };
            if cmd.contains('/') || cmd.contains('\\') {
                return is_executable(Path::new(cmd));
            }
            return search_dirs.iter().any(|dir| is_executable(&dir.join(cmd)));
        }
        true
    }
    #[cfg(not(unix))]
    {
        let _ = search_dirs;
        false
    }
}

fn run_version_probe(path: &Path) -> bool {
    let Some(program) = path.to_str() else {
        return false;
    };
    crate::platform::process::run_capture(
        program,
        &["--version"],
        None,
        Duration::from_secs(3),
    )
    .is_ok_and(|out| out.status.success())
}

fn cache_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 非阻塞读取/触发 `--version` 探针缓存（UI 主线程安全，永不卡顿）。
fn probe_verdict_nonblocking(path: &Path) -> ProbeVerdict {
    let key = cache_key(path);
    {
        let mut cache = probe_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&verdict) = cache.get(&key) {
            return verdict;
        }
        cache.insert(key.clone(), ProbeVerdict::Pending);
    }
    let probe_path = path.to_path_buf();
    let _ = std::thread::Builder::new()
        .name("fullfold-ytdlp-probe".into())
        .spawn(move || {
            let verdict = if run_version_probe(&probe_path) {
                ProbeVerdict::Usable
            } else {
                ProbeVerdict::Broken
            };
            let mut cache = probe_cache().lock().unwrap_or_else(|e| e.into_inner());
            cache.insert(key, verdict);
        });
    ProbeVerdict::Pending
}

/// 后台工作线程专用：若尚未探针完成则同步执行一次 `--version` 探针并写入缓存。
fn probe_verdict_blocking(path: &Path) -> ProbeVerdict {
    let key = cache_key(path);
    {
        let cache = probe_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&verdict) = cache.get(&key)
            && verdict != ProbeVerdict::Pending
        {
            return verdict;
        }
    }
    let verdict = if run_version_probe(path) {
        ProbeVerdict::Usable
    } else {
        ProbeVerdict::Broken
    };
    let mut cache = probe_cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(key, verdict);
    verdict
}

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

/// 在系统 PATH（以及 macOS 常见安装目录）里找首个可用的同名引擎（跳过坏 shebang shim）。
pub fn system_tool(tool: EngineTool) -> Option<PathBuf> {
    let search_dirs = system_search_dirs();
    let managed = installed_path(tool, &engines_dir());
    system_tool_candidates(tool)
        .into_iter()
        .filter(|path| managed.as_deref().is_none_or(|m| !same_file(path, m)))
        .filter(|path| shebang_interpreter_usable(path, &search_dirs))
        .find(|path| tool != EngineTool::YtDlp || probe_verdict_blocking(path) == ProbeVerdict::Usable)
}

/// 超过 2 MiB 的原生可执行文件大概率是 PyInstaller 单文件包（冷启动需解压 2–4s）；
/// 脚本（`#!`）与轻量 pip/Homebrew 入口启动仅 ~150ms，应优先复用。
const PYINSTALLER_SIZE_THRESHOLD: u64 = 2 * 1024 * 1024;

/// 判断路径是否是可快速冷启动的非 PyInstaller 原生 `yt-dlp`（如 Homebrew/pip 脚本或轻量启动器）。
pub(crate) fn is_fast_native_yt_dlp(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    if let Ok(mut file) = std::fs::File::open(path) {
        use std::io::Read;
        let mut head = [0u8; 2];
        if file.read_exact(&mut head).is_ok() && &head == b"#!" {
            return true;
        }
    }
    meta.len() < PYINSTALLER_SIZE_THRESHOLD
}

/// 多候选引擎选择纯策略：
/// - 遍历全部系统候选，自动排除与托管版同文件及 shebang 解释器失效的坏 shim；
/// - `yt-dlp` 仅在候选为快速原生版且探针返回 `ProbeVerdict::Usable` 时优先系统版，
///   探针失败或尚未确认可用时安全回退托管版，绝不让损坏 shim 劫持完好托管引擎；
/// - `ffmpeg` 维持托管优先、系统兜底。
pub(crate) fn select_tool_path_from_candidates(
    tool: EngineTool,
    managed: Option<PathBuf>,
    candidates: Vec<PathBuf>,
    search_dirs: &[PathBuf],
    mut probe: impl FnMut(&Path) -> ProbeVerdict,
) -> Option<PathBuf> {
    let valid_system: Vec<PathBuf> = candidates
        .into_iter()
        .filter(|c| managed.as_deref().is_none_or(|m| !same_file(c, m)))
        .filter(|c| shebang_interpreter_usable(c, search_dirs))
        .collect();
    if tool == EngineTool::YtDlp {
        let mut fallback_usable: Option<PathBuf> = None;
        let mut fallback_pending: Option<PathBuf> = None;
        for sys in valid_system {
            let verdict = probe(&sys);
            if verdict == ProbeVerdict::Broken {
                continue;
            }
            if is_fast_native_yt_dlp(&sys) && verdict == ProbeVerdict::Usable {
                return Some(sys);
            }
            if verdict == ProbeVerdict::Usable && fallback_usable.is_none() {
                fallback_usable = Some(sys);
            } else if verdict == ProbeVerdict::Pending && fallback_pending.is_none() {
                fallback_pending = Some(sys);
            }
        }
        return managed.or(fallback_usable).or(fallback_pending);
    }
    managed.or_else(|| valid_system.into_iter().next())
}

/// 引擎选择纯策略（单系统候选便捷入口，假定已校验可用）。
#[cfg(test)]
pub(crate) fn select_tool_path(
    tool: EngineTool,
    managed: Option<PathBuf>,
    system: Option<PathBuf>,
) -> Option<PathBuf> {
    let search_dirs = system_search_dirs();
    select_tool_path_from_candidates(
        tool,
        managed,
        system.into_iter().collect(),
        &search_dirs,
        |_| ProbeVerdict::Usable,
    )
}

fn resolve_tool(tool: EngineTool, blocking_probe: bool) -> Option<PathBuf> {
    let managed = installed_path(tool, &engines_dir());
    let candidates = system_tool_candidates(tool);
    let search_dirs = system_search_dirs();
    if blocking_probe {
        select_tool_path_from_candidates(
            tool,
            managed,
            candidates,
            &search_dirs,
            probe_verdict_blocking,
        )
    } else {
        select_tool_path_from_candidates(
            tool,
            managed,
            candidates,
            &search_dirs,
            probe_verdict_nonblocking,
        )
    }
}

fn build_toolset(blocking_probe: bool) -> Result<VideoToolset, VideoError> {
    let yt_dlp = resolve_tool(EngineTool::YtDlp, blocking_probe);
    let ffmpeg = resolve_tool(EngineTool::Ffmpeg, blocking_probe);
    let mut missing = Vec::new();
    if yt_dlp.is_none() {
        missing.push(EngineTool::YtDlp.label());
    }
    if ffmpeg.is_none() {
        missing.push(EngineTool::Ffmpeg.label());
    }
    if !missing.is_empty() {
        return Err(VideoError::EngineMissing(crate::i18n::tf("视频引擎未安装（{}）", &[("0", format!("{}", missing.join(" / ")))])));
    }
    Ok(VideoToolset {
        yt_dlp: yt_dlp.expect(crate::i18n::t("已确认存在")),
        ffmpeg: ffmpeg.expect(crate::i18n::t("已确认存在")),
    })
}

/// 已就绪的引擎路径（UI 线程安全非阻塞版：不卡主线程，未确认可用时安全回退托管版）。
pub fn resolved_toolset() -> Result<VideoToolset, VideoError> {
    build_toolset(false)
}

/// 已就绪的引擎路径（后台工作线程专用：可同步执行并缓存 `--version` 探针，坏 shim 当场回退托管版）。
pub fn resolved_toolset_for_worker() -> Result<VideoToolset, VideoError> {
    build_toolset(true)
}

/// 只要求 yt-dlp（元数据探测 / 粘贴秒存用，后台线程调用，同步探针防坏 shim 劫持）。
pub fn resolved_probe_toolset() -> Result<VideoToolset, VideoError> {
    let yt_dlp = resolve_tool(EngineTool::YtDlp, true).ok_or_else(|| {
        VideoError::EngineMissing(crate::i18n::t("视频引擎未安装（yt-dlp）").to_string())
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

    #[test]
    fn yt_dlp_prefers_fast_native_system_tool_and_falls_back_to_managed() {
        let dir = std::env::temp_dir().join(format!(
            "fullfold-ytdlp-prio-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let fast_sys = dir.join("sys-yt-dlp");
        #[cfg(unix)]
        std::fs::write(&fast_sys, b"#!/bin/sh\necho ok\n").unwrap();
        #[cfg(not(unix))]
        std::fs::write(&fast_sys, vec![0x4du8; 64 * 1024]).unwrap();
        let managed = dir.join("managed-yt-dlp");
        std::fs::write(&managed, vec![0u8; 3 * 1024 * 1024]).unwrap();
        let slow_sys = dir.join("slow-sys-yt-dlp");
        std::fs::write(&slow_sys, vec![0u8; 3 * 1024 * 1024]).unwrap();

        // 系统存在原生脚本 yt-dlp：优先于托管 PyInstaller 单文件包。
        assert!(is_fast_native_yt_dlp(&fast_sys));
        assert!(!is_fast_native_yt_dlp(&slow_sys));
        assert_eq!(
            select_tool_path(EngineTool::YtDlp, Some(managed.clone()), Some(fast_sys.clone())),
            Some(fast_sys.clone())
        );
        // 系统未装 yt-dlp：无缝使用托管版。
        assert_eq!(
            select_tool_path(EngineTool::YtDlp, Some(managed.clone()), None),
            Some(managed.clone())
        );
        // 系统装的是巨型 PyInstaller 版且托管版存在：维持托管版，避免版本漂移。
        assert_eq!(
            select_tool_path(EngineTool::YtDlp, Some(managed.clone()), Some(slow_sys.clone())),
            Some(managed.clone())
        );
        // 托管版缺失时兜底使用系统版。
        assert_eq!(
            select_tool_path(EngineTool::YtDlp, None, Some(slow_sys.clone())),
            Some(slow_sys)
        );
        // ffmpeg 仍维持托管优先、系统兜底。
        assert_eq!(
            select_tool_path(EngineTool::Ffmpeg, Some(managed.clone()), Some(fast_sys)),
            Some(managed)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
