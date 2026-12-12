//! 固定版本的外部引擎清单：yt-dlp 与 ffmpeg。
//!
//! 版本、下载地址与 SHA-256 全部内嵌在程序里，升级引擎 = 改这里的常量。
//! 下载体积是「显式同意」的依据：安装前先展示体积与许可，用户确认后才发起下载。

use super::extras::EngineTool;

/// 一个可下载的引擎产物。
#[derive(Debug, Clone, Copy)]
pub struct EngineArtifact {
    /// 展示名。
    pub tool: EngineTool,
    /// 版本标签（同时用作安装子目录名）。
    pub version: &'static str,
    /// 下载地址。
    pub url: &'static str,
    /// 下载产物的 SHA-256（小写十六进制）。
    pub sha256: &'static str,
    /// 期望字节数；0 表示清单未记录（只校验哈希）。
    pub size: u64,
    /// 安装后的可执行文件名。
    pub filename: &'static str,
    /// zip 包内可执行条目的相对路径；不是压缩包时为 `None`。
    pub archive_entry: Option<&'static str>,
    /// 许可标识。
    pub license: &'static str,
}

impl EngineArtifact {
    /// 下载体积是否已知。
    pub const fn has_size(&self) -> bool {
        self.size > 0
    }

    /// 是否为压缩包（需要解压条目）。
    pub const fn is_archive(&self) -> bool {
        self.archive_entry.is_some()
    }
}

/// 按当前平台返回引擎产物；暂不支持的平台返回 `None`。
pub fn artifact(tool: EngineTool) -> Option<&'static EngineArtifact> {
    ARTIFACTS.iter().find(|entry| entry.tool == tool)
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const ARTIFACTS: &[EngineArtifact] = &[
    EngineArtifact {
        tool: EngineTool::YtDlp,
        version: "2026.12.06",
        url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.06/yt-dlp.exe",
        sha256: "ac8abef21e2c2a6a341cff7969b05497aad40390b22beb5ab1bd1cdcf8792df5",
        size: 23_634_477,
        filename: "yt-dlp.exe",
        archive_entry: None,
        license: "Unlicense",
    },
    EngineArtifact {
        tool: EngineTool::Ffmpeg,
        version: "n9.1-34-g0cad0744d7-autobuild-2026-12-11-12-45",
        url: "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-12-11-12-45/ffmpeg-n9.1-34-g0cad0744d7-win64-lgpl-9.1.zip",
        sha256: "e2879516fa23fc6d5c5bfdc08d7f7eb674f49bf0d969b7adcb47379efa2024d8",
        size: 178_508_676,
        filename: "ffmpeg.exe",
        archive_entry: Some("ffmpeg-n9.1-34-g0cad0744d7-win64-lgpl-9.1/bin/ffmpeg.exe"),
        license: "LGPL-3.0-or-later",
    },
];

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const ARTIFACTS: &[EngineArtifact] = &[EngineArtifact {
    tool: EngineTool::YtDlp,
    version: "2026.12.06",
    url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.06/yt-dlp_macos",
    sha256: "4cc85940e10e5d7f8705d1461dba87fda6d9f703fc3ea3de978349c4492c1417",
    size: 0,
    filename: "yt-dlp",
    archive_entry: None,
    license: "Unlicense",
}];

#[cfg(not(any(
    all(target_os = "windows", target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
)))]
const ARTIFACTS: &[EngineArtifact] = &[];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_entries_are_consistent() {
        for artifact in ARTIFACTS {
            assert!(!artifact.url.is_empty());
            assert_eq!(artifact.sha256.len(), 64, "sha256 必须是小写十六进制");
            assert!(artifact.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(!artifact.version.is_empty());
            assert!(!artifact.filename.is_empty());
            if let Some(entry) = artifact.archive_entry {
                assert!(entry.ends_with(artifact.filename));
            }
        }
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    #[test]
    fn windows_manifest_pins_both_engines() {
        let yt = artifact(EngineTool::YtDlp).expect("Windows 必须固定 yt-dlp");
        assert_eq!(yt.version, "2026.12.06");
        let ff = artifact(EngineTool::Ffmpeg).expect("Windows 必须固定 ffmpeg");
        assert!(ff.is_archive());
        assert_eq!(ff.size, 178_508_676);
    }
}
