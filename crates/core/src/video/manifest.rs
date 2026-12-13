//! 固定版本的外部引擎清单：yt-dlp 与 ffmpeg。
//!
//! 版本、下载地址与 SHA-256 全部内嵌在程序里，升级引擎 = 改这里的常量。
//! 下载体积是「显式同意」的依据：安装前先展示体积与许可，用户确认后才发起下载。
//! 每个产物同时登记国内镜像前缀（`ghfast.top` / `gh-proxy.com`），官方源失败时
//! 自动回退；无论从哪个源下载，最终都强校验硬编码 SHA-256，镜像无法投毒。

use super::extras::EngineTool;

/// 国内 GitHub 加速镜像前缀：拼在原始下载地址前面即可用。
pub const MIRROR_PREFIXES: &[&str] = &["https://ghfast.top/", "https://gh-proxy.com/"];

/// 一个可下载的引擎产物。
#[derive(Debug, Clone, Copy)]
pub struct EngineArtifact {
    /// 展示名。
    pub tool: EngineTool,
    /// 版本标签（同时用作安装子目录名）。
    pub version: &'static str,
    /// 官方下载地址。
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

    /// 依次尝试的下载地址：官方源在前，随后是镜像前缀拼接出的加速源。
    pub fn download_sources(&self) -> Vec<String> {
        let mut sources = vec![self.url.to_string()];
        for prefix in MIRROR_PREFIXES {
            sources.push(format!("{prefix}{}", self.url));
        }
        sources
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

/// macOS（Apple Silicon）固定产物。
///
/// 表本身始终编译（`allow(dead_code)` 只针对非 mac 目标），这样任何平台都能
/// 用单测校验 mac 清单没有掉源、没有被改回“在线取最新版”。
///
/// ffmpeg 选 eugeneware/ffmpeg-static 的带 tag 发布资产（与 Windows 用
/// BtbN 固定 autobuild 同一策略：固定 URL + SHA-256 + 体积，不做最新版跟踪）。
/// 该构建为 GPL-3.0-or-later；本应用自身是 GPL-3.0-only，许可兼容。
#[cfg_attr(
    not(all(target_os = "macos", target_arch = "aarch64")),
    allow(dead_code)
)]
const MACOS_ARM64_ARTIFACTS: &[EngineArtifact] = &[
    EngineArtifact {
        tool: EngineTool::YtDlp,
        version: "2026.12.06",
        url: "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.06/yt-dlp_macos",
        sha256: "4cc85940e10e5d7f8705d1461dba87fda6d9f703fc3ea3de978349c4492c1417",
        // 官方清单未公开该资产字节数：给一个合理估计用于安装前体积提示；
        // 校验以 SHA-256 为准，体积只做展示，不会因估计偏差拒绝正确文件。
        size: 26_000_000,
        filename: "yt-dlp",
        archive_entry: None,
        license: "Unlicense",
    },
    EngineArtifact {
        tool: EngineTool::Ffmpeg,
        version: "6.1.1",
        url: "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-darwin-arm64",
        // GitHub Releases API 对该资产的 digest（sha256），与下载内容一致。
        sha256: "a90e3db6a3fd35f6074b013f948b1aa45b31c6375489d39e572bea3f18336584",
        size: 45_568_216,
        filename: "ffmpeg",
        archive_entry: None,
        license: "GPL-3.0-or-later",
    },
];

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const ARTIFACTS: &[EngineArtifact] = MACOS_ARM64_ARTIFACTS;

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

    /// 回归：macOS 清单曾只固定 yt-dlp，ffmpeg 无处下载（二次转码/合流失败）。
    /// 本测试在任意平台都跑，锁住“两个引擎都有带 tag 的固定源、且字段完整”。
    #[test]
    fn macos_manifest_pins_both_engines_from_fixed_sources() {
        let table = MACOS_ARM64_ARTIFACTS;
        let yt = table
            .iter()
            .find(|entry| entry.tool == EngineTool::YtDlp)
            .expect("macOS 必须固定 yt-dlp");
        assert_eq!(yt.filename, "yt-dlp");
        assert!(!yt.is_archive());
        assert!(yt.url.contains("/releases/download/2026.12.06/"));

        let ff = table
            .iter()
            .find(|entry| entry.tool == EngineTool::Ffmpeg)
            .expect("macOS 必须固定 ffmpeg 下载源（回归：曾缺失）");
        assert_eq!(ff.filename, "ffmpeg");
        assert!(
            ff.url.starts_with(
                "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/"
            ),
            "mac ffmpeg 必须是带 tag 的固定下载源：{}",
            ff.url
        );
        assert_eq!(ff.sha256.len(), 64, "sha256 必须是 64 位小写十六进制");
        assert!(ff.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(ff.size > 0, "mac ffmpeg 未记录体积，安装前的显式同意信息会缺失");
        assert!(!ff.is_archive(), "mac ffmpeg 是单文件二进制，无需解压");
        assert!(ff.license.contains("GPL"));
        assert_eq!(ff.version, "6.1.1");
        assert!(
            yt.size > 0,
            "mac yt-dlp 未记录体积，安装前的显式同意信息会缺失"
        );
    }

    /// 回归：官方源在国内常被卡住；清单必须给出官方 + 国内镜像的完整回退链。
    #[test]
    fn download_sources_put_official_first_and_mirrors_after() {
        for artifact in ARTIFACTS {
            let sources = artifact.download_sources();
            assert_eq!(sources[0], artifact.url, "官方源必须排第一");
            assert!(sources.len() >= 3, "至少官方 + 两个镜像：{sources:?}");
            for prefix in MIRROR_PREFIXES {
                assert!(
                    sources
                        .iter()
                        .any(|source| source == &format!("{prefix}{}", artifact.url)),
                    "缺少镜像源 {prefix}：{sources:?}"
                );
            }
        }
    }
}
